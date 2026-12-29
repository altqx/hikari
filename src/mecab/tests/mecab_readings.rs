use hikari_audio_core::{ReadingWord, suggest_readings};
use hikari_mecab::MecabAnalyzer;
use hikari_seams::{MorphAnalyzer, MorphToken};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

fn unidic_dir() -> PathBuf {
    PathBuf::from(env!("HIKARI_UNIDIC_DIR"))
}

fn unidic() -> Arc<MecabAnalyzer> {
    static ANALYZER: OnceLock<Arc<MecabAnalyzer>> = OnceLock::new();
    Arc::clone(ANALYZER.get_or_init(|| {
        Arc::new(
            MecabAnalyzer::open(&unidic_dir()).unwrap_or_else(|e| {
                panic!("failed to open UniDic at {}: {e}", unidic_dir().display())
            }),
        )
    }))
}

fn suggested(text: &str) -> String {
    let analyzer = unidic();
    let utf16 = |s: &str| s.encode_utf16().collect::<Vec<u16>>();
    let analyze = |piece: &[u16]| {
        words(&analyzer, &String::from_utf16_lossy(piece))
            .into_iter()
            .map(|word| ReadingWord {
                surface: utf16(&word.surface),
                reading: utf16(&word.reading),
            })
            .collect::<Vec<_>>()
    };
    suggest_readings(&utf16(text), &analyze)
        .into_iter()
        .map(|run| {
            format!(
                "{}|{}",
                String::from_utf16_lossy(&run.base),
                String::from_utf16_lossy(&run.suggested)
            )
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn words(analyzer: &MecabAnalyzer, text: &str) -> Vec<MorphToken> {
    let mut out = Vec::new();
    analyzer.tokenize(text, &mut out);
    out
}

#[test]
fn words_with_their_kana_form() {
    let analyzer = unidic();
    assert!(analyzer.is_available());
    let tokens = words(&analyzer, "永遠に続く");
    assert_eq!(tokens.len(), 3);
    assert_eq!(tokens[0].surface, "永遠");
    assert_eq!(tokens[0].reading, "エイエン");
    assert_eq!(tokens[1].surface, "に");
    assert_eq!(tokens[1].reading, "ニ");
    assert_eq!(tokens[2].surface, "続く");
    assert_eq!(tokens[2].reading, "ツヅク");
    assert!(words(&analyzer, "").is_empty());
}

#[test]
fn lyric_lines() {
    assert_eq!(suggested("君の涙を抱きしめて"), "君|きみ 涙|なみだ 抱|だ");
    assert_eq!(suggested("生まれ変わってもまた会おう"), "生|う 変|か 会|あ");
    assert_eq!(
        suggested("二人で歩いた何処までも"),
        "二人|ふたり 歩|ある 何処|どこ"
    );
    assert_eq!(suggested("一人きりの帰り道"), "一人|ひとり 帰|かえ 道|みち");
    assert_eq!(
        suggested("煌めく星が降る夜に"),
        "煌|きら 星|ほし 降|ふ 夜|よる"
    );
    assert_eq!(
        suggested("{\\k20}永遠{\\k30}に\\N続く{\\k10}夢"),
        "永遠|えいえん 続|つづ 夢|ゆめ"
    );
}

#[test]
fn a_folder_with_a_space_and_non_ascii_characters() {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let folder = std::env::temp_dir().join(format!(
        "hikari-mecab-{}-{stamp}-ふりがな dictionary ü",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    for entry in std::fs::read_dir(unidic_dir()).unwrap() {
        let entry = entry.unwrap();
        let target = folder.join(entry.file_name());
        if std::fs::hard_link(entry.path(), &target).is_err() {
            std::fs::copy(entry.path(), &target).unwrap();
        }
    }

    {
        let analyzer = MecabAnalyzer::open(&folder).expect("open non-ASCII folder with space");
        let tokens = words(&analyzer, "夢");
        assert_eq!(tokens.len(), 1);
        assert_eq!(tokens[0].reading, "ユメ");
    }

    let _ = std::fs::remove_dir_all(&folder);
}

#[test]
fn a_folder_that_is_no_dictionary() {
    let missing = Path::new("no-such-dictionary-for-hikari-mecab-test");
    let err = MecabAnalyzer::open(missing)
        .err()
        .expect("missing dictionary must fail");
    assert!(!err.to_string().is_empty());
}

#[test]
fn readings_from_two_threads() {
    let _ = unidic();
    let first = std::thread::spawn(|| {
        let mut last = String::new();
        for _ in 0..50 {
            last = suggested("桜舞い散る春の日に");
        }
        last
    });
    let second = std::thread::spawn(|| {
        let mut last = String::new();
        for _ in 0..50 {
            last = suggested("刹那の光を追いかけて");
        }
        last
    });
    assert_eq!(first.join().unwrap(), "桜|さくら 舞|ま 散|ち 春|はる 日|ひ");
    assert_eq!(second.join().unwrap(), "刹那|せつな 光|ひかり 追|お");
}
