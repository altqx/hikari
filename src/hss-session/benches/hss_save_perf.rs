#![forbid(unsafe_code)]

use std::collections::BTreeSet;
use std::hint::black_box;
use std::sync::Arc;
use std::time::Instant;

use hikari_ass::{SaveOptions, encode_ass, load_ass};
use hikari_document::SubtitleDocument;
use hikari_hss::{GeneratedAssLine, ImportOptions, encode_hss, import_ass, parse_hss};
use hikari_hss_session::{GeneratedLines, GeneratedView, HssBinding, ShownScript, open_hss};
use hikari_subtitle::SharedLine;

const LINES: usize = 50_000;
const GENERATED: usize = 20_000;
const GENERATED_OF_A_SOURCE: usize = 100;

fn episode_ass(lines: usize) -> String {
    let mut ass = String::from("[Script Info]\nScriptType: v4.00+\n\n[Events]\n");
    for i in 0..lines {
        let (h, m, s) = (i / 3_600, i / 60 % 60, i % 60);
        ass.push_str(&format!(
            "Dialogue: 0,{h}:{m:02}:{s:02}.00,{h}:{m:02}:{s:02}.90,Default,Mika,0,0,0,,{{\\i1}}Line {i}{{\\i0}} with some text\n"
        ));
    }
    ass
}

fn episode(lines: usize) -> Vec<u8> {
    let ass = episode_ass(lines);
    let options = ImportOptions {
        generators_as_lines: true,
        ..ImportOptions::default()
    };
    let imported = import_ass(ass.as_bytes(), &options).expect("the episode converts");
    encode_hss(&imported.document)
}

fn edit_every(document: &mut SubtitleDocument, step: usize) {
    let mut at = 0;
    document.update_lines(|line| {
        at += 1;
        (at % step == 1 || step == 1).then(|| {
            let mut line = (**line).clone();
            line.text.extend_from_slice(b" again");
            SharedLine::new(line)
        })
    });
}

fn generated(document: &SubtitleDocument) -> GeneratedView {
    let binding = HssBinding::of(document).expect("an .hss document");
    let made = |line: &SharedLine, nth: usize| GeneratedAssLine {
        comment: false,
        layer: nth as i64,
        start: line.start.value,
        end: line.end.value,
        style: "Default".to_owned(),
        actor: String::new(),
        margin_left: 0,
        margin_right: 0,
        margin_vertical: 0,
        effect: "fx".to_owned(),
        text: format!("{{\\pos(960,540)\\blur2\\c&H00FF00&\\t(0,200,\\fscx120)}}part {nth}"),
        extradata: Vec::new(),
        place: None,
    };
    let sources = document.lines().take(GENERATED / GENERATED_OF_A_SOURCE);
    let lines: GeneratedLines = sources
        .map(|line| {
            let id = binding.hss_id(line.id).expect("a source");
            let lines = (0..GENERATED_OF_A_SOURCE).map(|nth| made(line, nth));
            (id, lines.collect())
        })
        .collect();
    GeneratedView {
        lines: Arc::new(lines),
        ..GeneratedView::default()
    }
}

/// From a changed Line in the middle of the file to the script the renderer gets.
fn time_script(name: &str, document: &SubtitleDocument, view: Option<&GeneratedView>) {
    let options = SaveOptions {
        renderer: true,
        ..SaveOptions::default()
    };
    let lines: Vec<_> = document.lines().map(|line| line.id).collect();
    let id = lines[lines.len() / 2];
    let mut document = document.clone();
    let mut kept = ShownScript::default();
    let mut typed = 0;
    time(name, || {
        typed += 1;
        let mut line = (**document.line(id).expect("the line")).clone();
        line.text = format!("typed {typed}").into_bytes();
        document.replace_line(SharedLine::new(line));
        kept.write(&document, view, &BTreeSet::new(), options)
    });
}

fn time<T>(name: &str, mut op: impl FnMut() -> T) {
    black_box(op());
    let mut ms: Vec<f64> = (0..15)
        .map(|_| {
            let start = Instant::now();
            black_box(op());
            start.elapsed().as_secs_f64() * 1_000.0
        })
        .collect();
    ms.sort_by(f64::total_cmp);
    println!("{name}: p50={:.1} ms  max={:.1} ms", ms[7], ms[14]);
}

fn main() {
    let file = episode(LINES);
    let opened = SubtitleDocument::new(open_hss(&file, None).document);
    let edited = |step| {
        let mut document = opened.clone();
        edit_every(&mut document, step);
        document
    };
    let save = |document: &SubtitleDocument| {
        HssBinding::of(document)
            .expect("an .hss document")
            .encode(document)
            .expect("the edit fits")
            .bytes
    };
    let one_line = edited(LINES);
    let every_line = edited(1);

    time("hss_session.parse.50k_lines", || parse_hss(&file));
    time("hss_session.open.50k_lines", || open_hss(&file, None));
    time("hss_session.save_one_edit.50k_lines", || save(&one_line));
    time("hss_session.save_all_edited.50k_lines", || {
        save(&every_line)
    });
    time("hss_session.ass_save_one_edit.50k_lines", || {
        encode_ass(one_line.parts(), SaveOptions::default())
    });

    for lines in [500, LINES] {
        let ass = SubtitleDocument::new(load_ass(episode_ass(lines).as_bytes()).document);
        time_script(&format!("typed_to_script.ass.{lines}_lines"), &ass, None);
        let hss = SubtitleDocument::new(open_hss(&episode(lines), None).document);
        time_script(&format!("typed_to_script.hss.{lines}_lines"), &hss, None);
        let name = format!("typed_to_script.hss.{lines}_lines_and_{GENERATED}_generated");
        time_script(&name, &hss, Some(&generated(&hss)));
        let encoded = || encode_ass(hss.parts(), SaveOptions::default());
        time(&format!("encode_all.hss.{lines}_lines"), encoded);
    }
}
