use hikari_editor_core::{TagButton, TagButtonType, validate_tag_button};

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
