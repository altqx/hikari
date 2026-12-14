use crate::fixtures;
use hikari_ass::load_ass;
use hikari_hss::{CompileOptions, NoopGeneratorProvider, compile_to_ass, parse_hss};
use hikari_hss_session::{NotCarried, plan_convert};
use hikari_subtitle::{Line, LineFields, Record, SectionKind};
use std::collections::BTreeSet;

fn with_fixed_ids(hss: &[u8]) -> String {
    let doc = parse_hss(hss).document;
    let mut text = String::from_utf8(hss.to_vec()).unwrap();
    let ids = doc
        .header
        .seed
        .iter()
        .chain(doc.blocks.iter().filter_map(|b| b.id()));
    for (n, id) in ids.enumerate() {
        let fixed = format!("convert{}", char::from(b'a' + u8::try_from(n).unwrap()));
        text = text.replace(id.as_str(), &fixed);
    }
    text
}

fn events(lines: impl Iterator<Item = Line>) -> BTreeSet<(bool, Vec<u8>, Vec<u8>)> {
    lines
        .map(|l| (l.comment, l.style.clone(), l.text.clone()))
        .collect()
}

fn style_names<L: LineFields + Clone>(parts: &hikari_subtitle::DocumentParts<L>) -> Vec<Vec<u8>> {
    parts
        .sections
        .iter()
        .filter(|s| s.kind == SectionKind::Styles)
        .flat_map(|s| s.records.iter())
        .filter_map(|r| match r {
            Record::Style(s) => Some(s.name.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn convert_gives_the_expected_hss_and_compiles_back_every_line_and_style() {
    let source = fixtures().join("convert-basic.ass");
    let ass = std::fs::read(&source).unwrap();
    let plan = plan_convert(&source, &ass, &|p| p.ends_with("convert-basic.hss")).unwrap();

    assert_eq!(plan.target, fixtures().join("convert-basic.hss"));
    assert!(plan.target_exists);
    assert_eq!(plan.commit.removed, source);
    assert_eq!(plan.commit.added, std::slice::from_ref(&plan.target));
    assert_eq!(
        plan.not_carried,
        [
            NotCarried::ViewState {
                key: "Video Zoom Percent".to_owned()
            },
            NotCarried::ViewState {
                key: "Active Line".to_owned()
            },
        ]
    );
    let expected = std::fs::read_to_string(&plan.target).unwrap();
    assert_eq!(with_fixed_ids(&plan.hss), expected);

    let hss = parse_hss(&plan.hss).document;
    let compiled = compile_to_ass(
        &hss,
        None,
        &NoopGeneratorProvider,
        &CompileOptions::default(),
    )
    .unwrap();
    let original = load_ass(&ass).document;
    let tl_original = "どこへ行くの？".as_bytes();
    let kept = events(
        original
            .lines()
            .filter(|l| l.text != tl_original)
            .map(|l| (**l).clone()),
    );
    assert_eq!(events(compiled.document.lines().cloned()), kept);
    assert_eq!(style_names(&compiled.document), style_names(&original));
    assert!(expected.contains("source: どこへ行くの？"));
}
