use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use hikari_editor_core::{
    MAX_TAG_BUTTONS, TAG_BUTTON_ICON_ROLES, TagButton, TagButtonType, TagButtonsStore,
    validate_tag_button,
};
use hikari_settings::{FileStorage, MemoryStorage, Settings};

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Self {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let id = SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "hikari-editor-core-{label}-{}-{id}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Self { path }
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

// parity: TagButtonsTests::legacyOptionTextIsRead
#[test]
fn legacy_option_text_is_read() {
    let b = TagButton::from_legacy("{\n\t\\bord4\n\t1\n\tBorder\n}", 0);
    assert_eq!(b.tag, "\\bord4");
    assert_eq!(b.kind, TagButtonType::AtStart);
    assert_eq!(b.name, "Border");

    let b = TagButton::from_legacy("{\n\t\n\t2\n\tNote\n}", 0);
    assert!(b.tag.is_empty());
    assert_eq!(b.kind, TagButtonType::PlainText);
    assert_eq!(b.name, "Note");

    let b = TagButton::from_legacy("", 4);
    assert_eq!(b.name, "T5");
    assert_eq!(b.kind, TagButtonType::AtCaret);
    assert!(b.tag.is_empty());

    assert_eq!(
        TagButton::from_legacy("{\n\t\\b1\n\tx\n\tB\n}", 0).kind,
        TagButtonType::AtCaret
    );

    let round = TagButton {
        tag: "\\i1".into(),
        kind: TagButtonType::PlainText,
        name: "It".into(),
        icon: String::new(),
    };
    let back = TagButton::from_legacy(&round.to_legacy(), 0);
    assert_eq!(back.tag, round.tag);
    assert_eq!(back.kind, round.kind);
    assert_eq!(back.name, round.name);
}

// parity: TagButtonsTests::noButtonsByDefaultAndAtMostTwenty
#[test]
fn no_buttons_by_default_and_at_most_twenty() {
    let mut settings = Settings::new(MemoryStorage::default());
    let mut buttons = TagButtonsStore::load_from(&settings);
    assert_eq!(buttons.count(), 0);
    buttons.set_count(&mut settings, 25);
    assert_eq!(buttons.count(), 20);
    assert_eq!(buttons.buttons().len(), 20);
    assert_eq!(buttons.buttons().last().unwrap().name, "T20");
    buttons.set_count(&mut settings, -1);
    assert_eq!(buttons.count(), 0);
}

// parity: TagButtonsTests::definitionsPersist
#[test]
fn definitions_persist() {
    let dir = TempDir::new("tag-buttons-persist");
    {
        let mut settings = Settings::new(FileStorage::open(&dir.path));
        let mut buttons = TagButtonsStore::load_from(&settings);
        buttons.set_count(&mut settings, 3);
        buttons.edit(
            &mut settings,
            1,
            "Blur",
            "\\blur2",
            TagButtonType::AtStart,
            "",
        );
        assert!(settings.storage_mut().flush());
    }
    let settings = Settings::new(FileStorage::open(&dir.path));
    let again = TagButtonsStore::load_from(&settings);
    assert_eq!(again.count(), 3);
    let b1 = again.button(1).unwrap();
    assert_eq!(b1.tag, "\\blur2");
    assert_eq!(b1.kind, TagButtonType::AtStart);
    assert_eq!(b1.name, "Blur");
    assert_eq!(again.button(0).unwrap().name, "T1");
}

// parity: TagButtonsTests::iconIsAFourthEntry
#[test]
fn icon_is_a_fourth_entry() {
    let plain = TagButton {
        tag: "\\b1".into(),
        kind: TagButtonType::AtCaret,
        name: "Bold".into(),
        icon: String::new(),
    };
    assert_eq!(plain.to_legacy(), "{\n\t\\b1\n\t0\n\tBold\n}");

    let with_icon = TagButton {
        tag: "\\b1".into(),
        kind: TagButtonType::AtCaret,
        name: "Bold".into(),
        icon: "tag-bold".into(),
    };
    let text = with_icon.to_legacy();
    assert_eq!(text, "{\n\t\\b1\n\t0\n\tBold\n\ttag-bold\n}");
    let back = TagButton::from_legacy(&text, 0);
    assert_eq!(back.icon, "tag-bold");
    assert_eq!(back.name, "Bold");
    assert_eq!(back.tag, "\\b1");

    assert!(
        TagButton::from_legacy("{\n\t\\b1\n\t0\n\tBold\n\tno-such-icon\n}", 0)
            .icon
            .is_empty()
    );
    assert!(
        TagButton::from_legacy(&plain.to_legacy(), 0)
            .icon
            .is_empty()
    );
    for role in TAG_BUTTON_ICON_ROLES {
        assert!(!role.is_empty());
    }
    assert!(TAG_BUTTON_ICON_ROLES.contains(&"alignment-7"));
}

// parity: TagButtonsTests::addRemoveMoveAndReplacePersist
#[test]
fn add_remove_move_and_replace_persist() {
    let dir = TempDir::new("tag-buttons-crud");
    {
        let mut settings = Settings::new(FileStorage::open(&dir.path));
        let mut buttons = TagButtonsStore::load_from(&settings);
        let gen0 = buttons.generation();
        assert!(buttons.add(
            &mut settings,
            "Blur",
            "\\blur2",
            TagButtonType::AtCaret,
            "no-such-icon",
        ));
        assert!(buttons.add(
            &mut settings,
            "Bold",
            "\\b1",
            TagButtonType::AtStart,
            "tag-bold",
        ));
        assert!(buttons.add(&mut settings, "Note", "note", TagButtonType::PlainText, "",));
        assert_eq!(buttons.generation() - gen0, 3);
        assert_eq!(buttons.count(), 3);
        assert_eq!(buttons.stored_count(&settings), 3);
        assert!(buttons.button(0).unwrap().icon.is_empty());
        assert_eq!(buttons.buttons()[1].icon, "tag-bold");

        assert!(!buttons.move_button(&mut settings, 0, -1));
        assert!(!buttons.move_button(&mut settings, 2, 1));
        assert!(buttons.move_button(&mut settings, 2, -1));
        assert_eq!(buttons.button(1).unwrap().name, "Note");
        assert_eq!(buttons.button(2).unwrap().name, "Bold");

        buttons.remove(&mut settings, 0);
        assert_eq!(buttons.count(), 2);
        assert_eq!(buttons.button(0).unwrap().name, "Note");
        assert_eq!(buttons.button(1).unwrap().name, "Bold");
        assert_eq!(buttons.button(2).unwrap().name, "T3");
        buttons.remove(&mut settings, 5);
        assert_eq!(buttons.count(), 2);
        assert!(settings.storage_mut().flush());
    }
    {
        let mut settings = Settings::new(FileStorage::open(&dir.path));
        let mut again = TagButtonsStore::load_from(&settings);
        assert_eq!(again.count(), 2);
        assert_eq!(again.button(0).unwrap().tag, "note");
        assert_eq!(again.button(0).unwrap().kind, TagButtonType::PlainText);
        assert_eq!(again.button(1).unwrap().icon, "tag-bold");
        assert_eq!(again.button(1).unwrap().kind, TagButtonType::AtStart);
        assert_eq!(again.button(2).unwrap().name, "T3");

        let gen_before = again.generation();
        let same = again.buttons().to_vec();
        again.replace(&mut settings, &same);
        assert_eq!(again.generation(), gen_before);

        let mut list = again.buttons().to_vec();
        list.remove(0);
        list.push(TagButton {
            name: "Top".into(),
            tag: "\\an8".into(),
            kind: TagButtonType::AtStart,
            icon: "alignment-8".into(),
        });
        again.replace(&mut settings, &list);
        assert_eq!(again.generation(), gen_before + 1);
        assert_eq!(again.count(), 2);
        assert_eq!(again.button(0).unwrap().name, "Bold");
        assert_eq!(again.button(1).unwrap().icon, "alignment-8");
        assert!(settings.storage_mut().flush());
    }
    {
        let mut settings = Settings::new(FileStorage::open(&dir.path));
        let mut last = TagButtonsStore::load_from(&settings);
        assert_eq!(last.count(), 2);
        assert_eq!(last.button(1).unwrap().tag, "\\an8");
        last.replace(&mut settings, &[]);
        assert_eq!(last.count(), 0);
        assert!(settings.storage_mut().flush());
    }
    let settings = Settings::new(FileStorage::open(&dir.path));
    assert_eq!(TagButtonsStore::load_from(&settings).count(), 0);
}

// parity: TagButtonsTests::atMostTwentyAdded
#[test]
fn at_most_twenty_added() {
    let mut settings = Settings::new(MemoryStorage::default());
    let mut buttons = TagButtonsStore::load_from(&settings);
    for _ in 0..MAX_TAG_BUTTONS {
        assert!(buttons.add(&mut settings, "B", "\\b1", TagButtonType::AtCaret, ""));
    }
    assert!(!buttons.add(&mut settings, "B", "\\b1", TagButtonType::AtCaret, ""));
    assert_eq!(buttons.count(), MAX_TAG_BUTTONS);
}

// parity: TagButtonsTests::tagTextIsChecked
#[test]
fn tag_text_is_checked() {
    assert!(validate_tag_button("\\blur2", TagButtonType::AtCaret).is_ok());
    assert!(validate_tag_button("\\fad(200,200)\\blur2", TagButtonType::AtStart).is_ok());
    assert!(validate_tag_button("", TagButtonType::AtCaret).is_err());
    assert!(validate_tag_button("  ", TagButtonType::PlainText).is_err());
    assert!(validate_tag_button("{\\b1}", TagButtonType::AtCaret).is_err());
    assert!(validate_tag_button("blur2", TagButtonType::AtCaret).is_err());
    assert!(validate_tag_button("\\", TagButtonType::AtStart).is_err());
    assert!(validate_tag_button("{note}", TagButtonType::PlainText).is_ok());
}
