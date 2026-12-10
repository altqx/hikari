use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use fluent_bundle::{FluentArgs, FluentBundle, FluentResource};
use fluent_syntax::ast::{Entry, Expression, InlineExpression, Pattern, PatternElement};
use fluent_syntax::parser;
use unic_langid::LanguageIdentifier;

use crate::ftl::PluralRule;

#[derive(Debug, Default)]
pub struct VerifyStats {
    pub locale_count: usize,
    pub active_files: usize,
    pub pending_files: usize,
    pub active_messages: usize,
    pub pending_messages: usize,
    pub evaluations: usize,
}

#[derive(Debug)]
pub struct ParsedFile {
    pub path: PathBuf,
    pub source: String,
    pub message_ids: Vec<String>,
    pub variables: BTreeMap<String, BTreeSet<String>>,
    pub comments: BTreeMap<String, Vec<String>>,
    pub untranslated_markers: BTreeSet<String>,
}

pub fn parse_ftl_file(path: &Path) -> Result<ParsedFile, Vec<String>> {
    let source = fs::read_to_string(path).map_err(|e| vec![format!("{}: {e}", path.display())])?;
    let ast = parser::parse(source.as_str()).map_err(|(_, errs)| {
        errs.into_iter()
            .map(|e| format!("{}: syntax error: {e:?}", path.display()))
            .collect::<Vec<_>>()
    })?;

    let mut message_ids = Vec::new();
    let mut seen = BTreeSet::new();
    let mut variables = BTreeMap::new();
    let mut comments = BTreeMap::new();
    let mut untranslated_markers = BTreeSet::new();
    let mut errors = Vec::new();

    for entry in &ast.body {
        match entry {
            Entry::Message(msg) => {
                let id = msg.id.name.to_string();
                if !seen.insert(id.clone()) {
                    errors.push(format!("{}: duplicate message id `{id}`", path.display()));
                    continue;
                }
                let mut vars = BTreeSet::new();
                if let Some(pat) = &msg.value {
                    collect_pattern_vars(pat, &mut vars);
                } else {
                    errors.push(format!("{}: message `{id}` has no value", path.display()));
                }
                if let Some(comment) = &msg.comment {
                    comments.insert(
                        id.clone(),
                        comment.content.iter().map(|s| (*s).to_string()).collect(),
                    );
                }
                variables.insert(id.clone(), vars);
                message_ids.push(id);
            }
            Entry::Comment(comment) => {
                for line in &comment.content {
                    if let Some(rest) = line.strip_prefix("untranslated: ") {
                        untranslated_markers.insert(rest.trim().to_string());
                    }
                }
            }
            _ => {}
        }
    }

    if !errors.is_empty() {
        return Err(errors);
    }

    Ok(ParsedFile {
        path: path.to_path_buf(),
        source,
        message_ids,
        variables,
        comments,
        untranslated_markers,
    })
}

fn collect_pattern_vars(pattern: &Pattern<&str>, out: &mut BTreeSet<String>) {
    for element in &pattern.elements {
        if let PatternElement::Placeable { expression } = element {
            collect_expr_vars(expression, out);
        }
    }
}

fn collect_expr_vars(expr: &Expression<&str>, out: &mut BTreeSet<String>) {
    match expr {
        Expression::Select { selector, variants } => {
            collect_inline_vars(selector, out);
            for variant in variants {
                collect_pattern_vars(&variant.value, out);
            }
        }
        Expression::Inline(inline) => collect_inline_vars(inline, out),
    }
}

fn collect_inline_vars(inline: &InlineExpression<&str>, out: &mut BTreeSet<String>) {
    if let InlineExpression::VariableReference { id } = inline {
        out.insert(id.name.to_string());
    }
}

pub fn list_ftl_files(dir: &Path) -> Result<Vec<PathBuf>, Vec<String>> {
    if !dir.exists() {
        return Ok(Vec::new());
    }
    let mut files = Vec::new();
    let entries = fs::read_dir(dir).map_err(|e| vec![format!("{}: {e}", dir.display())])?;
    for entry in entries {
        let entry = entry.map_err(|e| vec![format!("{}: {e}", dir.display())])?;
        let path = entry.path();
        if path.is_file() && path.extension().and_then(|e| e.to_str()) == Some("ftl") {
            files.push(path);
        }
    }
    files.sort();
    Ok(files)
}

pub fn load_bundle(
    locale: &str,
    files: &[ParsedFile],
) -> Result<FluentBundle<FluentResource>, Vec<String>> {
    let lang: LanguageIdentifier = locale
        .parse()
        .map_err(|e| vec![format!("invalid locale `{locale}`: {e}")])?;
    let mut bundle = FluentBundle::new(vec![lang]);
    bundle.set_use_isolating(false);
    let mut errors = Vec::new();
    for file in files {
        match FluentResource::try_new(file.source.clone()) {
            Ok(res) => {
                if let Err(errs) = bundle.add_resource(res) {
                    for err in errs {
                        errors.push(format!("{}: bundle error: {err:?}", file.path.display()));
                    }
                }
            }
            Err((_, errs)) => {
                for err in errs {
                    errors.push(format!("{}: parse error: {err:?}", file.path.display()));
                }
            }
        }
    }
    if errors.is_empty() {
        Ok(bundle)
    } else {
        Err(errors)
    }
}

pub fn verify_all_locales(
    locales_dir: &Path,
    locales: &[&str],
) -> Result<VerifyStats, Vec<String>> {
    let mut stats = VerifyStats::default();
    let mut errors = Vec::new();
    let mut en_active_vars: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();

    for &locale in locales {
        let locale_dir = locales_dir.join(locale);
        if !locale_dir.is_dir() {
            errors.push(format!(
                "missing locale directory: {}",
                locale_dir.display()
            ));
            continue;
        }
        stats.locale_count += 1;

        let active_paths = match list_ftl_files(&locale_dir) {
            Ok(p) => p,
            Err(e) => {
                errors.extend(e);
                continue;
            }
        };
        let pending_paths = match list_ftl_files(&locale_dir.join("pending")) {
            Ok(p) => p,
            Err(e) => {
                errors.extend(e);
                continue;
            }
        };

        let mut active_files = Vec::new();
        let mut active_vars: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        for path in active_paths {
            stats.active_files += 1;
            match parse_ftl_file(&path) {
                Ok(parsed) => {
                    for id in &parsed.message_ids {
                        if active_vars.contains_key(id) {
                            errors.push(format!(
                                "{locale}: duplicate active message `{id}` across files"
                            ));
                        } else {
                            active_vars.insert(id.clone(), parsed.variables[id].clone());
                        }
                    }
                    active_files.push(parsed);
                }
                Err(e) => errors.extend(e),
            }
        }

        let mut pending_files = Vec::new();
        let mut pending_ids = BTreeSet::new();
        for path in pending_paths {
            stats.pending_files += 1;
            match parse_ftl_file(&path) {
                Ok(parsed) => {
                    for id in &parsed.message_ids {
                        if !pending_ids.insert(id.clone()) {
                            errors.push(format!(
                                "{locale}: duplicate pending message `{id}` across files"
                            ));
                        }
                        if active_vars.contains_key(id) {
                            errors.push(format!(
                                "{locale}: message `{id}` appears in both active and pending"
                            ));
                        }
                    }
                    pending_files.push(parsed);
                }
                Err(e) => errors.extend(e),
            }
        }

        stats.active_messages += active_vars.len();
        stats.pending_messages += pending_ids.len();

        let bundle = match load_bundle(locale, &active_files) {
            Ok(b) => b,
            Err(e) => {
                errors.extend(e);
                continue;
            }
        };

        let rule = PluralRule::for_locale(locale);
        for (id, vars) in &active_vars {
            let Some(msg) = bundle.get_message(id) else {
                errors.push(format!("{locale}: bundle missing `{id}`"));
                continue;
            };
            let Some(pat) = msg.value() else {
                errors.push(format!("{locale}: message `{id}` has no value"));
                continue;
            };
            let counts: &[i64] = if vars.contains("count") {
                rule.sample_counts()
            } else {
                &[1]
            };
            for &count in counts {
                let mut args = FluentArgs::new();
                for var in vars {
                    if var == "count" {
                        args.set("count", count);
                    } else {
                        args.set(var.as_str(), format!("«{var}»"));
                    }
                }
                let mut fmt_errors = Vec::new();
                let formatted = bundle.format_pattern(pat, Some(&args), &mut fmt_errors);
                stats.evaluations += 1;
                if !fmt_errors.is_empty() {
                    errors.push(format!(
                        "{locale}: format error on `{id}` (count={count}): {fmt_errors:?}"
                    ));
                }
                if formatted.is_empty() {
                    errors.push(format!("{locale}: `{id}` formatted to empty string"));
                }
            }
        }

        for pending in &pending_files {
            if let Ok(p_bundle) = load_bundle(locale, std::slice::from_ref(pending)) {
                for id in &pending.message_ids {
                    let vars = &pending.variables[id];
                    let Some(pat) = p_bundle.get_message(id).and_then(|m| m.value()) else {
                        continue;
                    };
                    let mut args = FluentArgs::new();
                    for var in vars {
                        if var == "count" {
                            args.set("count", 2);
                        } else {
                            args.set(var.as_str(), format!("«{var}»"));
                        }
                    }
                    let mut fmt_errors = Vec::new();
                    let _ = p_bundle.format_pattern(pat, Some(&args), &mut fmt_errors);
                    stats.evaluations += 1;
                    if !fmt_errors.is_empty() {
                        errors.push(format!(
                            "{locale}: pending format error on `{id}`: {fmt_errors:?}"
                        ));
                    }
                }
            }
        }

        if locale == "en" {
            en_active_vars = active_vars;
        } else if !en_active_vars.is_empty() {
            for (id, vars) in &active_vars {
                match en_active_vars.get(id) {
                    None => errors.push(format!(
                        "{locale}: active message `{id}` has no English source in `en`"
                    )),
                    Some(en_vars) => {
                        for var in vars {
                            if !en_vars.contains(var) {
                                errors.push(format!(
                                    "{locale}: `{id}` uses variable `${var}` absent from `en` ({en_vars:?})"
                                ));
                            }
                        }
                    }
                }
            }
        }
    }

    if errors.is_empty() {
        Ok(stats)
    } else {
        Err(errors)
    }
}
