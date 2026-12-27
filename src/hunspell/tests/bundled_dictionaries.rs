use hikari_hunspell::hunspell_spelling_loader;
use hikari_spelling::{
    SpellChecker, SpellMarkKind, SpellStatus, SpellingBackend, available_dictionaries,
    editor_marks, legacy_spelling_text,
};
use hikari_subtitle::SubtitleFormat;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf()
}

fn bundled_dictionaries_dir() -> Option<PathBuf> {
    if let Some(env_dir) = std::env::var_os("HIKARI_BUNDLED_DICTIONARIES") {
        let base = PathBuf::from(env_dir);
        let sub = base.join("Dictionary");
        if sub.is_dir() {
            return Some(sub);
        }
        if base.is_dir() {
            return Some(base);
        }
    }
    let local = repo_root().join("out/dictionaries");
    if local.join("en_US.dic").is_file() {
        return Some(local);
    }
    if std::env::var_os("HIKARI_REQUIRE_BUNDLED_DICTIONARIES").is_some() {
        panic!(
            "HIKARI_REQUIRE_BUNDLED_DICTIONARIES is set but bundled dictionaries were not found"
        );
    }
    None
}

struct FixtureWord {
    dictionary: String,
    right: bool,
    text: String,
}

fn fixture_words() -> Vec<FixtureWord> {
    let path = repo_root().join("tests/fixtures/spelling/bundled_words.txt");
    let content = fs::read_to_string(path).unwrap();
    content
        .lines()
        .filter_map(|raw| {
            let line = raw.strip_suffix('\r').unwrap_or(raw);
            if line.is_empty() || line.starts_with('#') {
                return None;
            }
            let mut parts = line.splitn(3, '\t');
            let dictionary = parts.next()?.to_owned();
            let right = parts.next()? == "right";
            let text = parts.next()?.to_owned();
            Some(FixtureWord {
                dictionary,
                right,
                text,
            })
        })
        .collect()
}

#[test]
fn the_folder_lists_every_language() {
    let Some(dir) = bundled_dictionaries_dir() else {
        return;
    };
    let mut symbols = available_dictionaries(&dir);
    symbols.sort();
    assert_eq!(
        symbols,
        vec![
            "en_US", "id_ID", "ko_KR", "pl", "pt_BR", "pt_PT", "ru_RU", "ta_IN", "th_TH", "vi_VN"
        ]
    );
}

#[test]
fn each_knows_its_words_and_rejects_misspellings() {
    let Some(dir) = bundled_dictionaries_dir() else {
        return;
    };
    let words = fixture_words();
    assert_eq!(words.len(), 43);
    let loader = hunspell_spelling_loader();
    let mut loaded: BTreeMap<String, Box<dyn SpellingBackend>> = BTreeMap::new();
    for word in &words {
        let backend = loaded.entry(word.dictionary.clone()).or_insert_with(|| {
            let aff = dir.join(format!("{}.aff", word.dictionary));
            let dic = dir.join(format!("{}.dic", word.dictionary));
            loader(&aff, &dic).unwrap_or_else(|| panic!("load {}", word.dictionary))
        });
        assert_eq!(
            backend.spell(&word.text),
            word.right,
            "{}: {}",
            word.dictionary,
            word.text
        );
    }
    assert_eq!(loaded.len(), 10);
}

#[test]
fn mixed_lines_mark_only_real_misspellings() {
    let Some(dir) = bundled_dictionaries_dir() else {
        return;
    };
    let mut checker = SpellChecker::from_folder(dir, Some(hunspell_spelling_loader()));
    assert_eq!(checker.initialize("en_US"), SpellStatus::Ready);
    let spelling = legacy_spelling_text(false);
    let marked = |checker: &mut SpellChecker, text: &str| -> Vec<String> {
        editor_marks(text, SubtitleFormat::Ass, checker, &spelling, true)
            .marks
            .into_iter()
            .filter_map(|m| match m.kind {
                SpellMarkKind::Misspell(ms) => Some(ms.word),
                SpellMarkKind::Bracket => None,
            })
            .collect()
    };
    assert_eq!(
        marked(&mut checker, "Hello spelling, 안녕하세요 학교!"),
        Vec::<String>::new()
    );
    assert_eq!(
        marked(&mut checker, "Hello speling, 안녕하세여 학교!"),
        vec!["speling", "안녕하세여"]
    );
    assert_eq!(
        marked(&mut checker, r"{\i1}The źdźbło{\i0} spelling"),
        Vec::<String>::new()
    );
    assert_eq!(marked(&mut checker, "The źdźbłoo"), vec!["źdźbłoo"]);
    assert_eq!(
        marked(&mut checker, "வணக்கம் தமிழ் spelling"),
        Vec::<String>::new()
    );
    assert_eq!(
        marked(&mut checker, "வணக்கமம தமிழ் speling"),
        vec!["வணக்கமம", "speling"]
    );
    assert_eq!(marked(&mut checker, "ภาษา spelling"), Vec::<String>::new());
    assert_eq!(
        marked(&mut checker, "привет субтитры spelling"),
        Vec::<String>::new()
    );
    assert_eq!(
        marked(&mut checker, "приветт субтитры speling"),
        vec!["приветт", "speling"]
    );
    assert_eq!(
        marked(
            &mut checker,
            "selamat menerjemahkan tiếng chào hoà coração ônibus autocarro"
        ),
        Vec::<String>::new()
    );
    assert_eq!(
        marked(&mut checker, "selamatt tiếngg coraçãoo speling"),
        vec!["selamatt", "tiếngg", "coraçãoo", "speling"]
    );
    for primary in ["pl", "ru_RU", "id_ID", "vi_VN", "pt_BR", "pt_PT"] {
        assert_eq!(checker.initialize(primary), SpellStatus::Ready);
        assert_eq!(
            marked(&mut checker, "Hello speling, приветт, 안녕하세여 학교!"),
            vec!["speling", "приветт", "안녕하세여"]
        );
    }
}
