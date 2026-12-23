use std::path::Path;
use std::{env, fs, process};

use hikari_audio_core::wav_bytes_16bit_mono;
use hikari_font_sys::LibassFontService;
use hikari_hunspell::hunspell_spelling_loader;
use hikari_libass::probe_fork_dependency_load;
use hikari_mecab::LazyMecabAnalyzer;
use hikari_pcre2::Pcre2Engine;
use hikari_seams::{MorphAnalyzer, RegexEngine, RegexFlags, TextMeasurePort, TextMeasureStyle};

use crate::{UNIDIC_DIR_ENV, unidic_candidate_dirs};

type LibraryUse = fn(&Path) -> Result<(), String>;

const LIBRARIES: [(&str, LibraryUse); 6] = [
    ("PCRE2", find_with_pcre2),
    ("fonts", measure_text),
    ("libass", |_| probe_fork_dependency_load().map(drop)),
    ("Hunspell", check_spelling),
    ("MeCab", read_japanese),
    ("FFMS2", decode_audio),
];

/// Uses each C library of the program once, as the app does, and prints one line for each. Returns whether all of them worked.
pub fn check_libraries(program_dir: &Path) -> bool {
    let mut all_work = true;
    for (name, use_library) in LIBRARIES {
        match use_library(program_dir) {
            Ok(()) => println!("{name}: ok"),
            Err(err) => {
                println!("{name}: FAILED: {err}");
                all_work = false;
            }
        }
    }
    all_work
}

fn expect<T: PartialEq + std::fmt::Debug>(got: T, wanted: T) -> Result<(), String> {
    if got == wanted {
        Ok(())
    } else {
        Err(format!("got {got:?}, expected {wanted:?}"))
    }
}

fn find_with_pcre2(_: &Path) -> Result<(), String> {
    let regex = Pcre2Engine::new()
        .compile(r"(?<=\{)\\pos\((\d+),", RegexFlags::default())
        .map_err(|err| format!("{err:?}"))?;
    let found = regex
        .find_at(r"{\pos(12,34)}", 0)
        .map_err(|err| format!("{err:?}"))?;
    expect(found.map(|found| found.range), Some(1..9))
}

fn measure_text(_: &Path) -> Result<(), String> {
    let style = TextMeasureStyle::default();
    let extents = LibassFontService::new()
        .text_measure_port()
        .measure(&style, "HikariSub")
        .ok_or_else(|| format!("no font for {}", style.font_family))?;
    if extents.width > 0.0 && extents.height > 0.0 {
        Ok(())
    } else {
        Err(format!("empty size {extents:?}"))
    }
}

fn check_spelling(program_dir: &Path) -> Result<(), String> {
    let affixes = program_dir.join("Dictionary").join("en_US.aff");
    let mut dictionary = hunspell_spelling_loader()(&affixes, &affixes.with_extension("dic"))
        .ok_or_else(|| format!("cannot load {}", affixes.display()))?;
    expect(
        ["subtitle", "subtittle"].map(|word| dictionary.spell(word)),
        [true, false],
    )
}

fn read_japanese(program_dir: &Path) -> Result<(), String> {
    let from_env = env::var_os(UNIDIC_DIR_ENV);
    let folders = unidic_candidate_dirs(from_env.as_ref().map(Path::new), None, Some(program_dir));
    let analyzer = LazyMecabAnalyzer::new(folders);
    let mut tokens = Vec::new();
    analyzer.tokenize("永遠に続く", &mut tokens);
    let readings: Vec<_> = tokens.iter().map(|token| token.reading.as_str()).collect();
    expect(readings, vec!["エイエン", "ニ", "ツヅク"])
}

fn decode_audio(_: &Path) -> Result<(), String> {
    const SAMPLES: usize = 4800;
    let wav = wav_bytes_16bit_mono(48_000, &[0; SAMPLES]).map_err(|err| format!("{err:?}"))?;
    let path = env::temp_dir().join(format!("hikarisub-library-check-{}.wav", process::id()));
    fs::write(&path, wav).map_err(|err| format!("{}: {err}", path.display()))?;
    let counted = count_samples(&path);
    let _ = fs::remove_file(&path);
    expect(counted?, SAMPLES as i64)
}

#[cfg(feature = "vcpkg")]
fn count_samples(path: &Path) -> Result<i64, String> {
    use hikari_ffms2::index_file::{first_audio_track, read_or_index};
    use hikari_ffms2::media::{AudioSource, Delay, Indexer, MediaError, init};

    let text = |err: MediaError| String::from_utf8_lossy(&err.0).into_owned();
    let name = path.as_os_str().as_encoded_bytes();
    init();
    let indexer = Indexer::open(name).map_err(text)?;
    let track = first_audio_track(&indexer).ok_or("no audio track")?;
    let index =
        read_or_index(path, indexer, Some(track), None, true, &mut |_, _| true).map_err(text)?;
    let source = AudioSource::open(name, track, &index, Delay::FirstVideoTrack).map_err(text)?;
    Ok(source.properties().sample_count)
}

#[cfg(not(feature = "vcpkg"))]
fn count_samples(_: &Path) -> Result<i64, String> {
    Err("this build has no FFMS2".to_owned())
}
