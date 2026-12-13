mod common;

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;

use hikari_fonts::{
    CatalogOrder, FontCatalogs, LoadAction, LoadChoice, RenameClash, font_catalogs_autosave_file,
    read_font_catalog_file, write_font_catalog_file,
};

use common::{TempDir, repo_root};

fn test_lower() -> Arc<dyn Fn(char) -> char + Send + Sync> {
    Arc::new(|c: char| match c {
        'A'..='Z' => (c as u8 + 32) as char,
        'Ł' => 'ł',
        'Ó' => 'ó',
        'Ź' => 'ź',
        'Ą' => 'ą',
        'Ę' => 'ę',
        'Ś' => 'ś',
        'Ć' => 'ć',
        _ => c,
    })
}

fn fixture(name: &str) -> PathBuf {
    repo_root().join("tests/fixtures/font-catalogs").join(name)
}

fn fonts_of(c: &FontCatalogs, name: &str) -> Vec<String> {
    c.find(name)
        .map_or_else(|| vec!["<none>".to_owned()], |cat| cat.fonts.clone())
}

// parity: FontCatalogs.ALegacyFileIsReadAndWrittenBackUnchanged
#[test]
fn a_legacy_file_is_read_and_written_back_unchanged() {
    let path = fixture("FontCatalogs.txt");
    let bytes = fs::read_to_string(&path).expect("read fixture");
    let text = read_font_catalog_file(&path).expect("decode fixture");
    let mut c = FontCatalogs::with_default_order(test_lower());
    c.load_text(&text);
    assert_eq!(c.names(), &["Anime", "Napisy", "Ąęść"]);
    assert_eq!(
        fonts_of(&c, "Anime"),
        vec!["Arial", "Gandhi Sans", "Łódź Sans"]
    );
    assert_eq!(c.serialize(), bytes);
    assert_eq!(fs::read_to_string(&path).expect("re-read"), bytes);
}

// parity: FontCatalogs.SaveWritesTheLegacyGrammarInMapOrder
#[test]
fn save_writes_the_legacy_grammar_in_map_order() {
    let mut c = FontCatalogs::with_default_order(test_lower());
    assert_eq!(c.serialize(), "");
    c.add_catalog("b");
    c.add_catalog("B");
    c.add_catalog("a");
    c.add_font("b", "Font Ż");
    c.add_font("b", "Font Ż");
    c.add_font("missing", "x");
    assert_eq!(c.names(), &["b", "B", "a"]);
    assert_eq!(
        c.serialize(),
        "\u{FEFF}B={\r\n}\r\na={\r\n}\r\nb={\r\n\tFont Ż\r\n}\r\n"
    );
}

// parity: FontCatalogs.MapOrderFollowsThePlatformsWideCharacters
#[test]
fn map_order_follows_the_platforms_wide_characters() {
    for order in [CatalogOrder::Utf16, CatalogOrder::Utf32] {
        let mut c = FontCatalogs::new(test_lower(), order);
        c.add_catalog("\u{FFFD}");
        c.add_catalog("\u{1F600}");
        let emoji_first = c.catalogs()[0].name == "\u{1F600}";
        assert_eq!(emoji_first, order == CatalogOrder::Utf16);
    }
}

// parity: FontCatalogs.FilesAreDecodedAsWxConvAutoDid
#[test]
fn files_are_decoded_as_wx_conv_auto_did() {
    let mut c = FontCatalogs::with_default_order(test_lower());
    c.load_text(&read_font_catalog_file(&fixture("latin1.txt")).expect("latin1"));
    c.load_text(&read_font_catalog_file(&fixture("utf16.txt")).expect("utf16"));
    assert_eq!(fonts_of(&c, "Polski"), vec!["Garamond ó"]);
    assert_eq!(fonts_of(&c, "UTF16"), vec!["MS Gothic"]);

    let dir = TempDir::new("decode");
    assert!(read_font_catalog_file(&dir.path().join("missing.txt")).is_none());
    fs::write(dir.path().join("empty.txt"), b"").expect("write empty");
    assert!(read_font_catalog_file(&dir.path().join("empty.txt")).is_none());
}

// parity: FontCatalogs.LoadingAFileCanReplaceRenameOrSkipEachCatalog
#[test]
fn loading_a_file_can_replace_rename_or_skip_each_catalog() {
    let file = FontCatalogs::parse(
        "junk\nAnime={\n\tArial\n\tImpact\n}\nZeta={\n\tTahoma\n}\nAnime={\n\tArial\n\tVerdana\n}\n",
    );
    assert_eq!(file.len(), 2);
    assert_eq!(file[0].name, "Anime");
    assert_eq!(file[0].fonts, vec!["Arial", "Impact", "Verdana"]);
    assert_eq!(file[1].name, "Zeta");

    let mut base = FontCatalogs::with_default_order(test_lower());
    base.load_text(&read_font_catalog_file(&fixture("FontCatalogs.txt")).expect("fixture"));

    let mut merged = base.clone();
    merged.apply(&file, &[]);
    assert_eq!(
        fonts_of(&merged, "Anime"),
        vec!["Arial", "Gandhi Sans", "Łódź Sans", "Impact", "Verdana"]
    );

    let mut replaced = base.clone();
    replaced.apply(
        &file,
        &[LoadChoice {
            action: LoadAction::Replace,
            new_name: String::new(),
        }],
    );
    assert_eq!(
        fonts_of(&replaced, "Anime"),
        vec!["Arial", "Impact", "Verdana"]
    );

    let mut renamed = base.clone();
    renamed.apply(
        &file,
        &[
            LoadChoice {
                action: LoadAction::Rename,
                new_name: "Anime (2)".to_owned(),
            },
            LoadChoice {
                action: LoadAction::Skip,
                new_name: String::new(),
            },
        ],
    );
    assert_eq!(fonts_of(&renamed, "Anime"), fonts_of(&base, "Anime"));
    assert_eq!(
        fonts_of(&renamed, "Anime (2)"),
        vec!["Arial", "Impact", "Verdana"]
    );
    assert!(renamed.find("Zeta").is_none());
    assert_eq!(
        renamed.names().last().map(String::as_str),
        Some("Anime (2)")
    );

    let mut skipped = base.clone();
    skipped.apply(
        &file,
        &[
            LoadChoice {
                action: LoadAction::Skip,
                new_name: String::new(),
            },
            LoadChoice {
                action: LoadAction::Merge,
                new_name: String::new(),
            },
        ],
    );
    assert_eq!(fonts_of(&skipped, "Anime"), fonts_of(&base, "Anime"));
    assert_eq!(fonts_of(&skipped, "Zeta"), vec!["Tahoma"]);

    let mut onto = base.clone();
    onto.apply(
        &FontCatalogs::parse("ANIME={\n\tImpact\n}\n"),
        &[LoadChoice {
            action: LoadAction::Replace,
            new_name: String::new(),
        }],
    );
    assert_eq!(fonts_of(&onto, "Anime"), vec!["Impact"]);
    assert!(onto.find("ANIME").is_none());
}

// parity: FontCatalogs.FilesAreWrittenWhereLegacyWroteThem
#[test]
fn files_are_written_where_legacy_wrote_them() {
    let dir = TempDir::new("write");
    let nested = dir.path().join("sub").join("FontCatalogs.txt");
    let mut c = FontCatalogs::with_default_order(test_lower());
    c.add_catalog("Main");
    c.add_font("Main", "Arial");
    let serialized = c.serialize();
    assert!(write_font_catalog_file(&nested, &serialized));
    assert_eq!(
        fs::read_to_string(&nested).expect("read written"),
        serialized
    );
    assert_eq!(font_catalogs_autosave_file(1), "FontCatalogsAutosave1.txt");
    assert_eq!(font_catalogs_autosave_file(3), "FontCatalogsAutosave3.txt");
}

// parity: FontCatalogs.RenameMovesTheFontsAndAsksWhenTheNameIsTaken
#[test]
fn rename_moves_the_fonts_and_asks_when_the_name_is_taken() {
    let mut c = FontCatalogs::with_default_order(test_lower());
    c.add_catalog("Old");
    c.add_font("Old", "Arial");
    c.add_font("Old", "Times");
    c.add_catalog("Other");
    c.add_font("Other", "Impact");
    c.add_font("Other", "Arial");

    let mut asked = false;
    assert!(!c.rename(
        "Old",
        "Other",
        Some(&mut || {
            asked = true;
            RenameClash::Cancel
        }),
    ));
    assert!(asked);
    assert_eq!(fonts_of(&c, "Old"), vec!["Arial", "Times"]);
    assert_eq!(fonts_of(&c, "Other"), vec!["Impact", "Arial"]);

    let mut merged = c.clone();
    assert!(merged.rename("Old", "Other", Some(&mut || RenameClash::Merge)));
    assert!(merged.find("Old").is_none());
    assert_eq!(fonts_of(&merged, "Other"), vec!["Impact", "Arial", "Times"]);
    assert_eq!(merged.names(), &["Other"]);

    let mut replaced = c.clone();
    assert!(replaced.rename("Old", "Other", Some(&mut || RenameClash::Replace)));
    assert!(replaced.find("Old").is_none());
    assert_eq!(fonts_of(&replaced, "Other"), vec!["Arial", "Times"]);
    assert_eq!(replaced.names(), &["Other"]);

    let mut fresh = c.clone();
    assert!(fresh.rename("Old", "Fresh", None));
    assert_eq!(fresh.names(), &["Fresh", "Other"]);
    assert_eq!(fonts_of(&fresh, "Fresh"), vec!["Arial", "Times"]);
}

// parity: FontCatalogs.LookupsAndTheSortedCatalog
#[test]
fn lookups_and_the_sorted_catalog() {
    let mut c = FontCatalogs::with_default_order(test_lower());
    c.add_catalog("Mix");
    c.add_font("Mix", "Żubr");
    c.add_font("Mix", "times");
    c.add_font("Mix", "Arial");
    assert_eq!(c.catalog_of("Arial"), "Mix");
    assert_eq!(c.catalog_of("Missing"), "");
    assert!(c.contains("Mix", "Arial"));
    assert!(!c.contains("Mix", "arial"));
    assert_eq!(
        c.sorted_fonts("Mix").expect("sorted"),
        &["Arial", "times", "Żubr"]
    );
    assert!(c.sorted_fonts("Nope").is_none());
    c.remove_font("Mix", "times");
    assert!(!c.contains("Mix", "times"));
    c.remove("Mix");
    assert!(c.find("Mix").is_none());
    assert!(c.names().is_empty());
}
