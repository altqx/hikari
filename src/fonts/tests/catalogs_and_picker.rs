mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use hikari_fonts::{
    CatalogOrder, FontAttachment, FontCatalogs, FontCollection, FontError, FontFamilies,
    FontFamilyFilter, FontListPlatform, FontReport, FontRequest, FontServiceEnvironment,
    FontServicePort, LoadAction, LoadChoice, PickerResolutionKind, ReimportCheck, RenameClash,
    RequestReport, ResolvedFace, SelectionStage, SystemFace, catalog_choices,
    catalog_list_partial_index, catalog_view, family_check, filter_characters,
    font_catalogs_autosave_file, font_list_name_index, font_list_partial_index,
    load_external_fonts, picker_resolution, read_font_catalog_file, write_font_catalog_file,
};

use common::{TempDir, load_ass_doc, repo_root};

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

struct ListedFace {
    family: String,
    glyphs: Vec<char>,
}

struct ListingFonts {
    faces: Vec<ListedFace>,
    listings: AtomicUsize,
    checked: Mutex<Vec<Vec<char>>>,
}

impl ListingFonts {
    fn new(faces: Vec<(&str, &str)>) -> Self {
        Self {
            faces: faces
                .into_iter()
                .map(|(f, g)| ListedFace {
                    family: f.to_owned(),
                    glyphs: g.chars().collect(),
                })
                .collect(),
            listings: AtomicUsize::new(0),
            checked: Mutex::new(Vec::new()),
        }
    }
}

impl FontServicePort for ListingFonts {
    fn resolve(
        &self,
        _environment: &FontServiceEnvironment,
        _requests: &[FontRequest],
    ) -> Result<FontReport, FontError> {
        Err(FontError::RendererUnavailable)
    }

    fn system_faces(&self) -> Vec<SystemFace> {
        self.faces
            .iter()
            .map(|f| SystemFace {
                families: vec![f.family.clone(), format!("{} Alias", f.family)],
                path: format!("/fonts/{}.ttf", f.family),
                ..SystemFace::default()
            })
            .collect()
    }

    fn picker_faces(&self, env: &FontServiceEnvironment) -> Vec<SystemFace> {
        self.listings.fetch_add(1, Ordering::Relaxed);
        let mut out = if env.system_fonts {
            self.system_faces()
        } else {
            Vec::new()
        };
        for font in &env.external_fonts {
            let fname = Path::new(&font.name)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            out.push(SystemFace {
                families: vec![format!("External {fname}")],
                external_file: font.name.clone(),
                ..SystemFace::default()
            });
        }
        out
    }

    fn faces_cover(
        &self,
        list: &[SystemFace],
        _env: &FontServiceEnvironment,
        characters: &[char],
    ) -> Vec<bool> {
        self.checked.lock().expect("lock").push(characters.to_vec());
        list.iter()
            .enumerate()
            .map(|(i, _)| {
                let glyphs = self.faces.get(i).map_or(&[][..], |f| f.glyphs.as_slice());
                characters
                    .iter()
                    .all(|c| glyphs.is_empty() || glyphs.contains(c))
            })
            .collect()
    }

    fn collect(
        &self,
        _script: &[u8],
        _env: &FontServiceEnvironment,
        _cancel: Option<&AtomicBool>,
    ) -> Result<FontCollection, FontError> {
        Err(FontError::RendererUnavailable)
    }

    fn verify_reimport(
        &self,
        _script: &[u8],
        _collection: &FontCollection,
        _default_family: &str,
    ) -> Result<ReimportCheck, FontError> {
        Err(FontError::RendererUnavailable)
    }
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

// parity: FontCatalogs.LoadReadsWhatLegacyRead
#[test]
fn load_reads_what_legacy_read() {
    let text = read_font_catalog_file(&fixture("quirks.txt")).expect("read quirks");
    let mut c = FontCatalogs::with_default_order(test_lower());
    c.load_text(&text);
    assert_eq!(c.names(), &["  Spaced ", "", "Second", "Empty"]);
    assert_eq!(fonts_of(&c, "  Spaced "), vec!["Arial", "ARIAL"]);
    assert_eq!(fonts_of(&c, ""), vec!["Verdana"]);
    assert_eq!(fonts_of(&c, "Second"), vec!["Third={"]);
    assert!(fonts_of(&c, "Empty").is_empty());
    assert_eq!(
        c.serialize(),
        "\u{FEFF}={\r\n\tVerdana\r\n}\r\n  Spaced ={\r\n\tArial\r\n\tARIAL\r\n}\r\nEmpty={\r\n}\r\nSecond={\r\n\tThird={\r\n}\r\n"
    );

    let mut cased = FontCatalogs::with_default_order(test_lower());
    cased.load_text("A={\n\tArial\n}\na={\n\tTahoma\n}\n");
    assert_eq!(cased.names(), &["A", "a"]);
    assert_eq!(fonts_of(&cased, "A"), vec!["Arial"]);
    assert_eq!(fonts_of(&cased, "a"), vec!["Tahoma"]);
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

// parity: FontCatalogs.LoadingAnotherFileMerges
#[test]
fn loading_another_file_merges() {
    let mut c = FontCatalogs::with_default_order(test_lower());
    c.load_text(&read_font_catalog_file(&fixture("FontCatalogs.txt")).expect("fixture"));
    c.load_text("Anime={\n\tArial\n\tImpact\n}\nZeta={\n\tTahoma\n}\n");
    assert_eq!(
        fonts_of(&c, "Anime"),
        vec!["Arial", "Gandhi Sans", "Łódź Sans", "Impact"]
    );
    assert_eq!(c.names().last().map(String::as_str), Some("Zeta"));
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

// parity: FontCatalogs.RenamingOntoItsOwnNameKeepsTheFonts
#[test]
fn renaming_onto_its_own_name_keeps_the_fonts() {
    let mut c = FontCatalogs::with_default_order(test_lower());
    c.add_catalog("Same");
    c.add_font("Same", "Arial");
    assert!(c.rename("Same", "Same", Some(&mut || RenameClash::Replace)));
    assert_eq!(fonts_of(&c, "Same"), vec!["Arial"]);
    assert_eq!(c.names(), &["Same"]);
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

// parity: FontCatalogs.CollectingFromSubtitlesAddsStylesAndFnTags
#[test]
fn collecting_from_subtitles_adds_styles_and_fn_tags() {
    let doc = load_ass_doc(
        "[Script Info]\nScriptType: v4.00+\n\n[V4+ Styles]\n\
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, \
Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, \
Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n\
Style: Default,Arial,40,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,0,0,7,10,10,10,1\n\
Style: Sign,Gandhi Sans,40,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,0,0,7,10,10,10,1\n\n\
[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,{\\fnTimes}hi {\\fnARIAL}again\n\
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\p1\\fnDrawingFont}m 0 0\n\
Comment: 0,0:00:02.00,0:00:03.00,Default,,0,0,0,,{\\fnCommentFont}ignored\n",
    );
    let mut c = FontCatalogs::with_default_order(test_lower());
    assert!(!c.collect("Missing", false, &[&doc]));
    c.add_catalog("Collected");
    c.add_font("Collected", "Existing");
    assert!(c.collect("Collected", false, &[&doc]));
    assert_eq!(
        fonts_of(&c, "Collected"),
        vec!["Existing", "Arial", "Gandhi Sans", "Times"]
    );
    assert!(c.collect("Collected", true, &[&doc]));
    assert_eq!(
        fonts_of(&c, "Collected"),
        vec!["Arial", "Gandhi Sans", "Times"]
    );
}

// parity: FontPicker.TheCatalogChoiceInsertsItsTwoEntriesAsLegacyDid
#[test]
fn the_catalog_choice_inserts_its_two_entries_as_legacy_did() {
    let names = vec!["Anime".to_owned(), "Signs".to_owned()];
    assert_eq!(
        catalog_choices(&names, "All", "Uncategorized"),
        vec!["All", "Uncategorized", "Anime", "Signs"]
    );
    assert_eq!(
        catalog_choices(&[], "All", "Uncategorized"),
        vec!["Uncategorized", "All"]
    );
}

// parity: FontPicker.CatalogViewsOfTheFontList
#[test]
fn catalog_views_of_the_font_list() {
    let mut catalogs = FontCatalogs::with_default_order(test_lower());
    catalogs.add_catalog("Anime");
    catalogs.add_font("Anime", "Times");
    catalogs.add_font("Anime", "Arial");
    catalogs.add_font("Anime", "Missing");
    let fonts = vec!["Arial".to_owned(), "Impact".to_owned(), "Times".to_owned()];
    assert_eq!(catalog_view(0, "", &fonts, &mut catalogs), fonts);
    assert_eq!(catalog_view(1, "", &fonts, &mut catalogs), vec!["Impact"]);
    assert_eq!(
        catalog_view(2, "Anime", &fonts, &mut catalogs),
        vec!["Arial", "Times"]
    );
}

// parity: FontPicker.PartialNamesSelectAsLegacyDid
#[test]
fn partial_names_select_as_legacy_did() {
    let lower = test_lower();
    let fonts: Vec<String> = [
        "Arial",
        "Arial Black",
        "Calibri",
        "Cambria",
        "Impact",
        "Tahoma",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect();
    assert_eq!(font_list_partial_index(&fonts, "", lower.as_ref()), Some(0));
    assert_eq!(
        font_list_partial_index(&fonts, "cal", lower.as_ref()),
        Some(2)
    );
    assert_eq!(
        font_list_partial_index(&fonts, "CAM", lower.as_ref()),
        Some(3)
    );
    assert_eq!(
        font_list_partial_index(&fonts, "arial b", lower.as_ref()),
        Some(1)
    );
    assert_eq!(
        font_list_partial_index(&fonts, "b", lower.as_ref()),
        Some(2)
    );
    assert_eq!(
        font_list_partial_index(&fonts, "cx", lower.as_ref()),
        Some(2)
    );
    assert_eq!(
        font_list_partial_index(&fonts, "zz", lower.as_ref()),
        Some(0)
    );
    assert_eq!(font_list_partial_index(&[], "a", lower.as_ref()), None);
    assert_eq!(
        font_list_name_index(&fonts, "IMPACT", lower.as_ref()),
        Some(4)
    );
    assert_eq!(font_list_name_index(&fonts, "Tah", lower.as_ref()), Some(5));
    assert_eq!(catalog_list_partial_index(&fonts, "", lower.as_ref()), 0);
    assert_eq!(catalog_list_partial_index(&fonts, "ca", lower.as_ref()), 2);
    assert_eq!(catalog_list_partial_index(&[], "a", lower.as_ref()), 0);
}

// parity: FontPicker.FamiliesAreListedFilteredAndKeptAsLegacyDid
#[test]
fn families_are_listed_filtered_and_kept_as_legacy_did() {
    let service = ListingFonts::new(vec![
        ("Times", "ab"),
        ("arial", ""),
        ("Arial", "a"),
        ("Comic", "b"),
        ("Times", "a"),
    ]);
    let mut families = FontFamilies::new(&service, test_lower(), FontListPlatform::Linux);
    assert_eq!(families.fonts(), &["arial", "Comic", "Times"]);
    assert_eq!(service.listings.load(Ordering::Relaxed), 1);
    assert_eq!(families.fonts(), &["arial", "Comic", "Times"]);
    assert_eq!(service.listings.load(Ordering::Relaxed), 1);
    assert_eq!(families.filtered_fonts("a"), &["arial", "Times"]);
    assert_eq!(families.filtered_fonts("b"), &["arial", "Times"]);
    families.enumerate();
    assert_eq!(families.filtered_fonts("b"), &["arial", "Comic", "Times"]);
    assert_eq!(
        service.checked.lock().expect("lock").last().cloned(),
        Some(vec!['b'])
    );
    families.refilter("a");
    assert_eq!(families.filtered_fonts("a"), &["arial", "Times"]);
    assert_eq!(
        service.checked.lock().expect("lock").last().cloned(),
        Some(vec!['a'])
    );
}

// parity: FontPicker.FilterCharactersPerPlatform
#[test]
fn filter_characters_per_platform() {
    assert_eq!(
        filter_characters("ą\u{1F600}b", FontListPlatform::Windows),
        vec!['ą', 'b']
    );
    assert_eq!(
        filter_characters("ą\u{1F600}b", FontListPlatform::Linux),
        vec!['ą', '\u{1F600}', 'b']
    );
}

// parity: ExternalFonts.TheFolderIsReadAsLegacyLoadedIt
#[test]
fn external_fonts_folder_is_read_as_legacy_loaded_it() {
    let dir = TempDir::new("external");
    let write = |name: &str, bytes: &[u8]| fs::write(dir.path().join(name), bytes).expect("write");
    write("a.TTF", b"font-a");
    write("b.otf", b"font-b");
    write("c.txt", b"text");
    write("d.ttc", b"");
    write("ttf", b"bare");
    write(".hidden.pfb", b"hidden");
    fs::create_dir_all(dir.path().join("sub.ttf")).expect("mkdir");

    let path = format!("{}/", dir.path().to_string_lossy());
    let lower = test_lower();
    let loaded = load_external_fonts(&path, lower.as_ref(), FontListPlatform::Linux);
    assert!(loaded.opened);
    let mut names: Vec<String> = loaded
        .fonts
        .iter()
        .map(|f| {
            Path::new(&f.name)
                .file_name()
                .expect("file name")
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    names.sort();
    assert_eq!(names, vec![".hidden.pfb", "a.TTF", "b.otf", "ttf"]);
    for f in &loaded.fonts {
        if f.name.ends_with("a.TTF") {
            assert_eq!(f.name, format!("{path}a.TTF"));
            assert_eq!(f.bytes.len(), 6);
        }
    }
    assert!(
        !load_external_fonts(
            &format!("{path}missing/"),
            lower.as_ref(),
            FontListPlatform::Linux
        )
        .opened
    );
    let empty = TempDir::new("external-empty");
    let empty_prefix = format!("{}/", empty.path().to_string_lossy());
    assert!(!load_external_fonts(&empty_prefix, lower.as_ref(), FontListPlatform::Linux).opened);
    assert!(load_external_fonts(&empty_prefix, lower.as_ref(), FontListPlatform::Windows).opened);
}

// parity: ExternalFonts.ExternalFacesAreListedAndUnreadableFilesNamed
#[test]
fn external_faces_are_listed_and_unreadable_files_named() {
    let service = ListingFonts::new(vec![("Arial", "")]);
    let mut families = FontFamilies::new(&service, test_lower(), FontListPlatform::Linux);
    let env = FontServiceEnvironment {
        external_fonts: vec![FontAttachment {
            name: "/x/font.ttf".to_owned(),
            bytes: Arc::from([]),
        }],
        ..FontServiceEnvironment::default()
    };
    families.set_environment(env);
    assert_eq!(families.fonts(), &["Arial", "External font.ttf"]);
    assert!(families.unreadable_external_fonts().is_empty());
}

// parity: FontPicker.TheRendererSelectionIsDescribed
#[test]
fn the_renderer_selection_is_described() {
    let mut report = FontReport::default();
    assert_eq!(
        picker_resolution(&report, 0).kind,
        PickerResolutionKind::Missing
    );
    report.faces.push(ResolvedFace {
        stage: SelectionStage::Requested,
        family_names: vec!["DejaVu Sans".to_owned()],
        path: "/usr/share/fonts/DejaVuSans.ttf".to_owned(),
        emboldened: true,
        ..ResolvedFace::default()
    });
    report.requests.push(RequestReport {
        faces: vec![0],
        substituted: true,
        ..RequestReport::default()
    });
    let r = picker_resolution(&report, 0);
    assert_eq!(r.kind, PickerResolutionKind::Substituted);
    assert_eq!(r.family, "DejaVu Sans");
    assert_eq!(r.file, "DejaVuSans.ttf");
    assert!(r.emboldened);

    report.requests[0].substituted = false;
    report.requests[0].requested_family_found = true;
    assert_eq!(
        picker_resolution(&report, 0).kind,
        PickerResolutionKind::Requested
    );

    report.requests[0].requested_family_found = false;
    report.faces[0].stage = SelectionStage::DefaultFamily;
    assert_eq!(
        picker_resolution(&report, 0).kind,
        PickerResolutionKind::Fallback
    );
}

// parity: FontPicker.ScannedFacesListWithoutTheServiceListingThemAgain
#[test]
fn scanned_faces_list_without_the_service_listing_them_again() {
    let service = ListingFonts::new(vec![("ShouldNotBeListed", "")]);
    let scanned = vec![
        SystemFace {
            families: vec!["Times".to_owned()],
            ..SystemFace::default()
        },
        SystemFace {
            families: vec!["arial".to_owned()],
            ..SystemFace::default()
        },
    ];
    let mut families = FontFamilies::new(&service, test_lower(), FontListPlatform::Linux);
    families.set_system_faces(scanned);
    let env = FontServiceEnvironment {
        external_fonts: vec![FontAttachment {
            name: "/x/font.ttf".to_owned(),
            bytes: Arc::from([]),
        }],
        ..FontServiceEnvironment::default()
    };
    families.set_environment(env);
    assert_eq!(families.fonts(), &["arial", "External font.ttf", "Times"]);
}

// parity: FontPicker.EachRequestOfAReportIsDescribedOnItsOwn
#[test]
fn each_request_of_a_report_is_described_on_its_own() {
    let report = FontReport {
        faces: vec![
            ResolvedFace {
                stage: SelectionStage::Requested,
                family_names: vec!["Arial".to_owned()],
                ..ResolvedFace::default()
            },
            ResolvedFace {
                stage: SelectionStage::Requested,
                family_names: vec!["Liberation Sans".to_owned()],
                ..ResolvedFace::default()
            },
            ResolvedFace {
                stage: SelectionStage::DefaultFamily,
                family_names: vec!["DejaVu Sans".to_owned()],
                ..ResolvedFace::default()
            },
        ],
        requests: vec![
            RequestReport {
                faces: vec![0],
                requested_family_found: true,
                ..RequestReport::default()
            },
            RequestReport {
                faces: vec![1],
                substituted: true,
                ..RequestReport::default()
            },
            RequestReport {
                faces: vec![2],
                ..RequestReport::default()
            },
            RequestReport::default(),
        ],
        ..FontReport::default()
    };

    let check = |i| family_check(&picker_resolution(&report, i));
    assert!(check(0).installed);
    assert_eq!(check(0).shown_in, "Arial");
    assert!(!check(1).installed);
    assert_eq!(check(1).shown_in, "Liberation Sans");
    assert!(!check(2).installed);
    assert_eq!(check(2).shown_in, "DejaVu Sans");
    assert!(!check(3).installed);
    assert_eq!(check(3).shown_in, "");
    assert_eq!(
        picker_resolution(&report, 4).kind,
        PickerResolutionKind::Missing
    );
}

// parity: FontFamilyFilterTest::anEmptyTermShowsEveryFamily
#[test]
fn an_empty_term_shows_every_family() {
    let mut filter = FontFamilyFilter::new();
    let all = vec!["Impact".to_owned(), "Arial".to_owned(), "Tahoma".to_owned()];
    filter.set_families(all.clone());
    assert_eq!(filter.matches(), all.as_slice());
    filter.set_text("   ");
    assert_eq!(filter.matches(), all.as_slice());
    assert_eq!(filter.len(), 3);
}

// parity: FontFamilyFilterTest::exactThenPrefixThenSubstring
#[test]
fn exact_then_prefix_then_substring() {
    let mut filter = FontFamilyFilter::new();
    filter.set_families(
        [
            "Impact",
            "Comic Sans MS",
            "Tahoma",
            "Times",
            "Ta",
            "Verdana",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect(),
    );
    filter.set_text("ta");
    assert_eq!(filter.matches(), &["Ta", "Tahoma"]);
    filter.set_text("a");
    assert_eq!(
        filter.matches(),
        &["Impact", "Comic Sans MS", "Tahoma", "Ta", "Verdana"]
    );
    filter.set_text("act");
    assert_eq!(filter.matches(), &["Impact"]);
    filter.set_text("T");
    assert_eq!(filter.matches(), &["Tahoma", "Times", "Ta", "Impact"]);
    filter.set_text(" sans ");
    assert_eq!(filter.matches(), &["Comic Sans MS"]);
    filter.set_text("zz");
    assert!(filter.matches().is_empty());
    assert!(filter.is_empty());
}

// parity: FontFamilyFilterTest::matchingIgnoresCase
#[test]
fn matching_ignores_case() {
    let mut filter = FontFamilyFilter::new();
    filter.set_families(vec!["STRASSE Sans".to_owned(), "ΟΔΟΣ".to_owned()]);
    filter.set_text("strasse");
    assert_eq!(filter.matches(), &["STRASSE Sans"]);
    filter.set_text("οδος");
    assert_eq!(filter.matches(), &["ΟΔΟΣ"]);
}

// parity: FontFamilyFilterTest::rowFindsAShownFamilyByName
#[test]
fn row_finds_a_shown_family_by_name() {
    let mut filter = FontFamilyFilter::new();
    filter.set_families(
        ["Arial", "Tahoma", "Verdana"]
            .into_iter()
            .map(str::to_owned)
            .collect(),
    );
    assert_eq!(filter.row(" tahoma"), Some(1));
    assert_eq!(filter.row("Futura"), None);
    filter.set_text("a");
    assert_eq!(filter.row("Arial"), Some(0));
    assert_eq!(filter.get(0), Some("Arial"));
    assert_eq!(filter.get(2), Some("Verdana"));
}

// parity: FontFamilyFilterTest::anUnchangedResultResetsNothing
#[test]
fn an_unchanged_result_resets_nothing() {
    let mut filter = FontFamilyFilter::new();
    filter.set_families(vec!["Arial".to_owned(), "Tahoma".to_owned()]);
    let initial = filter.reset_count();
    assert!(filter.set_text("ta"));
    assert_eq!(filter.reset_count(), initial + 1);
    assert!(!filter.set_text("tah"));
    assert_eq!(filter.reset_count(), initial + 1);
}
