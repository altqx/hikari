use std::collections::{BTreeSet, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use hikari_ass::load_ass;
use hikari_document::{CommandRefusal, DocumentSession, Selection, SubtitleDocument};
use hikari_i18n::I18n;
use hikari_subtitle::LineId;
use hikari_visual_tools::{
    Gesture, SourceGeometry, ToolOptionKind, VideoView, VisualHost, VisualTool, families,
    make_visual_tool,
};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("repo root")
        .to_path_buf()
}

struct ExtractHost {
    view: VideoView,
    session: DocumentSession,
}

impl ExtractHost {
    fn new() -> Self {
        let script = "[Script Info]\nScriptType: v4.00+\nPlayResX: 1920\nPlayResY: 1080\n\n\
                      [Events]\nDialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,line\n";
        let doc = SubtitleDocument::new(load_ass(script.as_bytes()).document);
        let first = doc.lines().next().expect("line").id;
        let mut session = DocumentSession::new(doc, false);
        session.set_selection(Selection {
            active: Some(first),
            selected: BTreeSet::from([first]),
            anchor: Some(first),
            extent: None,
        });
        let mut view = VideoView::default();
        view.set_client(1920, 1080, 0);
        view.set_script(1920, 1080);
        view.open(SourceGeometry {
            width: 1920,
            height: 1080,
            sar_num: 1,
            sar_den: 1,
        });
        Self { view, session }
    }
}

impl VisualHost for ExtractHost {
    fn view(&self) -> &VideoView {
        &self.view
    }
    fn session(&self) -> Option<&DocumentSession> {
        Some(&self.session)
    }
    fn active_line(&self) -> Option<LineId> {
        self.session.selection().active
    }
    fn batch_targets(&self) -> Vec<LineId> {
        vec![self.session.selection().active.expect("active")]
    }
    fn begin_gesture(
        &mut self,
        _targets: Vec<LineId>,
        _history: String,
    ) -> Result<(), CommandRefusal> {
        Err(CommandRefusal::Invalid)
    }
    fn gesture(&self) -> Option<&Gesture> {
        None
    }
    fn gesture_mut(&mut self) -> Option<&mut Gesture> {
        None
    }
    fn commit_gesture(&mut self) -> Result<(), CommandRefusal> {
        Ok(())
    }
    fn cancel_gesture(&mut self) {}
    fn measure_label(&self, text: &str) -> (i32, i32) {
        (7 * text.chars().count() as i32, 14)
    }
    fn tool_changed(&mut self) {}
}

fn spells_a_word(text: &str) -> bool {
    text.chars().filter(|c| c.is_alphabetic()).count() >= 2
}

fn collect_tool_texts(tool: &dyn VisualTool, host: &ExtractHost, out: &mut BTreeSet<String>) {
    let mut add = |text: &str| {
        if spells_a_word(text) {
            out.insert(text.to_owned());
        }
    };
    for opt in tool.options(host) {
        add(&opt.tooltip_key);
        for name in &opt.section_names {
            add(name);
        }
        if opt.searchable || opt.choices.is_empty() {
            continue;
        }
        if opt.list_ends {
            if let Some(first) = opt.choices.first() {
                add(first);
            }
            if let Some(last) = opt.choices.last() {
                add(last);
            }
        } else {
            for choice in &opt.choices {
                add(choice);
            }
        }
    }
    for val in tool.values(host) {
        add(&val.label);
        add(&val.unit);
    }
}

fn load_english_ftl_values(i18n: &I18n, files: &[&str]) -> HashSet<String> {
    let dir = repo_root().join("i18n/locales/en");
    let mut values = HashSet::new();
    for file in files {
        let src = fs::read_to_string(dir.join(file))
            .unwrap_or_else(|e| panic!("cannot read {file}: {e}"));
        for line in src.lines() {
            if let Some((lhs, _)) = line.split_once(" =") {
                let id = lhs.trim();
                if !id.is_empty()
                    && !id.starts_with('#')
                    && !id.starts_with('.')
                    && let Some(rendered) = i18n.try_get(id)
                {
                    values.insert(rendered.into_owned());
                }
            }
        }
    }
    values
}

#[test]
fn every_visual_tool_text_is_extracted() {
    let i18n = I18n::bundled();
    let extracted_values = load_english_ftl_values(&i18n, &["visual-tools.ftl", "hotkeys.ftl"]);

    let mut texts = BTreeSet::new();
    let mut host = ExtractHost::new();
    for info in families() {
        let Some(mut tool) = make_visual_tool(info.family) else {
            continue;
        };
        tool.selected(&mut host);
        collect_tool_texts(tool.as_ref(), &host, &mut texts);
        for opt in tool.options(&host) {
            if opt.kind != ToolOptionKind::Choice || opt.searchable || opt.list_ends {
                continue;
            }
            for i in 0..opt.choices.len() {
                tool.set_option(&opt.name, i as i32, &mut host);
                collect_tool_texts(tool.as_ref(), &host, &mut texts);
            }
            tool.set_option(&opt.name, opt.index, &mut host);
        }
    }

    let mut missing = Vec::new();
    for text in &texts {
        if i18n.try_get(text).is_some() {
            continue;
        }
        if text.starts_with("visual-") && !text.starts_with("visual-tools-") {
            continue;
        }
        if let Some(place) = text.strip_prefix("position-align-")
            && i18n.try_get(&format!("visual-tools-{place}")).is_some()
        {
            continue;
        }
        if extracted_values.contains(text) {
            continue;
        }
        missing.push(text.clone());
    }
    assert!(
        missing.is_empty(),
        "unextracted visual tool texts ({}):\n{}",
        missing.len(),
        missing.join("\n---\n")
    );
}
