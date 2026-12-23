#![no_main]

use std::sync::atomic::AtomicBool;

use hikari_matroska::mux::chapters::{parse_chapters_ogm, parse_chapters_xml};
use hikari_matroska::mux::identify::parse_mkvmerge_identify_json;
use hikari_matroska::mux::mtxcfg::{MtxcfgPlace, import_mtxcfg};
use hikari_matroska::mux::runner::parse_gui_line;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|input: &[u8]| {
    let _ = parse_mkvmerge_identify_json(input);
    let _ = parse_chapters_xml(input);
    let place = MtxcfgPlace {
        this: None,
        relative: &|file| {
            let name = file.is_relative().then(|| file.to_string_lossy());
            name.map(|name| name.into_owned())
        },
        known: &[],
        cancel: &AtomicBool::new(false),
    };
    let _ = import_mtxcfg(input, place);
    if let Ok(text) = std::str::from_utf8(input) {
        let _ = parse_chapters_ogm(text, "en");
        for line in text.lines().take(32) {
            let _ = parse_gui_line(line);
        }
    }
});
