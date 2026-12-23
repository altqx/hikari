#![forbid(unsafe_code)]

use std::hint::black_box;
use std::time::Instant;

use hikari_ass::{SaveOptions, encode_ass};
use hikari_document::SubtitleDocument;
use hikari_hss::{ImportOptions, encode_hss, import_ass, parse_hss};
use hikari_hss_session::{HssBinding, open_hss};
use hikari_subtitle::SharedLine;

const LINES: usize = 50_000;

fn episode() -> Vec<u8> {
    let mut ass = String::from("[Script Info]\nScriptType: v4.00+\n\n[Events]\n");
    for i in 0..LINES {
        let (h, m, s) = (i / 3_600, i / 60 % 60, i % 60);
        ass.push_str(&format!(
            "Dialogue: 0,{h}:{m:02}:{s:02}.00,{h}:{m:02}:{s:02}.90,Default,Mika,0,0,0,,{{\\i1}}Line {i}{{\\i0}} with some text\n"
        ));
    }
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
    let file = episode();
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
}
