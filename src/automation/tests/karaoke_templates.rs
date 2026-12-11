use hikari_ass::load_ass;
use hikari_automation::karaoke_templates::*;
use hikari_document::SubtitleDocument;
use std::rc::Rc;
use std::time::{Duration, Instant};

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

fn ass_document(info: &str, events: &str) -> SubtitleDocument {
    let text = format!(
        "[Script Info]\n{info}\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n{events}"
    );
    SubtitleDocument::new(load_ass(text.as_bytes()).document)
}

fn comment_line(effect: &str, text: &str) -> String {
    format!("Comment: 0,0:00:00.00,0:00:00.00,Default,,0,0,0,{effect},{text}\n")
}

fn karaoke_lines(count: usize) -> String {
    let mut events = String::with_capacity(count * 120);
    for _ in 0..count {
        events.push_str(
            "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\k20}ka{\\k20}ra{\\k20}o{\\k20}ke {\\k20}lyrics {\\k20}long {\\k20}enough {\\k20}to {\\k20}copy\n",
        );
    }
    events
}

// parity: KaraokeTemplates.HeadtailSplitsAtTheFirstRunOfSpaces
#[test]
fn headtail_splits_at_the_first_run_of_spaces() {
    assert_eq!(headtail("syl  loop 3"), ("syl", "loop 3"));
    assert_eq!(headtail("syl"), ("syl", ""));
    assert_eq!(headtail(" syl"), ("", "syl"));
    assert_eq!(headtail("syl\t"), ("syl", ""));
    assert_eq!(lower("Template LINE"), "template line");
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

// parity: KaraokeTemplates.ExpressionsAreEvaluatedAndProblemsPlacedInTheWrittenText
#[test]
fn expressions_are_evaluated_and_problems_placed_in_the_written_text() {
    let mut vars = Variables::new();
    vars.insert("x".into(), Value::Number(100.0));
    vars.insert("actor".into(), Value::Text("a!b".into()));
    let eval = |e: &str| match e {
        "1+1" => Evaluated::text("2"),
        "nil" => Evaluated::keep(),
        _ => Evaluated {
            kind: EvaluatedKind::RuntimeError,
            text: "boom".into(),
        },
    };
    let mut reported = Vec::new();
    let out = run_text_template(
        "{\\pos($x,!1+1!)!nil!}{!bad!}",
        Some(&vars),
        Some(&Where::default()),
        None,
        eval,
        |level, w, at, message| {
            reported.push(Reported {
                level,
                where_at: w,
                at,
                message,
            });
        },
    );
    assert_eq!(out, "{\\pos(100,2)!nil!}{!bad!}");
    assert_eq!(reported.len(), 1);
    assert_eq!(
        reported[0].at,
        Some(At {
            start: 23,
            length: 5
        })
    );
    assert_eq!(
        reported[0].message,
        "Runtime error in template expression: boom\nExpression producing error: bad\nTemplate with expression: {\\pos($x,!1+1!)!nil!}{!bad!}\n"
    );

    reported.clear();
    run_text_template(
        "$actor!z!",
        Some(&vars),
        Some(&Where::default()),
        None,
        eval,
        |level, w, at, message| {
            reported.push(Reported {
                level,
                where_at: w,
                at,
                message,
            });
        },
    );
    assert_eq!(reported.len(), 1);
    assert!(reported[0].at.is_none());
}

// parity: KaraokeTemplates.ANamedTemplatesProblemNamesThePartItIsIn
#[test]
fn a_named_templates_problem_names_the_part_it_is_in() {
    let first = Where {
        index: 3,
        number: 3,
        kind: "template".into(),
        effect: "template line j".into(),
        style: "Default".into(),
    };
    let second = Where {
        index: 4,
        number: 4,
        kind: "template".into(),
        effect: "template line j".into(),
        style: "Default".into(),
    };
    let parts = vec![
        Part {
            text: "{\\t($start,$end)}".into(),
            where_at: first.clone(),
        },
        Part {
            text: "{$nosuch}".into(),
            where_at: second.clone(),
        },
    ];
    let mut vars = Variables::new();
    vars.insert("start".into(), Value::Number(0.0));
    vars.insert("end".into(), Value::Number(1000.0));
    let mut reported = Vec::new();
    let combined = format!("{}{}", parts[0].text, parts[1].text);
    run_text_template(
        &combined,
        Some(&vars),
        Some(&first),
        Some(&parts),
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
    assert_eq!(reported.len(), 1);
    assert_eq!(reported[0].where_at, Some(second));
    assert_eq!(
        reported[0].at,
        Some(At {
            start: 2,
            length: 7
        })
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

// parity: KaraokeTemplates.StockEffectsTranslateToKaraOKAndBack
#[test]
fn stock_effects_translate_to_karaok_and_back() {
    let pairs = [
        ("template syl noblank", "template syl noblank"),
        ("template line keeptags", "template lsyl keeptags"),
        ("template pre-line notext", "template line notext"),
        ("template pre-line fade loop 2", "template line fade loop 2"),
        ("template char", "template char"),
        ("template furi", "template furi"),
        ("code line", "code line"),
        ("code once", "code once"),
    ];
    for (stock, karaok) in pairs {
        assert_eq!(karaok_effect(stock), karaok, "{stock}");
        assert_eq!(stock_effect(karaok), stock, "{karaok}");
    }
    assert_eq!(
        karaok_effect("template syl char noblank"),
        "template char noblank"
    );
    assert_eq!(karaok_effect("template char syl"), "template char");
}

// parity: KaraokeTemplates.ADocumentWithoutTemplatesTakesTheGivenMode
#[test]
fn a_document_without_templates_takes_the_given_mode() {
    let karaoke = "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\k50}ka\n";
    let plain = ass_document("Title: t", karaoke);
    assert_eq!(document_mode(&plain, Mode::Stock), Mode::Stock);
    assert_eq!(document_mode(&plain, Mode::KaraOK), Mode::KaraOK);

    let stock = ass_document(
        "Title: t",
        &format!("Comment: 0,0:00:00.00,0:00:00.00,Default,,0,0,0,template pre-line,x\n{karaoke}"),
    );
    assert_eq!(document_mode(&stock, Mode::KaraOK), Mode::Stock);
    assert_eq!(
        document_mode(
            &ass_document("Karaoke Templater: Aegisub 3.2.2", karaoke),
            Mode::KaraOK
        ),
        Mode::Stock
    );
}

// parity: KaraokeTemplates.OnlyAModeLineOrATemplateLineDecidesTheMode
#[test]
fn only_a_mode_line_or_a_template_line_decides_the_mode() {
    assert_eq!(decided_mode(&ass_document("Title: t", "")), None);
    let dialogue_template = "Dialogue: 0,0:00:00.00,0:00:00.00,Default,,0,0,0,template lsyl,a\n";
    assert_eq!(
        decided_mode(&ass_document("Title: t", dialogue_template)),
        None
    );
    assert_eq!(
        decided_mode(&ass_document(
            "Title: t",
            &comment_line("Template lsyl", "a")
        )),
        Some(Mode::KaraOK)
    );
    assert_eq!(
        decided_mode(&ass_document(
            "Title: t",
            &comment_line("template syl", "a")
        )),
        Some(Mode::Stock)
    );
    let stock_then_karaok = format!(
        "{}{}",
        comment_line("template syl", "a"),
        comment_line("Code char", "x = 1")
    );
    assert_eq!(
        decided_mode(&ass_document("Title: t", &stock_then_karaok)),
        Some(Mode::KaraOK)
    );
    assert_eq!(
        decided_mode(&ass_document(
            "Karaoke Templater: other",
            &comment_line("fx", "a")
        )),
        Some(Mode::Stock)
    );
    assert_eq!(
        decided_mode(&ass_document("Karaoke Templater: other", "")),
        Some(Mode::Stock)
    );
    assert_eq!(
        decided_mode(&ass_document(
            "Karaoke Templater: karaOK",
            &comment_line("template syl", "a")
        )),
        Some(Mode::KaraOK)
    );
}

// parity: KaraokeTemplates.TheModeOfALargeDocumentIsQuickToWorkOut
#[test]
fn the_mode_of_a_large_document_is_quick_to_work_out() {
    let plain = ass_document("Title: t", &karaoke_lines(20_000));
    let decided_first = ass_document(
        "Title: t",
        &format!(
            "{}{}",
            comment_line("template lsyl", "a"),
            karaoke_lines(20_000)
        ),
    );
    let started = Instant::now();
    for _ in 0..100 {
        assert_eq!(document_mode(&plain, Mode::Stock), Mode::Stock);
        assert_eq!(document_mode(&decided_first, Mode::Stock), Mode::KaraOK);
    }
    assert!(started.elapsed() < Duration::from_millis(500));
}
