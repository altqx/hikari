#![forbid(unsafe_code)]

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use hikari_i18n::I18n;
use hikari_panel_workspace::ProtectedReferenceWorkspace;

const EPISODE_ASS: &str = "\
[Script Info]
ScriptType: v4.00+

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,first
Dialogue: 0,0:00:02.00,0:00:03.00,Default,,0,0,0,,second
";

const ORIGINAL_ASS: &str = "\
[Script Info]
ScriptType: v4.00+

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,reference line
";

static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

struct TempDirGuard(PathBuf);

impl TempDirGuard {
    fn new(tag: &str) -> Self {
        let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "hikari-ref-panel-{tag}-{}-{seq}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).expect("create temp dir");
        Self(dir)
    }

    fn path(&self) -> &std::path::Path {
        &self.0
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

// parity: ShellTest::labelsNameTheEditingTargetAndTheProtectedReference
#[test]
fn labels_name_the_editing_target_and_the_protected_reference() {
    let dir = TempDirGuard::new("labels");
    let episode = dir.path().join("episode.ass");
    let original = dir.path().join("original.ass");
    fs::write(&episode, EPISODE_ASS).expect("write episode.ass");
    fs::write(&original, ORIGINAL_ASS).expect("write original.ass");

    let i18n = I18n::bundled();
    let mut ws = ProtectedReferenceWorkspace::new();
    ws.open_file(&episode).expect("open episode");
    ws.open_reference(&original).expect("open reference");

    let labels = ws.chrome_labels(&i18n);
    assert!(labels.reference_dock_open);
    assert!(labels.reference_panel_visible);
    assert_eq!(labels.window_title, "episode.ass - HikariSub");
    assert_eq!(labels.grid_dock_title, "Grid");
    assert_eq!(labels.reference_dock_title, "Reference · original.ass");
    assert!(!labels.grid_empty_state_visible);
    assert!(!labels.has_duplicate_grid_panel_title);
    assert!(!labels.has_status_targets);
    assert!(!labels.status_text.contains("episode.ass"));
    assert_eq!(labels.grid_accessible_name, "Grid");
    assert_eq!(labels.grid_accessible_description, "Editing: episode.ass");
    assert_eq!(
        labels.reference_accessible_name,
        "Reference (protected, read-only): original.ass"
    );
    assert_eq!(labels.editor_accessible_name, "Line editor: episode.ass");
    assert_eq!(labels.editing_row_count, 2);
    assert_eq!(labels.reference_row_count, 1);
}

// parity: ShellTest::theReferenceIsNeverEdited
#[test]
fn the_reference_is_never_edited() {
    let dir = TempDirGuard::new("readonly");
    let original = dir.path().join("original.ass");
    fs::write(&original, ORIGINAL_ASS).expect("write original.ass");

    let mut ws = ProtectedReferenceWorkspace::new();
    ws.open_reference(&original).expect("open reference");

    assert!(ws.editing_target().is_none());
    assert!(!ws.editor_editable());
    assert!(ws.editor_line_text_read_only());

    let ref_session = ws.reference_session_mut().expect("reference session");
    let first_id = ref_session.document().lines().next().expect("line 0").id;
    assert!(ref_session.is_protected());
    assert!(!ref_session.edit_draft_text(first_id, b"mutated".to_vec()));
    assert_eq!(
        ref_session
            .document()
            .lines()
            .next()
            .expect("line 0")
            .text
            .as_slice(),
        b"reference line"
    );
}
