use hikari_automation::karaoke_templates::*;
use std::rc::Rc;

fn parse_num(s: &str) -> Option<f64> {
    if s.is_empty() || s.trim() != s {
        return None;
    }
    s.parse::<f64>().ok().filter(|v| v.is_finite())
}

fn comment(effect: &str, text: &str) -> SubsEntry {
    SubsEntry {
        dialogue: true,
        comment: true,
        layer: 1,
        effect: effect.into(),
        text: text.into(),
        style: "Default".into(),
    }
}

fn dialogue(effect: &str, text: &str) -> SubsEntry {
    SubsEntry {
        dialogue: true,
        comment: false,
        layer: 0,
        effect: effect.into(),
        text: text.into(),
        style: "Default".into(),
    }
}

struct Reported {
    level: i32,
    where_at: Option<Where>,
    at: Option<At>,
    message: String,
}

// parity: KaraokeTemplates.ParsingFindsEachClassAndRemovesGeneratedLines
#[test]
fn parsing_finds_each_class_and_removes_generated_lines() {
    let subs = vec![
        SubsEntry::default(),
        dialogue("fx", "old output"),
        comment("code once", "x = 1"),
        comment("Template Syl noblank", "{\\pos($x,$y)}"),
        dialogue("fx", "more old output"),
        comment("template pre-line jumper", "{\\org(0,0)}"),
        comment("template line", "{\\be1}"),
        comment("template line jumper", "{\\fad(1,1)}"),
        comment("template line other", "{\\b1}"),
        comment("template furi", "{\\an5}"),
        dialogue("", "{\\k10}ka"),
    ];
    let p = parse_templates(&subs, false, parse_num, Mode::Stock);
    assert_eq!(p.removed, vec![2, 5]);
    assert!(p.problems.is_empty());
    assert_eq!(p.templates.once.len(), 1);
    assert!(p.templates.once[0].code);
    assert_eq!(
        p.templates.once[0].where_at,
        Some(Where {
            index: 2,
            number: 1,
            kind: "code".into(),
            effect: "code once".into(),
            style: "Default".into(),
        })
    );
    assert_eq!(p.templates.syl.len(), 1);
    assert!(p.templates.syl[0].noblank);
    assert_eq!(p.templates.syl[0].text, "{\\pos($x,$y)}");
    assert_eq!(p.templates.syl[0].where_at.as_ref().unwrap().index, 3);
    assert_eq!(p.templates.line.len(), 3);
    assert!(p.templates.line[0].id.is_none());
    assert_eq!(p.templates.line[0].text, "{\\be1}");
    assert_eq!(p.templates.line[1].id.as_deref(), Some("jumper"));
    assert_eq!(p.templates.line[1].pre, "{\\org(0,0)}");
    assert_eq!(p.templates.line[1].text, "{\\fad(1,1)}");
    assert_eq!(p.templates.line[1].pre_where.as_ref().unwrap().index, 4);
    assert_eq!(p.templates.line[1].text_where.as_ref().unwrap().index, 6);
    assert_eq!(p.templates.line[2].id.as_deref(), Some("other"));
    assert_eq!(p.templates.furi.len(), 1);
}

// parity: KaraokeTemplates.AModifierAppliesToEveryListTheTemplateIsIn
#[test]
fn a_modifier_applies_to_every_list_the_template_is_in() {
    let p = parse_templates(
        &[comment("code once line all", "y = 2")],
        false,
        parse_num,
        Mode::Stock,
    );
    assert_eq!(p.templates.once.len(), 1);
    assert_eq!(p.templates.line.len(), 1);
    assert!(Rc::ptr_eq(&p.templates.once[0], &p.templates.line[0]));
    assert!(p.templates.once[0].style.is_none());
}

// parity: KaraokeTemplates.ProblemsKeepTwoOneSevensWording
#[test]
fn problems_keep_two_one_sevens_wording() {
    let p = parse_templates(
        &[
            comment("template syl loop abc", "t"),
            comment("template syl fxgroup", "u"),
        ],
        true,
        parse_num,
        Mode::Stock,
    );
    assert_eq!(p.problems.len(), 3);
    assert_eq!(
        p.problems[0].message,
        "Failed reading this repeat-count to a number: abc\nIn template line: t\nEffect field: template syl loop abc\n"
    );
    assert_eq!(
        p.problems[1].message,
        "Unknown modifier in template: abc\nIn template line: t\nEffect field: template syl loop abc\n"
    );
    assert_eq!(
        p.problems[2].message,
        "No fxgroup name following fxgroup modifier\nIn template linee: u\nEffect field: template syl fxgroup\n"
    );
    assert_eq!(p.problems[2].where_at.as_ref().unwrap().number, 2);
    assert_eq!(p.templates.syl[0].loops, 1.0);
}

// parity: KaraokeTemplates.VariablesAreReplacedAndUnknownOnesPlaced
#[test]
fn variables_are_replaced_and_unknown_ones_placed() {
    let mut vars = Variables::new();
    vars.insert("x".into(), Value::Number(10.5));
    vars.insert("y".into(), Value::Text("a".into()));
    vars.insert("start".into(), Value::Number(300.0));
    let where_at = Where {
        index: 7,
        number: 5,
        kind: "template".into(),
        effect: "template syl".into(),
        style: "Default".into(),
    };
    let mut reported = Vec::new();
    let out = run_text_template(
        "{$X,$y,$start,$NoSuch,$}",
        Some(&vars),
        Some(&where_at),
        None,
        |_| Evaluated::keep(),
        |level, w, at, message| {
            reported.push(Reported {
                level,
                where_at: w,
                at,
                message,
            });
        },
    );
    assert_eq!(out, "{10.5,a,300,$nosuch,$}");
    assert_eq!(reported.len(), 1);
    assert_eq!(reported[0].level, 2);
    assert_eq!(reported[0].where_at, Some(where_at));
    assert_eq!(
        reported[0].at,
        Some(At {
            start: 15,
            length: 7
        })
    );
    assert_eq!(
        reported[0].message,
        "Unknown variable name: nosuch\nIn karaoke template: {$X,$y,$start,$NoSuch,$}\n"
    );
}

// parity: KaraokeTemplates.TheModeLineChoosesTheModeAndOtherwiseKaraOKOnlyWordsDo
#[test]
fn the_mode_line_chooses_the_mode_and_otherwise_karaok_only_words_do() {
    let stock = vec![
        comment("template char", "{\\an5}"),
        comment("template syl style Main", "a"),
        comment("code syl", "tenv.wordy = 1"),
    ];
    assert_eq!(mode_of(None, &stock), Mode::Stock);
    assert_eq!(mode_of(Some(" KARAOK "), &stock), Mode::KaraOK);
    assert_eq!(
        mode_of(Some("Aegisub 3.2.2"), &[comment("template lword", "a")]),
        Mode::Stock
    );
    assert_eq!(
        mode_of(Some("something else"), &[comment("template lword", "a")]),
        Mode::KaraOK
    );
    for entry in [
        comment("template lsyl", "a"),
        comment("template furichar", "a"),
        comment("template word", "a"),
        comment("code char", "x = 1"),
        comment("template syl", "!k_retime(\"syl\", 0, 0)!"),
        comment("code line", "y = tenv.syll"),
        comment("template syl", "{\\pos($ci,0)}"),
        comment("template syl", "$LLEN"),
    ] {
        assert_eq!(
            mode_of(None, std::slice::from_ref(&entry)),
            Mode::KaraOK,
            "{} {}",
            entry.effect,
            entry.text
        );
    }
    assert_eq!(
        mode_of(None, &[dialogue("template lsyl", "a")]),
        Mode::Stock
    );
    assert_eq!(
        mode_of(None, &[comment("template syl", "$cia")]),
        Mode::Stock
    );
}

// parity: KaraokeTemplates.KaraOKLineClassesWriteTheirPartsAndKeepTheirUnit
#[test]
fn karaok_line_classes_write_their_parts_and_keep_their_unit() {
    let p = parse_templates(
        &[
            comment("template line j", "{\\pre}"),
            comment("template lword j", "{\\w}"),
            comment("template lchar j", "{\\c}"),
            comment("template lsyl", "{\\s}"),
        ],
        false,
        parse_num,
        Mode::KaraOK,
    );
    assert_eq!(p.templates.line.len(), 2);
    assert_eq!(p.templates.line[0].unit, Unit::Syl);
    assert_eq!(p.templates.line[1].id.as_deref(), Some("j"));
    assert_eq!(p.templates.line[1].pre, "{\\pre}");
    assert_eq!(p.templates.line[1].text, "{\\w}");
    assert_eq!(p.templates.line[1].unit, Unit::Word);
    assert_eq!(p.problems.len(), 1);
    assert_eq!(
        p.problems[0].message,
        "Unable to combine lchar class templates with the lword class this template has\n"
    );
    assert_eq!(p.problems[0].where_at.as_ref().unwrap().number, 3);
}

// parity: KaraokeTemplates.KaraOKUnitClassesFillTheirListsAndSylCharIsACharTemplate
#[test]
fn karaok_unit_classes_fill_their_lists_and_syl_char_is_a_char_template() {
    let p = parse_templates(
        &[
            comment("template word", "w"),
            comment("template syl char", "c"),
            comment("template furichar style Main", "f"),
            comment("template syl furi", "s"),
            comment("code word char", "x = 1"),
        ],
        false,
        parse_num,
        Mode::KaraOK,
    );
    assert_eq!(p.templates.word.len(), 2);
    assert_eq!(p.templates.chr.len(), 2);
    assert_eq!(p.templates.chr[0].text, "c");
    assert!(Rc::ptr_eq(&p.templates.chr[1], &p.templates.word[1]));
    assert_eq!(p.templates.furichar.len(), 1);
    assert_eq!(p.templates.furichar[0].stylegroup.as_deref(), Some("Main"));
    assert_eq!(p.templates.syl.len(), 1);
    assert_eq!(p.templates.syl[0].text, "s");
    assert!(p.templates.furi.is_empty());
    assert_eq!(p.problems.len(), 1);
    assert_eq!(
        p.problems[0].message,
        "Unable to combine furi class templates with the syl class this template has\n"
    );
}

// parity: KaraokeTemplates.StockModeKeepsCharAsAModifierAndLineAsTheText
#[test]
fn stock_mode_keeps_char_as_a_modifier_and_line_as_the_text() {
    let p = parse_templates(
        &[
            comment("template syl char", "c"),
            comment("template line", "l"),
            comment("template lword", "w"),
        ],
        false,
        parse_num,
        Mode::Stock,
    );
    assert_eq!(p.templates.syl.len(), 1);
    assert!(p.templates.syl[0].perchar);
    assert!(p.templates.chr.is_empty());
    assert_eq!(p.templates.line.len(), 2);
    assert_eq!(p.templates.line[0].text, "l");
    assert_eq!(p.templates.line[1].unit, Unit::Word);
}
