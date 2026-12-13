use std::collections::{BTreeSet, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use hikari_ass::load_ass;
use hikari_document::{CommandRefusal, DocumentSession, Selection, SubtitleDocument};
use hikari_i18n::I18n;
use hikari_subtitle::LineId;
use hikari_visual_tools::{
    Family, Gesture, LineWarning, SourceGeometry, ToolOptionKind, VideoView, VisualHost,
    VisualTool, families, make_visual_tool,
};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("repo root")
        .to_path_buf()
}

fn family_name_ftl_id(family: Family) -> &'static str {
    match family {
        Family::Crosshair => "hotkeys-position-pointer",
        Family::Position => "hotkeys-text-positioning",
        Family::Move => "hotkeys-text-moving",
        Family::Scale => "hotkeys-text-scaling",
        Family::RotationZ => "hotkeys-text-z-rotation",
        Family::RotationXY => "hotkeys-text-x-y-rotation",
        Family::RectangleClip => "hotkeys-rectangle-clipping",
        Family::VectorClip => "hotkeys-vector-clipping",
        Family::Drawing => "hotkeys-vector-drawing",
        Family::PositionShifter => "hotkeys-position-shifter",
        Family::Hydra => "hotkeys-hydra",
        Family::Perspective => "hotkeys-perspective",
        Family::Gradient => "hotkeys-gradient",
        Family::TextOnPath => "hotkeys-text-on-path",
    }
}

fn warning_ftl_id(warning: LineWarning) -> Option<&'static str> {
    match warning {
        LineWarning::None => None,
        LineWarning::NotVisible => Some("visual-tools-line-is-not-visible-on"),
        LineWarning::Comment => Some("visual-tools-visual-editing-tools-do-not"),
    }
}

fn semantic_key_to_ftl_id(key: &str) -> Option<&'static str> {
    match key {
        "position-align-after-bottom" => Some("visual-tools-after-bottom"),
        "position-align-after-centre" => Some("visual-tools-after-centre"),
        "position-align-after-top" => Some("visual-tools-after-top"),
        "position-align-before-bottom" => Some("visual-tools-before-bottom"),
        "position-align-before-centre" => Some("visual-tools-before-centre"),
        "position-align-before-top" => Some("visual-tools-before-top"),
        "position-align-bottom-centre" => Some("visual-tools-bottom-centre"),
        "position-align-bottom-left" => Some("visual-tools-bottom-left"),
        "position-align-bottom-right" => Some("visual-tools-bottom-right"),
        "position-align-centre" => Some("visual-tools-centre"),
        "position-align-centre-above" => Some("visual-tools-centre-above"),
        "position-align-centre-below" => Some("visual-tools-centre-below"),
        "position-align-left-above" => Some("visual-tools-left-above"),
        "position-align-left-below" => Some("visual-tools-left-below"),
        "position-align-middle-left" => Some("visual-tools-middle-left"),
        "position-align-middle-right" => Some("visual-tools-middle-right"),
        "position-align-right-above" => Some("visual-tools-right-above"),
        "position-align-right-below" => Some("visual-tools-right-below"),
        "position-align-top-centre" => Some("visual-tools-top-centre"),
        "position-align-top-left" => Some("visual-tools-top-left"),
        "position-align-top-right" => Some("visual-tools-top-right"),
        "visual-position-by-rectangle" => Some("visual-tools-set-position-by-rectangle-after"),
        "visual-position-axis-x" => Some("visual-tools-positioning-in-x-axis"),
        "visual-position-axis-y" => Some("visual-tools-positioning-in-y-axis"),
        "visual-position-alignment" => Some("visual-tools-text-alignment-works-the-same"),
        "visual-move-two-points" => Some("visual-tools-set-movement-using-2-points-0998a2d4"),
        "visual-scale-by-rectangle" => Some("visual-tools-set-scale-by-rectangle-after"),
        "visual-scale-custom-rectangle" => Some("visual-tools-set-a-custom-rectangle-for"),
        "visual-scale-x" => Some("visual-tools-scale-width"),
        "visual-scale-y" => Some("visual-tools-scale-height"),
        "visual-scale-change-all" => Some("visual-tools-change-all-scale-tags"),
        "visual-scale-aspect" | "visual-scale-preserve-proportions" => {
            Some("visual-tools-preserve-proportions-so-that-vector-6da040d4")
        }
        "visual-rotation-z-two-points" => Some("visual-tools-set-angle-from-2-points-d03b7719"),
        "visual-rotation-z-change-all" => Some("visual-tools-changing-all-z-rotation-tags"),
        "visual-rotation-z-preserve-proportions" => {
            Some("visual-tools-preserve-proportions-so-that-vector-618508ad")
        }
        "visual-rotation-xy-change-all" => Some("visual-tools-changing-all-x-y-rotation"),
        "visual-shift-positions" => Some("visual-tools-move-position-points"),
        "visual-shift-origins" => Some("visual-tools-move-org-points"),
        "visual-shift-move-starts" => Some("visual-tools-change-move-starting-points"),
        "visual-shift-move-ends" => Some("visual-tools-change-move-ending-points"),
        "visual-shift-clips" => Some("visual-tools-move-clips"),
        "visual-shift-drawings" => Some("visual-tools-move-drawings-use-only-when"),
        "visual-hydra-tag-list" => Some("visual-tools-tags"),
        "visual-hydra-change" => Some("visual-tools-change"),
        "visual-hydra-variant-set" => Some("visual-tools-set"),
        _ => None,
    }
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

// parity: CommandNamesTests::everyVisualToolNameIsExtracted
#[test]
fn every_visual_tool_name_is_extracted() {
    let i18n = I18n::bundled();
    let all = families();
    assert_eq!(all.len(), 14);
    for info in all {
        let id = family_name_ftl_id(info.family);
        let text = i18n
            .try_get(id)
            .unwrap_or_else(|| panic!("missing Fluent entry {id} for {:?}", info.family));
        assert!(
            !text.trim().is_empty(),
            "empty Fluent entry {id} for {:?}",
            info.family
        );
    }
}

// parity: CommandNamesTests::everyVisualToolTextIsExtracted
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

    for warning in [LineWarning::NotVisible, LineWarning::Comment] {
        let id = warning_ftl_id(warning).expect("warning has Fluent id");
        assert!(
            i18n.try_get(id).is_some(),
            "missing Fluent warning entry {id} for {warning:?}"
        );
    }

    let mut missing = Vec::new();
    for text in &texts {
        if i18n.try_get(text).is_some() {
            continue;
        }
        if let Some(ftl_id) = semantic_key_to_ftl_id(text)
            && i18n.try_get(ftl_id).is_some()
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
