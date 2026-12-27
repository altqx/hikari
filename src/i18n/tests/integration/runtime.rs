#![forbid(unsafe_code)]

use std::borrow::Cow;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use hikari_i18n::{
    FluentArgs, I18n, LAYOUT_DIRECTION_ID, LoadError, Pseudo, first_start_language, ids_by_english,
    native_name, resolve,
};

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "hikari-i18n-runtime-{}-{}-{n}",
            std::process::id(),
            tag
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        Self(dir)
    }

    fn write(&self, rel: &str, content: &str) {
        let path = self.0.join(rel);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("create parent");
        }
        fs::write(path, content).expect("write fixture");
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn bundled_catalogs_and_lazy_caching() {
    let mut i18n = I18n::bundled();
    assert_eq!(
        i18n.available_languages(),
        &[
            "id", "ja", "ko-KR", "pl", "pt", "ru", "ta", "th-TH", "vi", "zh-Hans", "zh-Hant",
        ]
    );
    assert_eq!(i18n.language(), "");
    assert_eq!(i18n.locale(), "en");
    assert!(!i18n.right_to_left());
    assert_eq!(i18n.cached_locale_count(), 0);

    assert!(i18n.set_language("pl"));
    assert_eq!(i18n.language(), "pl");
    assert_eq!(i18n.locale(), "pl");
    assert_eq!(i18n.cached_locale_count(), 1);

    assert!(i18n.set_language("en"));
    assert_eq!(i18n.language(), "");
    assert_eq!(i18n.cached_locale_count(), 1);

    assert!(i18n.set_language("pl_PL"));
    assert_eq!(i18n.language(), "pl");
    assert_eq!(i18n.cached_locale_count(), 1);

    assert!(i18n.set_language("ko_KR"));
    assert_eq!(i18n.language(), "ko-KR");
    assert_eq!(i18n.cached_locale_count(), 2);

    let other = I18n::bundled();
    assert_eq!(other.language(), "");
    assert_eq!(other.cached_locale_count(), 2, "parsed again");
    assert_ne!(other.get("grid-cut"), i18n.get("grid-cut"));

    let en_file = other.get("main-window-file");
    let en_increase = other.get("hotkeys-increase-text-size");
    for (idx, locale) in ["id", "ja", "pt", "ru", "vi", "zh-Hans", "zh-Hant"]
        .into_iter()
        .enumerate()
    {
        assert!(i18n.set_language(locale), "set_language({locale})");
        assert_eq!(i18n.language(), locale);
        assert_eq!(i18n.locale(), locale);
        assert!(!i18n.right_to_left());
        assert_eq!(i18n.cached_locale_count(), 3 + idx);
        let file = i18n.get("main-window-file");
        assert!(!file.is_empty() && file != en_file, "{locale}: {file}");
        let increase = i18n.get("hotkeys-increase-text-size");
        assert!(
            !increase.is_empty() && increase != en_increase,
            "{locale}: {increase}"
        );
    }

    assert!(i18n.set_language("ja"));
    assert_eq!(i18n.language(), "ja");
    assert_eq!(i18n.locale(), "ja");
    assert_eq!(i18n.get("main-window-file"), "ファイル(&F)");
    assert_eq!(i18n.get("grid-cut"), "切り取り");
    assert_eq!(i18n.cached_locale_count(), 9);

    assert!(i18n.set_language("ja_JP"));
    assert_eq!(i18n.language(), "ja");
    assert_eq!(i18n.locale(), "ja");
    assert_eq!(i18n.get("main-window-file"), "ファイル(&F)");
    assert_eq!(i18n.cached_locale_count(), 9);
}

#[test]
fn language_resolution_matches_qt_final() {
    let shipped = ["ko-KR", "pl", "ta", "th-TH"];
    assert_eq!(resolve("", &shipped), ("", true));
    assert_eq!(resolve("en", &shipped), ("", true));
    assert_eq!(resolve("0", &shipped), ("", true));
    assert_eq!(resolve("1", &shipped), ("", true));
    assert_eq!(resolve("en_GB", &shipped), ("", true));
    assert_eq!(resolve("en-US", &shipped), ("", true));
    assert_eq!(resolve("pl", &shipped), ("pl", true));
    assert_eq!(resolve("ko_KR", &shipped), ("ko-KR", true));
    assert_eq!(resolve("ko-KR", &shipped), ("ko-KR", true));
    assert_eq!(resolve("ko", &shipped), ("ko-KR", true));
    assert_eq!(resolve("pl_PL", &shipped), ("pl", true));
    assert_eq!(resolve("pl-PL", &shipped), ("pl", true));
    assert_eq!(resolve("th", &shipped), ("th-TH", true));
    assert_eq!(resolve("th_TH", &shipped), ("th-TH", true));
    assert_eq!(resolve("ta_IN", &shipped), ("ta", true));
    assert_eq!(resolve("de", &shipped), ("", false));
    assert_eq!(resolve("zz_ZZ", &shipped), ("", false));

    assert_eq!(first_start_language(&["pl-PL", "en-US"]), "pl");
    assert_eq!(first_start_language(&["pl_PL"]), "pl");
    assert_eq!(first_start_language(&["en-US", "pl-PL"]), "");
    assert_eq!(first_start_language::<&str>(&[]), "");

    assert_eq!(native_name(""), Some("English"));
    assert_eq!(native_name("en"), Some("English"));
    assert_eq!(native_name("en_GB"), Some("English"));
    assert_eq!(native_name("ko-KR"), Some("한국어"));
    assert_eq!(native_name("ko_KR"), Some("한국어"));
    assert_eq!(native_name("ko"), Some("한국어"));
    assert_eq!(native_name("pl"), Some("Polski"));
    assert_eq!(native_name("pl_PL"), Some("Polski"));
    assert_eq!(native_name("ta"), Some("தமிழ்"));
    assert_eq!(native_name("th-TH"), Some("ไทย"));
    assert_eq!(native_name("th_TH"), Some("ไทย"));
    assert_eq!(native_name("de"), None);

    let extended = [
        "id", "ja", "ko-KR", "pl", "pt", "ru", "ta", "th-TH", "vi", "zh-Hans", "zh-Hant",
    ];
    for (tag, expected) in [
        ("zh-Hant", "zh-Hant"),
        ("zh_Hant", "zh-Hant"),
        ("zh-Hant-TW", "zh-Hant"),
        ("zh-TW", "zh-Hant"),
        ("zh_TW", "zh-Hant"),
        ("zh-HK", "zh-Hant"),
        ("zh_HK", "zh-Hant"),
        ("zh-MO", "zh-Hant"),
        ("zh_MO", "zh-Hant"),
        ("zh-Hans", "zh-Hans"),
        ("zh_Hans", "zh-Hans"),
        ("zh-Hans-CN", "zh-Hans"),
        ("zh-CN", "zh-Hans"),
        ("zh_CN", "zh-Hans"),
        ("zh-SG", "zh-Hans"),
        ("zh_SG", "zh-Hans"),
        ("zh-MY", "zh-Hans"),
        ("zh", "zh-Hans"),
        ("ru", "ru"),
        ("ru_RU", "ru"),
        ("ru-RU", "ru"),
        ("id", "id"),
        ("id_ID", "id"),
        ("ja", "ja"),
        ("ja-JP", "ja"),
        ("ja_JP", "ja"),
        ("vi", "vi"),
        ("vi_VN", "vi"),
        ("pt", "pt"),
        ("pt_BR", "pt"),
        ("pt_PT", "pt"),
    ] {
        assert_eq!(resolve(tag, &extended), (expected, true), "{tag}");
    }
    assert_eq!(resolve("zh-TW", &["zh-Hans"]), ("zh-Hans", true));
    assert_eq!(resolve("zh-CN", &["zh-Hant"]), ("zh-Hant", true));
    assert_eq!(resolve("zh-TW", &shipped), ("", false));
    assert_eq!(resolve("ja", &shipped), ("", false));

    for tag in [
        "zh-Hant",
        "zh_Hant",
        "zh-Hant-TW",
        "zh-TW",
        "zh_TW",
        "zh-HK",
        "zh_HK",
        "zh-MO",
        "zh_MO",
    ] {
        assert_eq!(native_name(tag), Some("繁體中文"), "{tag}");
    }
    for tag in [
        "zh-Hans",
        "zh_Hans",
        "zh-Hans-CN",
        "zh-CN",
        "zh_CN",
        "zh-SG",
        "zh_SG",
        "zh",
    ] {
        assert_eq!(native_name(tag), Some("简体中文"), "{tag}");
    }
    for (tag, expected) in [
        ("ru", "Русский"),
        ("ru_RU", "Русский"),
        ("ru-RU", "Русский"),
        ("id", "Bahasa Indonesia"),
        ("id_ID", "Bahasa Indonesia"),
        ("id-ID", "Bahasa Indonesia"),
        ("ja", "日本語"),
        ("ja-JP", "日本語"),
        ("ja_JP", "日本語"),
        ("vi", "Tiếng Việt"),
        ("vi_VN", "Tiếng Việt"),
        ("vi-VN", "Tiếng Việt"),
        ("pt", "Português"),
        ("pt_BR", "Português"),
        ("pt_PT", "Português"),
    ] {
        assert_eq!(native_name(tag), Some(expected), "{tag}");
    }
}

#[test]
fn simple_lookups_borrow_without_allocating_and_fall_back_to_english() {
    let mut i18n = I18n::bundled();

    let file_en = i18n.get("main-window-file");
    assert!(matches!(file_en, Cow::Borrowed("&File")));

    let missing = i18n.get("no-such-message-id");
    assert!(matches!(missing, Cow::Borrowed("no-such-message-id")));
    assert!(i18n.try_get("no-such-message-id").is_none());

    assert!(i18n.set_language("pl"));
    let file_pl = i18n.get("main-window-file");
    assert!(matches!(file_pl, Cow::Borrowed("&Plik")));

    let horiz_pl = i18n.get("audio-horizontal-stretching");
    assert!(matches!(
        horiz_pl,
        Cow::Borrowed("Rozciągnięcie w poziomie")
    ));

    assert!(i18n.set_language("ko"));
    let file_ko = i18n.get("main-window-file");
    assert!(matches!(file_ko, Cow::Borrowed("파일[&F]")));

    let dir = TempDir::new("fallback");
    dir.write(
        "en/main.ftl",
        "translated = Hello\nen-only = Only in English\n",
    );
    dir.write("pl/main.ftl", "translated = Cześć\n");
    dir.write("ko-KR/main.ftl", "translated = 안녕하세요\n");

    let mut fallback_i18n = I18n::from_dir(&dir.0).expect("load fallback fixture");
    assert!(fallback_i18n.set_language("pl"));
    assert!(matches!(
        fallback_i18n.get("translated"),
        Cow::Borrowed("Cześć")
    ));
    assert!(matches!(
        fallback_i18n.get("en-only"),
        Cow::Borrowed("Only in English")
    ));

    assert!(fallback_i18n.set_language("ko"));
    assert!(matches!(
        fallback_i18n.get("translated"),
        Cow::Borrowed("안녕하세요")
    ));
    assert!(matches!(
        fallback_i18n.get("en-only"),
        Cow::Borrowed("Only in English")
    ));
}

#[test]
fn format_into_reuses_scratch_and_evaluates_args_and_plurals() {
    let mut i18n = I18n::bundled();
    let mut out = String::with_capacity(128);
    let initial_ptr = out.as_ptr();
    let initial_cap = out.capacity();

    let mut args = FluentArgs::with_capacity(2);
    args.set("arg1", "Default");
    assert!(i18n.format_into("styles-copy-of", &args, &mut out));
    assert_eq!(out, "Copy of Default");

    args.set("count", 1);
    assert!(i18n.format_into("spelling-remove-word-s", &args, &mut out));
    assert_eq!(out, "Remove 1 word");

    args.set("count", 3);
    assert!(i18n.format_into("spelling-remove-word-s", &args, &mut out));
    assert_eq!(out, "Remove 3 words");

    assert!(i18n.set_language("pl"));
    args.set("arg1", "Default");
    assert!(i18n.format_into("styles-copy-of", &args, &mut out));
    assert_eq!(out, "Kopia Default");

    for (count, expected) in [
        (1, "Usuń 1 słowo"),
        (2, "Usuń 2 słowa"),
        (5, "Usuń 5 słów"),
        (22, "Usuń 22 słowa"),
    ] {
        args.set("count", count);
        assert!(i18n.format_into("spelling-remove-word-s", &args, &mut out));
        assert_eq!(out, expected);
    }

    for i in 0..1_000 {
        args.set("arg1", if i % 2 == 0 { "Default" } else { "Signs" });
        assert!(i18n.format_into("styles-copy-of", &args, &mut out));
    }
    assert_eq!(out.as_ptr(), initial_ptr);
    assert_eq!(out.capacity(), initial_cap);

    assert!(!i18n.format_into("missing-key", &args, &mut out));
    assert_eq!(out, "missing-key");
}

#[test]
fn a_tool_text_is_found_by_its_english_source() {
    let ids = ids_by_english("visual-tools.ftl");
    let mut i18n = I18n::bundled();
    assert!(i18n.set_language("pl"));
    for english in [
        "Clip rectangle with \\t animation",
        "Visual editing tools\ndo not work on comments",
    ] {
        let translated = i18n.get(&ids[english]);
        assert!(!translated.is_empty() && translated != english, "{english}");
    }
}

#[test]
fn gettext_matches_qt_final_semantics() {
    let mut i18n = I18n::bundled();
    assert!(matches!(
        i18n.gettext("Search bar"),
        Cow::Borrowed("Search bar")
    ));

    assert!(i18n.set_language("pl"));
    assert!(matches!(
        i18n.gettext("Search bar"),
        Cow::Borrowed("Pasek szukania")
    ));
    assert!(matches!(
        i18n.gettext("no such key"),
        Cow::Borrowed("no such key")
    ));
    assert!(matches!(
        i18n.gettext("%d element"),
        Cow::Borrowed("%d element")
    ));
    assert!(matches!(i18n.gettext(""), Cow::Borrowed("")));
    assert_eq!(i18n.gettext_bytes(b"\xffbad"), "");
    assert_eq!(i18n.gettext_bytes(b"\xed\xa0\x80"), "");
    assert_eq!(i18n.gettext("Search bar\0x"), "Search bar\0x");
    assert!(matches!(i18n.gettext("&File"), Cow::Borrowed("&Plik")));
    assert!(matches!(
        i18n.gettext("Language (program restart required)"),
        Cow::Borrowed("Język (wymaga restartu programu)")
    ));

    assert!(i18n.set_language("th"));
    assert_eq!(i18n.language(), "th-TH");
    let thai = i18n.gettext("Search bar");
    assert!(matches!(thai, Cow::Borrowed(_)));
    assert_ne!(thai, "Search bar");

    assert!(i18n.set_language("en"));
    assert!(matches!(
        i18n.gettext("Search bar"),
        Cow::Borrowed("Search bar")
    ));
}

#[test]
fn pseudo_accents_and_rtl_match_qt_final() {
    assert_eq!(Pseudo::from_name("accents"), Pseudo::Accents);
    assert_eq!(Pseudo::from_name("rtl"), Pseudo::RightToLeft);
    assert_eq!(Pseudo::from_name(""), Pseudo::None);
    assert_eq!(Pseudo::from_name("unknown"), Pseudo::None);

    let mut i18n = I18n::bundled();
    i18n.set_pseudo(Pseudo::Accents);
    assert_eq!(i18n.pseudo(), Pseudo::Accents);
    assert!(!i18n.right_to_left());
    assert_eq!(i18n.get(LAYOUT_DIRECTION_ID), "LTR");
    assert_eq!(i18n.get("grid-start"), "[Šţåŕţ~~]");
    assert_eq!(i18n.get("main-window-file"), "[&Fîļé~]");

    let mut args = FluentArgs::new();
    args.set("count", 1);
    let formatted = i18n.format("spelling-remove-word-s", &args);
    assert!(formatted.starts_with("[Ŕéɱöṽé 1 ŵöŕđ"), "{formatted}");

    i18n.set_pseudo(Pseudo::RightToLeft);
    assert!(i18n.right_to_left());
    assert_eq!(i18n.get(LAYOUT_DIRECTION_ID), "RTL");
    let rtl_start = i18n.get("grid-start");
    assert_eq!(rtl_start, "\u{200F}\u{202E}[Šţåŕţ~~]\u{202C}\u{200F}");

    i18n.set_pseudo(Pseudo::None);
    assert!(!i18n.right_to_left());
    assert_eq!(i18n.get("grid-start"), "Start");
}

#[test]
fn pseudo_preserves_placeholders_entities_tags_and_escapes() {
    let dir = TempDir::new("pseudo");
    dir.write(
        "en/main.ftl",
        "esc = %1 %L2 %n &amp; <b>ok</b> (*UTF8) \\N\ndigits = 12345\n",
    );
    let mut i18n = I18n::from_dir(&dir.0).expect("load fixture");
    i18n.set_pseudo(Pseudo::Accents);
    assert_eq!(i18n.get("esc"), "[%1 %L2 %n &amp; <b>öķ</b> (*UTF8) \\N~]");
    assert_eq!(i18n.get("digits"), "12345");
}

#[test]
fn directory_catalog_handles_rtl_fallback_and_errors() {
    let dir = TempDir::new("dir");
    dir.write(
        "en/main.ftl",
        "main-window-layout-direction = LTR\nhello = Hello\nitems =\n    { $count ->\n        [one] { $count } item\n       *[other] { $count } items\n    }\n",
    );
    dir.write(
        "ar/main.ftl",
        "main-window-layout-direction = RTL\nhello = مرحبا\n",
    );
    dir.write("broken/main.ftl", "bad = { $unterminated\n");

    let mut i18n = I18n::from_dir(&dir.0).expect("load dir");
    assert_eq!(i18n.available_languages(), &["ar", "broken"]);
    assert!(!i18n.right_to_left());

    assert!(i18n.set_language("ar"));
    assert!(i18n.right_to_left());
    assert_eq!(i18n.get("hello"), "مرحبا");

    let mut args = FluentArgs::new();
    args.set("count", 1);
    assert_eq!(i18n.format("items", &args), "1 item");
    args.set("count", 2);
    assert_eq!(i18n.format("items", &args), "2 items");

    let err = i18n
        .try_set_language("broken")
        .expect_err("broken catalog must fail");
    assert!(matches!(err, LoadError::Parse { .. }), "{err}");
    assert!(!i18n.set_language("broken"));
    assert_eq!(i18n.language(), "");
    assert!(!i18n.right_to_left());

    let missing_en = TempDir::new("no-en");
    assert!(matches!(
        I18n::from_dir(&missing_en.0),
        Err(LoadError::MissingEnglish(_))
    ));
}

#[test]
fn translations_of_collects_distinct_non_english_translations() {
    let i18n = I18n::bundled();
    let translations = i18n.translations_of(&["options-language"]);
    assert!(
        translations.contains(&"Język".to_string()),
        "{translations:?}"
    );
    assert!(!translations.contains(&"Language".to_string()));
    assert!(translations.len() >= 2, "{translations:?}");
}

#[test]
fn fast_path_matches_fluent_bundle_for_all_locales_and_counts() {
    use fluent_bundle::{FluentBundle, FluentResource};
    use unic_langid::LanguageIdentifier;

    let ftl = "\
plural =
    { $count ->
        [0] exact-zero
        [one] one { $count }
        [few] few { $count }
        [many] many { $count }
       *[other] other { $count }
    }
plural-no-zero =
    { $count ->
        [one] one { $count }
        [few] few { $count }
        [many] many { $count }
       *[other] other { $count }
    }
";
    let mut locales: Vec<&str> = hikari_i18n::LOCALES.to_vec();
    for extra in ["id", "ja", "pt", "pt-PT", "ru", "vi", "zh-Hans", "zh-Hant"] {
        if !locales.contains(&extra) {
            locales.push(extra);
        }
    }

    let dir = TempDir::new("fast-path-parity");
    for &locale in &locales {
        dir.write(&format!("{locale}/main.ftl"), ftl);
    }

    let mut i18n = I18n::from_dir(&dir.0).expect("load fixture");
    let mut args = FluentArgs::with_capacity(1);
    let mut actual = String::with_capacity(64);

    for &locale in &locales {
        assert!(i18n.set_language(locale));
        let lang: LanguageIdentifier = locale.parse().expect("valid locale");
        let mut reference = FluentBundle::new(vec![lang]);
        reference.set_use_isolating(false);
        reference
            .add_resource(FluentResource::try_new(ftl.to_string()).expect("parse ftl"))
            .expect("add ftl");

        for msg_id in ["plural", "plural-no-zero"] {
            let pat = reference
                .get_message(msg_id)
                .and_then(|m| m.value())
                .expect("plural pattern");

            for count in -5_i64..=250 {
                args.set("count", count);
                assert!(i18n.format_into(msg_id, &args, &mut actual));
                let mut errs = Vec::new();
                let expected = reference.format_pattern(pat, Some(&args), &mut errs);
                assert!(errs.is_empty(), "{locale} {msg_id} {count}: {errs:?}");
                assert_eq!(
                    actual,
                    expected.as_ref(),
                    "locale={locale} msg={msg_id} count={count}"
                );
            }

            for frac in [0.5_f64, 1.5, -2.25] {
                args.set("count", frac);
                assert!(i18n.format_into(msg_id, &args, &mut actual));
                let mut errs = Vec::new();
                let expected = reference.format_pattern(pat, Some(&args), &mut errs);
                assert!(errs.is_empty(), "{locale} {msg_id} {frac}: {errs:?}");
                assert_eq!(
                    actual,
                    expected.as_ref(),
                    "locale={locale} msg={msg_id} count={frac}"
                );
            }
        }
    }
}

#[test]
#[ignore]
fn bench_wall_time() {
    use std::hint::black_box;
    use std::time::Instant;

    let t0 = Instant::now();
    let mut i18n = I18n::bundled();
    let cold_en = t0.elapsed();

    let t1 = Instant::now();
    assert!(i18n.set_language("pl"));
    let cold_pl = t1.elapsed();

    let t_gt = Instant::now();
    let _ = black_box(i18n.gettext("Search bar"));
    let cold_gettext_pl = t_gt.elapsed();

    let switch_iters = 100_000u32;
    let t_sw = Instant::now();
    for i in 0..switch_iters {
        black_box(i18n.set_language(if i & 1 == 0 { "en" } else { "pl" }));
    }
    let cached_switch_ns = t_sw.elapsed().as_nanos() as f64 / switch_iters as f64;
    assert!(i18n.set_language("pl"));

    let iters = 1_000_000usize;

    let t_hit = Instant::now();
    let mut acc = 0usize;
    for _ in 0..iters {
        acc += i18n.get(black_box("audio-horizontal-stretching")).len();
    }
    black_box(acc);
    let hit_ns = t_hit.elapsed().as_nanos() as f64 / iters as f64;

    let t_fb = Instant::now();
    acc = 0;
    for _ in 0..iters {
        acc += i18n.get(black_box("styles-copy")).len();
    }
    black_box(acc);
    let fb_ns = t_fb.elapsed().as_nanos() as f64 / iters as f64;

    let mut args = FluentArgs::with_capacity(2);
    let mut scratch = String::with_capacity(64);
    let t_arg = Instant::now();
    acc = 0;
    for i in 0..iters {
        args.set("arg1", if i & 1 == 0 { "Default" } else { "Signs" });
        i18n.format_into(black_box("styles-copy-of"), &args, &mut scratch);
        acc += scratch.len();
    }
    black_box(acc);
    let arg_ns = t_arg.elapsed().as_nanos() as f64 / iters as f64;

    const COUNTS: [i64; 6] = [0, 1, 2, 5, 12, 22];
    let t_pl = Instant::now();
    acc = 0;
    for i in 0..iters {
        args.set("count", COUNTS[i % COUNTS.len()]);
        i18n.format_into(black_box("spelling-remove-word-s"), &args, &mut scratch);
        acc += scratch.len();
    }
    black_box(acc);
    let plural_ns = t_pl.elapsed().as_nanos() as f64 / iters as f64;

    let t_g = Instant::now();
    acc = 0;
    for _ in 0..iters {
        acc += i18n.gettext(black_box("Search bar")).len();
    }
    black_box(acc);
    let gettext_ns = t_g.elapsed().as_nanos() as f64 / iters as f64;

    eprintln!(
        "hikari-i18n release bench:\n\
         - cold bundled() (en):       {:.3} ms\n\
         - cold set_language(pl):     {:.3} ms\n\
         - cold gettext(pl) index:    {:.3} ms\n\
         - cached switch en<->pl:     {:.1} ns/op\n\
         - get() pl hit (Cow::Borrowed):     {:.1} ns/op\n\
         - get() pl->en fallback (Borrowed): {:.1} ns/op\n\
         - format_into() string arg scratch: {:.1} ns/op\n\
         - format_into() pl plural scratch:  {:.1} ns/op\n\
         - gettext() pl hit (Cow::Borrowed): {:.1} ns/op",
        cold_en.as_secs_f64() * 1e3,
        cold_pl.as_secs_f64() * 1e3,
        cold_gettext_pl.as_secs_f64() * 1e3,
        cached_switch_ns,
        hit_ns,
        fb_ns,
        arg_ns,
        plural_ns,
        gettext_ns,
    );
}
