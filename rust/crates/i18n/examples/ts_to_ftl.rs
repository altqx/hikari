#![forbid(unsafe_code)]

#[path = "../tests/ts_support/mod.rs"]
mod ts_support;

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use hikari_i18n::ftl::{
    PlaceholderMode, PluralRule, encode_plural_message, encode_single_message, untranslated_marker,
};
use hikari_i18n::id::context_file_stem;
use ts_support::{TsMessage, TsStatus, load_corpus, repo_root};

fn write_file(path: &Path, content: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create parent dir");
    }
    fs::write(path, content).unwrap_or_else(|e| panic!("failed to write {}: {e}", path.display()));
}

fn push_block(out: &mut String, block: &str) {
    if !out.is_empty() {
        out.push('\n');
    }
    out.push_str(block);
}

fn emit_locale_target(
    locales_dir: &Path,
    locale: &str,
    ui_msgs: &[TsMessage],
    gt_msgs: &[TsMessage],
    ids: &BTreeMap<(String, String, String), String>,
) {
    let locale_dir = locales_dir.join(locale);
    let pending_dir = locale_dir.join("pending");
    let rule = PluralRule::for_locale(locale);

    let mut active_by_file: BTreeMap<String, String> = BTreeMap::new();
    let mut unfinished = String::new();
    let mut untranslated_ids = Vec::new();
    let mut vanished = String::new();
    let mut obsolete = String::new();

    for msg in ui_msgs {
        let id = &ids[&msg.key()];
        let comments = msg.fluent_comments();
        match msg.status {
            TsStatus::Finished => {
                let stem = context_file_stem(&msg.context);
                let block = if msg.numerus {
                    encode_plural_message(id, &comments, &msg.forms, rule, PlaceholderMode::Ui)
                } else {
                    encode_single_message(id, &comments, &msg.text, PlaceholderMode::Ui)
                };
                push_block(active_by_file.entry(stem).or_default(), &block);
            }
            TsStatus::Unfinished => {
                if msg.has_translation() {
                    let block = if msg.numerus {
                        encode_plural_message(id, &comments, &msg.forms, rule, PlaceholderMode::Ui)
                    } else {
                        encode_single_message(id, &comments, &msg.text, PlaceholderMode::Ui)
                    };
                    push_block(&mut unfinished, &block);
                } else {
                    untranslated_ids.push(id.clone());
                }
            }
            TsStatus::Vanished => {
                let block = if msg.numerus {
                    encode_plural_message(id, &comments, &msg.forms, rule, PlaceholderMode::Ui)
                } else {
                    encode_single_message(id, &comments, &msg.text, PlaceholderMode::Ui)
                };
                push_block(&mut vanished, &block);
            }
            TsStatus::Obsolete => {
                let block = if msg.numerus {
                    encode_plural_message(id, &comments, &msg.forms, rule, PlaceholderMode::Ui)
                } else {
                    encode_single_message(id, &comments, &msg.text, PlaceholderMode::Ui)
                };
                push_block(&mut obsolete, &block);
            }
        }
    }

    if !untranslated_ids.is_empty() {
        if !unfinished.is_empty() {
            unfinished.push('\n');
        }
        for id in untranslated_ids {
            unfinished.push_str(&untranslated_marker(&id));
        }
    }

    let mut gt_out = String::new();
    for msg in gt_msgs {
        let id = &ids[&msg.key()];
        let comments = msg.fluent_comments();
        let block = encode_single_message(id, &comments, &msg.text, PlaceholderMode::Verbatim);
        push_block(&mut gt_out, &block);
    }
    active_by_file.insert(hikari_i18n::GETTEXT_DOMAIN.to_string(), gt_out);

    for (stem, content) in active_by_file {
        write_file(&locale_dir.join(format!("{stem}.ftl")), &content);
    }
    if !unfinished.is_empty() {
        write_file(&pending_dir.join("unfinished.ftl"), &unfinished);
    }
    if !vanished.is_empty() {
        write_file(&pending_dir.join("vanished.ftl"), &vanished);
    }
    if !obsolete.is_empty() {
        write_file(&pending_dir.join("obsolete.ftl"), &obsolete);
    }
}

fn emit_english(
    locales_dir: &Path,
    ui_reference: &[TsMessage],
    gt_reference: &[TsMessage],
    en_plurals: &BTreeMap<(String, String, String), TsMessage>,
    ids: &BTreeMap<(String, String, String), String>,
) {
    let locale_dir = locales_dir.join("en");
    let pending_dir = locale_dir.join("pending");

    let mut active_by_file: BTreeMap<String, String> = BTreeMap::new();
    let mut vanished = String::new();
    let mut obsolete = String::new();
    let mut seen = BTreeSet::new();

    for msg in ui_reference {
        let key = msg.key();
        if !seen.insert(key.clone()) {
            continue;
        }
        let id = &ids[&key];
        let comments = en_plurals
            .get(&key)
            .map(TsMessage::fluent_comments)
            .filter(|c| !c.is_empty())
            .unwrap_or_else(|| msg.fluent_comments());

        match msg.status {
            TsStatus::Finished | TsStatus::Unfinished => {
                let stem = context_file_stem(&msg.context);
                let block = if let Some(en_msg) = en_plurals.get(&key) {
                    encode_plural_message(
                        id,
                        &comments,
                        &en_msg.forms,
                        PluralRule::OneOther,
                        PlaceholderMode::Ui,
                    )
                } else {
                    encode_single_message(id, &comments, &msg.source, PlaceholderMode::Ui)
                };
                push_block(active_by_file.entry(stem).or_default(), &block);
            }
            TsStatus::Vanished => {
                let block = encode_single_message(id, &comments, &msg.source, PlaceholderMode::Ui);
                push_block(&mut vanished, &block);
            }
            TsStatus::Obsolete => {
                let block = encode_single_message(id, &comments, &msg.source, PlaceholderMode::Ui);
                push_block(&mut obsolete, &block);
            }
        }
    }

    let mut gt_out = String::new();
    for msg in gt_reference {
        let id = &ids[&msg.key()];
        let comments = msg.fluent_comments();
        let block = encode_single_message(id, &comments, &msg.source, PlaceholderMode::Verbatim);
        push_block(&mut gt_out, &block);
    }
    active_by_file.insert(hikari_i18n::GETTEXT_DOMAIN.to_string(), gt_out);

    for (stem, content) in active_by_file {
        write_file(&locale_dir.join(format!("{stem}.ftl")), &content);
    }
    if !vanished.is_empty() {
        write_file(&pending_dir.join("vanished.ftl"), &vanished);
    }
    if !obsolete.is_empty() {
        write_file(&pending_dir.join("obsolete.ftl"), &obsolete);
    }
}

fn main() {
    let root = repo_root();
    let i18n_dir = root.join("i18n");
    let locales_dir = i18n_dir.join("locales");
    if locales_dir.exists() {
        fs::remove_dir_all(&locales_dir).expect("clean existing i18n/locales");
    }

    let corpus = load_corpus(&i18n_dir);
    emit_english(
        &locales_dir,
        &corpus.ui["pl"],
        &corpus.gettext["pl"],
        &corpus.en_plurals,
        &corpus.ids,
    );
    for &locale in &["pl", "ko-KR", "ta", "th-TH"] {
        emit_locale_target(
            &locales_dir,
            locale,
            &corpus.ui[locale],
            &corpus.gettext[locale],
            &corpus.ids,
        );
    }

    let stats = hikari_i18n::verify::verify_all_locales(&locales_dir, hikari_i18n::LOCALES)
        .unwrap_or_else(|errs| {
            for e in errs.iter().take(20) {
                eprintln!("{e}");
            }
            panic!("verification failed ({} errors)", errs.len());
        });
    println!(
        "Generated Fluent locales in {}: {} locales, {} active files ({} msgs), {} pending files ({} msgs), {} evaluations ok",
        locales_dir.display(),
        stats.locale_count,
        stats.active_files,
        stats.active_messages,
        stats.pending_files,
        stats.pending_messages,
        stats.evaluations,
    );
}
