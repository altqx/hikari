//! The templates and karaoke of a `.hss` as the Lines of an `.ass`, for the Template editor.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::convert::Infallible;

use hikari_automation::karaoke_templates::{MODE_KARAOK, MODE_KEY, MODE_STOCK};
use hikari_automation::template_preview::{template_kind_of, template_placeholder};
use hikari_document::{Command, CommandRefusal, DocumentSession, Selection, SubtitleDocument};
use hikari_hss::{
    BlockMeta, HssBlock, HssId, IdError, TemplateBlock, TemplateBlockSubtitleExt, TemplaterKind,
};
use hikari_hss_session::{HssBinding, edit_hss, insert_block};
use hikari_lua_protocol::MacroSnapshot;
use hikari_subtitle::{Chunked, Line, LineFields, LineId, Record, SectionKind, SharedLine};

/// Above the ids that the Lines of a document reach.
const FIRST_ID: u64 = 1 << 40;

/// A session of its own that holds the templates as Comment Lines, before the karaoke Lines of the
/// real one under their own ids. The editor works on it, and [`Self::write`] takes the edits over.
pub(crate) struct HssTemplates {
    pub(crate) session: DocumentSession,
    rows: BTreeMap<LineId, Row>,
    next_id: u64,
    seen: Option<Seen>,
    written_revision: u64,
}

struct Row {
    block: TemplateBlock,
    index: usize,
    included: bool,
    line: Line,
}

#[derive(PartialEq)]
struct Seen {
    version: u64,
    revision: u64,
    karaoke_draft: bool,
    read_only: bool,
    templater: TemplaterKind,
}

/// What a preview needs to make the Lines that a compile makes.
#[derive(Clone, Default)]
pub(crate) struct HssPreview {
    other_templaters: BTreeSet<u64>,
    seeds: HashMap<u64, String>,
}

impl HssPreview {
    pub(crate) fn prepare(&self, snapshot: &mut MacroSnapshot) {
        snapshot.random_seeds = snapshot
            .dialogues
            .iter_mut()
            .map(|line| {
                let seed = self.seeds.get(&line.id).cloned().unwrap_or_default();
                if self.other_templaters.contains(&line.id) {
                    *line = template_placeholder();
                } else if !line.effect.starts_with("code") {
                    line.text = line.text.replace('\n', " ");
                    line.raw = line.raw.replace('\n', " ");
                }
                seed
            })
            .collect();
    }
}

fn mode_of(templater: TemplaterKind) -> &'static str {
    match templater {
        TemplaterKind::Aegisub => MODE_STOCK,
        TemplaterKind::Karaok | TemplaterKind::Ox539 | TemplaterKind::Hikari => MODE_KARAOK,
    }
}

fn same_template(a: &TemplateBlock, b: &TemplateBlock) -> bool {
    let bare = |template: &TemplateBlock| TemplateBlock {
        meta: BlockMeta::default(),
        ..template.clone()
    };
    bare(a) == bare(b)
}

fn shown_lines(template: &TemplateBlock) -> Vec<Line> {
    let mut lines = template.aegisub_subtitle_lines();
    for line in &mut lines {
        line.text = template.body.join("\n").into_bytes();
    }
    lines
}

impl HssTemplates {
    pub(crate) fn new() -> Self {
        Self {
            session: DocumentSession::new_empty_ass(),
            rows: BTreeMap::new(),
            next_id: FIRST_ID,
            seen: None,
            written_revision: 0,
        }
    }

    pub(crate) fn line_of(&self, block: &HssId) -> Option<LineId> {
        let mut rows = self.rows.iter();
        rows.find(|(_, row)| row.block.id == *block)
            .map(|(id, _)| *id)
    }

    pub(crate) fn is_included(&self, line: LineId) -> bool {
        self.rows.get(&line).is_some_and(|row| row.included)
    }

    /// Takes over what changed in `real`, and answers whether anything did. The language of
    /// `current` is the one the editor shows.
    pub(crate) fn follow(&mut self, real: &DocumentSession, current: Option<LineId>) -> bool {
        let Some(binding) = HssBinding::of(real.document()) else {
            return false;
        };
        let first = || {
            let mut blocks = binding.blocks();
            blocks.find_map(|block| match block {
                HssBlock::Template(template) => Some(template.templater),
                _ => None,
            })
        };
        let current = current.and_then(|line| self.rows.get(&line));
        let current = current.map(|row| row.block.templater).or_else(first);
        let draft = real.draft_change();
        let karaoke_draft = draft.map(|(line, _)| binding.karaoke_id(line).is_some());
        let now = Seen {
            version: real.version(),
            revision: real.revision(),
            karaoke_draft: karaoke_draft == Some(true),
            read_only: real.is_read_only() || real.is_protected() || binding.hss().is_read_only(),
            templater: current.unwrap_or(TemplaterKind::Karaok),
        };
        let types_elsewhere = karaoke_draft == Some(false);
        let is_seen = self.seen.as_ref().is_some_and(|seen| {
            let version = if types_elsewhere {
                now.version
            } else {
                seen.version
            };
            Seen { version, ..*seen } == now
        });
        if is_seen {
            return false;
        }
        let document = self.document(real, binding, now.templater);
        self.session.set_read_only(false);
        self.session.follow(document);
        self.session.set_read_only(now.read_only);
        self.written_revision = self.session.revision();
        let active = real.selection().active;
        let active = active.filter(|id| self.session.document().line(*id).is_some());
        self.session.set_selection(Selection {
            active,
            selected: active.into_iter().collect(),
            ..Selection::default()
        });
        self.seen = Some(now);
        true
    }

    fn document(
        &mut self,
        real: &DocumentSession,
        binding: &HssBinding,
        templater: TemplaterKind,
    ) -> SubtitleDocument {
        let own: BTreeSet<&HssId> = binding
            .hss()
            .blocks
            .iter()
            .filter_map(HssBlock::id)
            .collect();
        let mut before = std::mem::take(&mut self.rows);
        for block in binding.blocks() {
            let HssBlock::Template(template) = block else {
                continue;
            };
            for (index, mut line) in shown_lines(template).into_iter().enumerate() {
                if template_kind_of(&line).is_none() {
                    continue;
                }
                let known = before
                    .iter()
                    .find(|(_, row)| row.block.id == template.id && row.index == index);
                let id = known.map_or_else(|| LineId(self.next_id), |(id, _)| *id);
                self.next_id = self.next_id.max(id.0 + 1);
                line.id = id;
                if let Some(row) = before.remove(&id)
                    && same_template(&row.block, template)
                {
                    line = row.line;
                }
                self.rows.insert(
                    id,
                    Row {
                        block: template.clone(),
                        index,
                        included: !own.contains(&template.id),
                        line,
                    },
                );
            }
        }

        let mut order: Vec<&Row> = self.rows.values().collect();
        let places: HashMap<&HssId, usize> = binding
            .blocks()
            .enumerate()
            .filter_map(|(at, block)| Some((block.id()?, at)))
            .collect();
        order.sort_by_key(|row| (places.get(&row.block.id), row.index));
        let mut lines: Vec<Record<SharedLine>> = order
            .into_iter()
            .map(|row| Record::Line(SharedLine::new(row.line.clone())))
            .collect();
        let draft = real.draft_record();
        for line in real.document().lines() {
            if binding.karaoke_id(line.id).is_none() {
                continue;
            }
            let drafted = draft.as_ref().filter(|draft| draft.id == line.id);
            let mut line = drafted.map_or_else(|| Line::clone(line), Line::clone);
            line.comment = true;
            line.effect = b"karaoke".to_vec();
            lines.push(Record::Line(SharedLine::new(line)));
        }

        let mut parts = real.document().parts().clone();
        parts.native = None;
        parts.next_line_id = self.next_id;
        for section in 0..parts.sections.len() {
            if parts.sections[section].kind == SectionKind::Events {
                let lines = std::mem::take(&mut lines);
                parts.sections.update_records(section, |records| {
                    *records = Chunked::from(lines);
                    records.len()
                });
            }
        }
        let mut document = SubtitleDocument::new(parts);
        document.set_script_info(MODE_KEY.as_bytes(), mode_of(templater).as_bytes().to_vec());
        document
    }

    pub(crate) fn preview(&self, real: &DocumentSession) -> HssPreview {
        let Some(binding) = HssBinding::of(real.document()) else {
            return HssPreview::default();
        };
        let Some(seen) = &self.seen else {
            return HssPreview::default();
        };
        let mut preview = HssPreview::default();
        let file = binding.hss().seed();
        for (id, row) in &self.rows {
            let seed = row.block.seed.as_ref().unwrap_or(&file);
            let seed = format!("{seed}\0{}", row.block.id);
            preview.seeds.insert(id.0, seed);
            if mode_of(row.block.templater) != mode_of(seen.templater)
                || row.block.templater == TemplaterKind::Ox539
            {
                preview.other_templaters.insert(id.0);
            }
        }
        for line in self.session.document().lines() {
            if let Some(karaoke) = binding.karaoke_id(line.id) {
                preview.seeds.insert(line.id.0, karaoke.to_string());
            }
        }
        preview
    }

    pub(crate) fn has_edits(&self) -> bool {
        self.session.revision() != self.written_revision
    }

    /// Writes the edits of [`Self::session`] into `real`, as one undo step. `false` when there were
    /// none, or `real` didn't take them.
    pub(crate) fn write(&mut self, real: &mut DocumentSession) -> bool {
        if !self.has_edits() {
            return false;
        }
        self.written_revision = self.session.revision();
        let step = self.session.history_cursor();
        let name = self.session.step_name(step).unwrap_or_default().to_vec();
        let written = self
            .changed_blocks(real)
            .is_ok_and(|changed| self.run(name, changed, real).is_ok());
        if !written {
            self.seen = None;
        }
        written
    }

    fn changed_blocks(&mut self, real: &DocumentSession) -> Result<Changed, IdError> {
        let mut changed = Changed::default();
        let Some(binding) = HssBinding::of(real.document()) else {
            return Ok(changed);
        };
        let document = self.session.document();
        let mode = document.script_info(MODE_KEY.as_bytes());
        let kara_ok = mode == Some(MODE_KARAOK.as_bytes());
        let shown = (self.seen.as_ref()).map_or(TemplaterKind::Aegisub, |seen| seen.templater);
        let templater = if kara_ok == (mode_of(shown) == MODE_KARAOK) {
            shown
        } else if kara_ok {
            TemplaterKind::Karaok
        } else {
            TemplaterKind::Aegisub
        };
        if templater != shown {
            changed.switch = Switch(Some((shown, templater)));
        }
        for line in document.lines() {
            if template_kind_of(line).is_none() {
                continue;
            }
            if let Some(row) = self.rows.get_mut(&line.id) {
                if row.included || row.line == **line {
                    continue;
                }
                let edited = changed
                    .edited
                    .entry(row.block.id.clone())
                    .or_insert_with(|| row.block.clone());
                edited.set_aegisub_subtitle_line(row.index, line);
                changed.switch.apply(edited);
                row.block = edited.clone();
                row.line = Line::clone(line);
            } else {
                let id = binding.id_for_block()?;
                let block = TemplateBlock::from_aegisub_subtitle_line(id, &line.view(), templater);
                let row = Row {
                    block: block.clone(),
                    index: 0,
                    included: false,
                    line: Line::clone(line),
                };
                self.rows.insert(line.id, row);
                changed.new.push(block);
            }
        }
        let mut gone: BTreeMap<HssId, Vec<usize>> = BTreeMap::new();
        for (id, row) in &self.rows {
            if !row.included && document.line(*id).is_none() {
                gone.entry(row.block.id.clone())
                    .or_default()
                    .push(row.index);
            }
        }
        for (id, gone) in gone {
            self.seen = None;
            let mut rows = self.rows.values().filter(|row| row.block.id == id);
            let Some(row) = rows.find(|row| !gone.contains(&row.index)) else {
                changed.deleted.insert(id);
                continue;
            };
            let edited = changed.edited.entry(id);
            let edited = edited.or_insert_with(|| row.block.clone());
            let mut index = 0..;
            edited
                .styles
                .retain(|_| index.next().is_some_and(|index| !gone.contains(&index)));
        }
        Ok(changed)
    }

    fn run(
        &self,
        name: Vec<u8>,
        changed: Changed,
        real: &mut DocumentSession,
    ) -> Result<(), CommandRefusal> {
        let revision = real.revision();
        let edit = move |document: &mut SubtitleDocument| {
            let edited = edit_hss(document, |hss| {
                hss.blocks.retain(|block| {
                    !matches!(block, HssBlock::Template(template) if changed.deleted.contains(&template.id))
                });
                for block in &mut hss.blocks {
                    if let HssBlock::Template(template) = block {
                        if let Some(edited) = changed.edited.get(&template.id) {
                            *template = edited.clone();
                        }
                        changed.switch.apply(template);
                    }
                }
                for block in changed.new {
                    insert_block(hss, HssBlock::Template(block));
                }
                Ok::<_, Infallible>(())
            });
            edited.is_ok()
        };
        real.run(Command::new(name, revision, BTreeSet::new(), false, edit))
    }
}

#[derive(Default)]
struct Changed {
    edited: HashMap<HssId, TemplateBlock>,
    new: Vec<TemplateBlock>,
    deleted: BTreeSet<HssId>,
    switch: Switch,
}

/// The templates of one language go to another one.
#[derive(Default, Clone, Copy)]
struct Switch(Option<(TemplaterKind, TemplaterKind)>);

impl Switch {
    fn apply(self, template: &mut TemplateBlock) {
        if let Some((_, to)) = self.0.filter(|(from, _)| *from == template.templater) {
            template.templater = to;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hikari_hss_session::open_hss;

    const FILE: &str = "HikariSub Source 1\nseed: a2b3c4d5\n\n\
        [style Romaji]\nfont: 60 Arial\n\n[style English]\nfont: 40 Arial\n\n\
        @k2d4n2ce 0 1\nstyle: English\n> Plain\n\n\
        [karaoke k7d4n2ce] 0:01 0:03\nstyle: Romaji\n~ 0 hi\n\n\
        # Kept\n[template t5k2m7qa]\nclass: char\ntemplater: karaok\nstyle: Romaji\n\
        style: English\nseed: k7d4n2cf\nbody:\n  {\\an5}\n\n\
        [template t6k2m7qa]\nkind: code\ntemplater: karaok\nclass: once\nbody:\n  -- a\n  x = 1\n";

    fn written(session: &DocumentSession) -> String {
        let binding = HssBinding::of(session.document()).unwrap();
        let save = binding.encode(session.document()).unwrap();
        String::from_utf8(save.bytes).unwrap()
    }

    fn change(templates: &mut HssTemplates, line: LineId, edit: impl FnOnce(&mut Line)) {
        let session = &mut templates.session;
        let mut changed = Line::clone(session.document().line(line).unwrap());
        edit(&mut changed);
        let command = Command::new(
            b"Edit template".to_vec(),
            session.revision(),
            BTreeSet::from([line]),
            false,
            move |document: &mut SubtitleDocument| document.replace_line(SharedLine::new(changed)),
        );
        session.run(command).unwrap();
    }

    fn delete(templates: &mut HssTemplates, line: LineId) {
        let session = &mut templates.session;
        let command = Command::new(
            b"Delete template".to_vec(),
            session.revision(),
            BTreeSet::from([line]),
            false,
            move |document: &mut SubtitleDocument| {
                document.remove_lines_if(|l| l.id == line);
                true
            },
        );
        session.run(command).unwrap();
    }

    #[test]
    fn edits_go_into_their_block_as_one_undo_step_of_the_real_document() {
        let mut real = DocumentSession::from_loaded(open_hss(FILE.as_bytes(), None));
        let binding = HssBinding::of(real.document()).unwrap();
        assert!(
            binding.read_only().is_empty(),
            "{:?}",
            binding.diagnostics()
        );
        let mut templates = HssTemplates::new();
        templates.follow(&real, None);
        let shown: Vec<(String, String)> = templates
            .session
            .document()
            .lines()
            .map(|line| {
                let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
                (text(&line.effect), text(&line.text))
            })
            .collect();
        let row = |effect: &str, text: &str| (effect.to_owned(), text.to_owned());
        assert_eq!(shown.len(), 4, "{shown:?}");
        assert_eq!(shown[1], row("template char", "{\\an5}"));
        assert_eq!(shown[2], row("code once all", "-- a\nx = 1"));
        assert_eq!(shown[3].0, "karaoke");

        let first = templates
            .line_of(&HssId::parse("t5k2m7qa").unwrap())
            .unwrap();
        change(&mut templates, first, |line| {
            line.effect = b"template char  notext".to_vec();
            line.text = b"{\\an5\\bord2}".to_vec();
        });
        assert!(templates.write(&mut real));
        assert_eq!(
            written(&real),
            FILE.replace(
                "seed: k7d4n2cf\nbody:\n  {\\an5}\n",
                "notext\nseed: k7d4n2cf\nbody:\n  {\\an5\\bord2}\n"
            )
        );
        templates.follow(&real, Some(first));
        let typed = templates.session.document().line(first).unwrap();
        assert_eq!(typed.effect, b"template char  notext");

        delete(&mut templates, first);
        assert!(templates.write(&mut real));
        assert!(written(&real).contains("templater: karaok\nstyle: English\nnotext\n"));
        templates.follow(&real, None);
        let last = templates
            .line_of(&HssId::parse("t5k2m7qa").unwrap())
            .unwrap();
        delete(&mut templates, last);
        assert!(templates.write(&mut real));
        assert_eq!(written(&real).matches("[template").count(), 1);
        assert!(real.undo() && real.undo());

        assert!(real.undo());
        assert_eq!(written(&real), FILE);
        templates.follow(&real, Some(first));
        let back = templates.session.document().line(first).unwrap();
        assert_eq!(back.text, b"{\\an5}");
        assert!(!templates.write(&mut real));
    }

    #[test]
    fn a_switched_language_stays_with_the_templates_that_had_the_shown_one() {
        let file = FILE.replacen("templater: karaok\n", "templater: 0x539\n", 1);
        let mut real = DocumentSession::from_loaded(open_hss(file.as_bytes(), None));
        let mut templates = HssTemplates::new();
        let row = |templates: &HssTemplates, id: &str| {
            templates.line_of(&HssId::parse(id).unwrap()).unwrap()
        };
        templates.follow(&real, None);
        let code = row(&templates, "t6k2m7qa");
        templates.follow(&real, Some(code));
        assert!(
            (templates.session)
                .amend_script_info(MODE_KEY.as_bytes(), MODE_STOCK.as_bytes().to_vec())
        );
        change(&mut templates, code, |line| line.text = b"y = 1".to_vec());
        assert!(templates.write(&mut real));
        let now = written(&real);
        assert_eq!(now.matches("templater: 0x539\n").count(), 1, "{now}");
        assert_eq!(now.matches("templater:").count(), 1, "{now}");
    }

    #[test]
    fn typing_in_a_line_without_karaoke_leaves_the_templates_alone() {
        let mut real = DocumentSession::from_loaded(open_hss(FILE.as_bytes(), None));
        let line = |real: &DocumentSession, text: &[u8]| {
            let mut lines = real.document().lines();
            lines.find(|line| line.text == text).unwrap().id
        };
        let (plain, sung) = (line(&real, b"Plain"), line(&real, b"{\\k200}hi"));
        let mut templates = HssTemplates::new();
        assert!(templates.follow(&real, None));
        assert!(real.edit_draft_text(plain, b"Plain t".to_vec()));
        assert!(!templates.follow(&real, None));
        real.discard_draft();
        assert!(templates.follow(&real, None));
        assert!(real.edit_draft_text(sung, b"{\\k200}hit".to_vec()));
        assert!(templates.follow(&real, None));
    }
}
