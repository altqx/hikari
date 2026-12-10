#![forbid(unsafe_code)]

mod ts_support;

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use fluent_bundle::{FluentArgs, FluentBundle, FluentResource};
use hikari_i18n::ftl::PluralRule;
use hikari_i18n::verify::{ParsedFile, list_ftl_files, load_bundle, parse_ftl_file};
use ts_support::{
    TsCorpus, TsMessage, TsStatus, load_corpus, repo_root, substitute_qt_placeholders,
};

fn load_locale_state(locales_dir: &Path, locale: &str) -> Result<LocaleState, Vec<String>> {
    let locale_dir = locales_dir.join(locale);
    let active_paths = list_ftl_files(&locale_dir)?;
    let mut active_files = Vec::new();
    let mut active_ids = BTreeSet::new();
    let mut active_comments: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for p in active_paths {
        let parsed = parse_ftl_file(&p)?;
        for id in &parsed.message_ids {
            active_ids.insert(id.clone());
        }
        active_comments.extend(parsed.comments.clone());
        active_files.push(parsed);
    }
    let active_bundle = load_bundle(locale, &active_files)?;

    let pending_dir = locale_dir.join("pending");
    let unfinished = load_optional_pending(locale, &pending_dir.join("unfinished.ftl"))?;
    let vanished = load_optional_pending(locale, &pending_dir.join("vanished.ftl"))?;
    let obsolete = load_optional_pending(locale, &pending_dir.join("obsolete.ftl"))?;

    Ok(LocaleState {
        active_ids,
        active_comments,
        active_bundle,
        unfinished,
        vanished,
        obsolete,
    })
}

struct PendingState {
    ids: BTreeSet<String>,
    comments: BTreeMap<String, Vec<String>>,
    untranslated: BTreeSet<String>,
    bundle: Option<FluentBundle<FluentResource>>,
}

struct LocaleState {
    active_ids: BTreeSet<String>,
    active_comments: BTreeMap<String, Vec<String>>,
    active_bundle: FluentBundle<FluentResource>,
    unfinished: PendingState,
    vanished: PendingState,
    obsolete: PendingState,
}

fn load_optional_pending(locale: &str, path: &Path) -> Result<PendingState, Vec<String>> {
    if !path.exists() {
        return Ok(PendingState {
            ids: BTreeSet::new(),
            comments: BTreeMap::new(),
            untranslated: BTreeSet::new(),
            bundle: None,
        });
    }
    let parsed: ParsedFile = parse_ftl_file(path)?;
    let ids = parsed.message_ids.iter().cloned().collect();
    let comments = parsed.comments.clone();
    let untranslated = parsed.untranslated_markers.clone();
    let bundle = load_bundle(locale, &[parsed])?;
    Ok(PendingState {
        ids,
        comments,
        untranslated,
        bundle: Some(bundle),
    })
}

fn format_with_qt_args(
    bundle: &FluentBundle<FluentResource>,
    id: &str,
    count: i64,
) -> Result<String, String> {
    let msg = bundle
        .get_message(id)
        .ok_or_else(|| format!("missing message `{id}`"))?;
    let pat = msg
        .value()
        .ok_or_else(|| format!("message `{id}` has no value"))?;
    let mut args = FluentArgs::new();
    for n in 1..=6 {
        args.set(format!("arg{n}"), format!("«arg{n}»"));
    }
    args.set("count", count);
    let mut errs = Vec::new();
    let rendered = bundle
        .format_pattern(pat, Some(&args), &mut errs)
        .into_owned();
    if !errs.is_empty() {
        return Err(format!("format errors on `{id}` (count={count}): {errs:?}"));
    }
    Ok(rendered)
}

fn check_comments(
    locale: &str,
    id: &str,
    expected: &[String],
    actual: Option<&Vec<String>>,
    errors: &mut Vec<String>,
) {
    let flat_expected: Vec<String> = expected
        .iter()
        .flat_map(|s| s.split('\n').map(ToString::to_string))
        .collect();
    let empty = Vec::new();
    let actual = actual.unwrap_or(&empty);
    if &flat_expected != actual {
        errors.push(format!(
            "{locale}: comment mismatch on `{id}`: expected {flat_expected:?}, got {actual:?}"
        ));
    }
}

fn verify_bijection(corpus: &TsCorpus, locales_dir: &Path) -> Result<(), Vec<String>> {
    let mut errors = Vec::new();

    let en = load_locale_state(locales_dir, "en")?;
    let mut en_expected_active = BTreeSet::new();
    let mut en_expected_vanished = BTreeSet::new();
    let mut en_expected_obsolete = BTreeSet::new();

    for msg in &corpus.ui["pl"] {
        let key = msg.key();
        let id = &corpus.ids[&key];
        let expected_comments = corpus
            .en_plurals
            .get(&key)
            .map(TsMessage::fluent_comments)
            .filter(|c| !c.is_empty())
            .unwrap_or_else(|| msg.fluent_comments());

        match msg.status {
            TsStatus::Finished | TsStatus::Unfinished => {
                en_expected_active.insert(id.clone());
                check_comments(
                    "en",
                    id,
                    &expected_comments,
                    en.active_comments.get(id),
                    &mut errors,
                );
                if let Some(en_plural) = corpus.en_plurals.get(&key) {
                    let rule = PluralRule::OneOther;
                    for &count in rule.sample_counts() {
                        let expected = substitute_qt_placeholders(
                            &en_plural.forms[rule.qt_form_index(count)],
                            count,
                        );
                        match format_with_qt_args(&en.active_bundle, id, count) {
                            Ok(actual) if actual == expected => {}
                            Ok(actual) => errors.push(format!(
                                "en: plural mismatch on `{id}` (count={count}): expected {expected:?}, got {actual:?}"
                            )),
                            Err(e) => errors.push(format!("en: {e}")),
                        }
                    }
                } else {
                    let expected = substitute_qt_placeholders(&msg.source, 1);
                    match format_with_qt_args(&en.active_bundle, id, 1) {
                        Ok(actual) if actual == expected => {}
                        Ok(actual) => errors.push(format!(
                            "en: active mismatch on `{id}`: expected {expected:?}, got {actual:?}"
                        )),
                        Err(e) => errors.push(format!("en: {e}")),
                    }
                }
            }
            TsStatus::Vanished => {
                en_expected_vanished.insert(id.clone());
                let expected = substitute_qt_placeholders(&msg.source, 2);
                if let Some(bundle) = &en.vanished.bundle {
                    match format_with_qt_args(bundle, id, 2) {
                        Ok(actual) if actual == expected => {}
                        Ok(actual) => errors.push(format!(
                            "en: vanished mismatch on `{id}`: expected {expected:?}, got {actual:?}"
                        )),
                        Err(e) => errors.push(format!("en: vanished {e}")),
                    }
                } else {
                    errors.push(format!("en: missing vanished.ftl for `{id}`"));
                }
            }
            TsStatus::Obsolete => {
                en_expected_obsolete.insert(id.clone());
                let expected = substitute_qt_placeholders(&msg.source, 1);
                if let Some(bundle) = &en.obsolete.bundle {
                    match format_with_qt_args(bundle, id, 1) {
                        Ok(actual) if actual == expected => {}
                        Ok(actual) => errors.push(format!(
                            "en: obsolete mismatch on `{id}`: expected {expected:?}, got {actual:?}"
                        )),
                        Err(e) => errors.push(format!("en: obsolete {e}")),
                    }
                } else {
                    errors.push(format!("en: missing obsolete.ftl for `{id}`"));
                }
            }
        }
    }

    for msg in &corpus.gettext["pl"] {
        let id = &corpus.ids[&msg.key()];
        en_expected_active.insert(id.clone());
        match format_with_qt_args(&en.active_bundle, id, 1) {
            Ok(actual) if actual == msg.source => {}
            Ok(actual) => errors.push(format!(
                "en: gettext mismatch on `{id}`: expected {:?}, got {actual:?}",
                msg.source
            )),
            Err(e) => errors.push(format!("en: gettext {e}")),
        }
    }

    if en.active_ids != en_expected_active {
        errors.push(format!(
            "en: active id set differs (expected {}, got {})",
            en_expected_active.len(),
            en.active_ids.len()
        ));
    }
    if en.vanished.ids != en_expected_vanished {
        errors.push(format!(
            "en: vanished id set differs (expected {}, got {})",
            en_expected_vanished.len(),
            en.vanished.ids.len()
        ));
    }
    if en.obsolete.ids != en_expected_obsolete {
        errors.push(format!(
            "en: obsolete id set differs (expected {}, got {})",
            en_expected_obsolete.len(),
            en.obsolete.ids.len()
        ));
    }

    for &locale in &["pl", "ko-KR", "ta", "th-TH"] {
        let state = load_locale_state(locales_dir, locale)?;
        let rule = PluralRule::for_locale(locale);

        let mut expected_active = BTreeSet::new();
        let mut expected_unfinished = BTreeSet::new();
        let mut expected_untranslated = BTreeSet::new();
        let mut expected_vanished = BTreeSet::new();
        let mut expected_obsolete = BTreeSet::new();

        for msg in &corpus.ui[locale] {
            let id = &corpus.ids[&msg.key()];
            let expected_comments = msg.fluent_comments();
            let check_bundle = |bucket: &str,
                                bundle: &FluentBundle<FluentResource>,
                                errors: &mut Vec<String>| {
                if msg.numerus {
                    for &count in rule.sample_counts() {
                        let form = &msg.forms[rule.qt_form_index(count)];
                        let expected = substitute_qt_placeholders(form, count);
                        match format_with_qt_args(bundle, id, count) {
                            Ok(actual) if actual == expected => {}
                            Ok(actual) => errors.push(format!(
                                "{locale} ({bucket}): plural mismatch on `{id}` (count={count}): expected {expected:?}, got {actual:?}"
                            )),
                            Err(e) => errors.push(format!("{locale} ({bucket}): {e}")),
                        }
                    }
                } else {
                    let expected = substitute_qt_placeholders(&msg.text, 1);
                    match format_with_qt_args(bundle, id, 1) {
                        Ok(actual) if actual == expected => {}
                        Ok(actual) => errors.push(format!(
                            "{locale} ({bucket}): mismatch on `{id}`: expected {expected:?}, got {actual:?}"
                        )),
                        Err(e) => errors.push(format!("{locale} ({bucket}): {e}")),
                    }
                }
            };

            match msg.status {
                TsStatus::Finished => {
                    expected_active.insert(id.clone());
                    check_comments(
                        locale,
                        id,
                        &expected_comments,
                        state.active_comments.get(id),
                        &mut errors,
                    );
                    check_bundle("active", &state.active_bundle, &mut errors);
                }
                TsStatus::Unfinished => {
                    if state.active_ids.contains(id) {
                        errors.push(format!(
                            "{locale}: unfinished message `{id}` leaked into active .ftl"
                        ));
                    }
                    if !en.active_ids.contains(id) {
                        errors.push(format!(
                            "{locale}: unfinished message `{id}` has no English fallback in `en`"
                        ));
                    }
                    if msg.has_translation() {
                        expected_unfinished.insert(id.clone());
                        check_comments(
                            locale,
                            id,
                            &expected_comments,
                            state.unfinished.comments.get(id),
                            &mut errors,
                        );
                        if let Some(bundle) = &state.unfinished.bundle {
                            check_bundle("unfinished", bundle, &mut errors);
                        } else {
                            errors.push(format!("{locale}: missing pending/unfinished.ftl"));
                        }
                    } else {
                        expected_untranslated.insert(id.clone());
                    }
                }
                TsStatus::Vanished => {
                    expected_vanished.insert(id.clone());
                    if let Some(bundle) = &state.vanished.bundle {
                        check_bundle("vanished", bundle, &mut errors);
                    } else {
                        errors.push(format!("{locale}: missing pending/vanished.ftl"));
                    }
                }
                TsStatus::Obsolete => {
                    expected_obsolete.insert(id.clone());
                    if let Some(bundle) = &state.obsolete.bundle {
                        check_bundle("obsolete", bundle, &mut errors);
                    } else {
                        errors.push(format!("{locale}: missing pending/obsolete.ftl"));
                    }
                }
            }
        }

        for msg in &corpus.gettext[locale] {
            let id = &corpus.ids[&msg.key()];
            expected_active.insert(id.clone());
            match format_with_qt_args(&state.active_bundle, id, 1) {
                Ok(actual) if actual == msg.text => {}
                Ok(actual) => errors.push(format!(
                    "{locale} (gettext): mismatch on `{id}`: expected {:?}, got {actual:?}",
                    msg.text
                )),
                Err(e) => errors.push(format!("{locale} (gettext): {e}")),
            }
        }

        if state.active_ids != expected_active {
            errors.push(format!(
                "{locale}: active id set differs (expected {}, got {})",
                expected_active.len(),
                state.active_ids.len()
            ));
        }
        if state.unfinished.ids != expected_unfinished {
            errors.push(format!(
                "{locale}: unfinished draft id set differs (expected {}, got {})",
                expected_unfinished.len(),
                state.unfinished.ids.len()
            ));
        }
        if state.unfinished.untranslated != expected_untranslated {
            errors.push(format!(
                "{locale}: untranslated marker set differs (expected {}, got {})",
                expected_untranslated.len(),
                state.unfinished.untranslated.len()
            ));
        }
        if state.vanished.ids != expected_vanished {
            errors.push(format!(
                "{locale}: vanished id set differs (expected {}, got {})",
                expected_vanished.len(),
                state.vanished.ids.len()
            ));
        }
        if state.obsolete.ids != expected_obsolete {
            errors.push(format!(
                "{locale}: obsolete id set differs (expected {}, got {})",
                expected_obsolete.len(),
                state.obsolete.ids.len()
            ));
        }
    }

    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors)
    }
}

fn copy_dir_recursive(src: &Path, dst: &Path) {
    fs::create_dir_all(dst).expect("create dir");
    for entry in fs::read_dir(src).expect("read dir") {
        let entry = entry.expect("dir entry");
        let from = entry.path();
        let to = dst.join(entry.file_name());
        if from.is_dir() {
            copy_dir_recursive(&from, &to);
        } else {
            fs::copy(&from, &to).expect("copy file");
        }
    }
}

struct TempCopy(PathBuf);

impl TempCopy {
    fn from_locales(tag: &str, src: &Path) -> Self {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "hikari-i18n-bijection-{}-{}-{n}",
            std::process::id(),
            tag
        ));
        let _ = fs::remove_dir_all(&dir);
        copy_dir_recursive(src, &dir);
        Self(dir)
    }
}

impl Drop for TempCopy {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn every_ts_string_placeholder_plural_and_status_survived_conversion() {
    let i18n_dir = repo_root().join("i18n");
    let corpus = load_corpus(&i18n_dir);
    verify_bijection(&corpus, &i18n_dir.join("locales")).unwrap_or_else(|errs| {
        panic!(
            "ts <-> ftl bijection check failed ({} errors):\n{}",
            errs.len(),
            errs.iter().take(25).cloned().collect::<Vec<_>>().join("\n")
        )
    });
}

#[test]
fn bijection_check_catches_corrupted_translation_placeholder_plural_and_status() {
    let i18n_dir = repo_root().join("i18n");
    let locales_src = i18n_dir.join("locales");
    let corpus = load_corpus(&i18n_dir);

    {
        let copy = TempCopy::from_locales("text", &locales_src);
        let file = copy.0.join("pl/qt-app.ftl");
        let orig = fs::read_to_string(&file).expect("read qt-app.ftl");
        fs::write(&file, orig.replace("LTR", "RTL")).expect("mutate");
        let errs = verify_bijection(&corpus, &copy.0).expect_err("must catch text corruption");
        assert!(errs.iter().any(|e| e.contains("mismatch")), "{errs:?}");
    }

    {
        let copy = TempCopy::from_locales("placeholder", &locales_src);
        let file = copy.0.join("pl/main-window.ftl");
        let orig = fs::read_to_string(&file).expect("read main-window.ftl");
        assert!(orig.contains("{ $arg1 }"));
        fs::write(&file, orig.replacen("{ $arg1 }", "X", 1)).expect("mutate");
        let errs = verify_bijection(&corpus, &copy.0).expect_err("must catch dropped placeholder");
        assert!(errs.iter().any(|e| e.contains("mismatch")), "{errs:?}");
    }

    {
        let copy = TempCopy::from_locales("plural", &locales_src);
        let file = copy.0.join("pl/grid.ftl");
        let orig = fs::read_to_string(&file).expect("read grid.ftl");
        let mutated = orig.replacen("[few] ", "[few] X", 1);
        assert_ne!(orig, mutated);
        fs::write(&file, mutated).expect("mutate");
        let errs = verify_bijection(&corpus, &copy.0).expect_err("must catch Polish plural change");
        assert!(
            errs.iter().any(|e| e.contains("plural mismatch")),
            "{errs:?}"
        );
    }

    {
        let copy = TempCopy::from_locales("unfinished", &locales_src);
        let file = copy.0.join("pl/pending/unfinished.ftl");
        let orig = fs::read_to_string(&file).expect("read unfinished.ftl");
        let shortened: String = orig
            .lines()
            .filter(|l| !l.starts_with("# untranslated: "))
            .map(|l| format!("{l}\n"))
            .collect();
        fs::write(&file, shortened).expect("mutate");
        let errs = verify_bijection(&corpus, &copy.0).expect_err("must catch missing untranslated");
        assert!(
            errs.iter()
                .any(|e| e.contains("untranslated marker set differs")),
            "{errs:?}"
        );
    }
}
