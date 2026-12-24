use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;

use gpui::{App, ElementId, Entity, SharedString, Window};
use gpui_component::input::{InputEvent, InputState};
use hikari_matroska::mux::languages::{LANGUAGES, canonical_language_tag, find_language};
use hikari_shell::I18nHandle;
use hikari_shell::controls::{ChoiceDetail, ChoiceSearch, EditableComboBox};

use crate::lifecycle::dialog_window::tr;

const MAX_RECENT: usize = 8;

const COMMON_LANGUAGES: [(&str, &str); 24] = [
    ("ar", "matroska-mux-language-ar"),
    ("de", "matroska-mux-language-de"),
    ("en", "matroska-mux-language-en"),
    ("es", "matroska-mux-language-es"),
    ("es-419", "matroska-mux-language-es-419"),
    ("fr", "matroska-mux-language-fr"),
    ("hi", "matroska-mux-language-hi"),
    ("id", "matroska-mux-language-id"),
    ("it", "matroska-mux-language-it"),
    ("ja", "matroska-mux-language-ja"),
    ("ko", "matroska-mux-language-ko"),
    ("ms", "matroska-mux-language-ms"),
    ("nl", "matroska-mux-language-nl"),
    ("pl", "matroska-mux-language-pl"),
    ("pt", "matroska-mux-language-pt"),
    ("pt-BR", "matroska-mux-language-pt-br"),
    ("ru", "matroska-mux-language-ru"),
    ("ta", "matroska-mux-language-ta"),
    ("th", "matroska-mux-language-th"),
    ("tr", "matroska-mux-language-tr"),
    ("uk", "matroska-mux-language-uk"),
    ("vi", "matroska-mux-language-vi"),
    ("zh-Hans", "matroska-mux-language-zh-hans"),
    ("zh-Hant", "matroska-mux-language-zh-hant"),
];

#[derive(Clone)]
struct LanguageList {
    labels: Rc<[SharedString]>,
    values: Rc<[SharedString]>,
    details: Rc<[ChoiceDetail]>,
}

struct CachedLanguageList {
    locale: String,
    recent: Vec<String>,
    list: LanguageList,
}

thread_local! {
    static RECENT_LANGUAGES: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    static PICKER_CACHE: RefCell<Option<CachedLanguageList>> = const { RefCell::new(None) };
}

fn record_recent_language(tag: &str) {
    let Some(canonical) = canonical_language_tag(tag) else {
        return;
    };
    if canonical == "und" {
        return;
    }
    RECENT_LANGUAGES.with(|recent| {
        let mut recent = recent.borrow_mut();
        recent.retain(|existing| existing != &canonical);
        recent.insert(0, canonical);
        recent.truncate(MAX_RECENT);
    });
}

fn merged_recent(project_recent: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    let mut push = |tag: &str| {
        if let Some(canonical) = canonical_language_tag(tag)
            && canonical != "und"
            && !out.contains(&canonical)
            && out.len() < MAX_RECENT
        {
            out.push(canonical);
        }
    };
    for tag in project_recent {
        push(tag);
    }
    RECENT_LANGUAGES.with(|recent| {
        for tag in recent.borrow().iter() {
            push(tag);
        }
    });
    out
}

fn describe_language(tag: &str, cx: &App) -> (SharedString, SharedString) {
    let localized = COMMON_LANGUAGES
        .iter()
        .find(|(common, _)| common.eq_ignore_ascii_case(tag))
        .map(|(_, ftl_id)| tr(cx, ftl_id));
    let primary = tag.split('-').next().unwrap_or(tag);
    let entry = find_language(primary);
    let label = match (&localized, entry) {
        (Some(name), _) => SharedString::from(format!("{tag} · {name}")),
        (None, Some(entry)) => SharedString::from(format!("{tag} · {}", entry.english_name)),
        (None, None) => SharedString::from(tag.to_owned()),
    };
    let mut search_terms: Vec<&str> = vec![tag];
    if let Some(entry) = entry {
        for code in [entry.iso639_2b, entry.iso639_2t] {
            if !code.is_empty()
                && !search_terms
                    .iter()
                    .any(|term| term.eq_ignore_ascii_case(code))
            {
                search_terms.push(code);
            }
        }
        let english = entry.english_name;
        let same_as_label = localized
            .as_ref()
            .is_none_or(|name| name.eq_ignore_ascii_case(english));
        if !same_as_label {
            search_terms.push(english);
        }
    }
    let detail_id = SharedString::from(search_terms.join(" · "));
    (label, detail_id)
}

fn build_language_list(recent: &[String], cx: &App) -> LanguageList {
    let capacity = recent.len() + COMMON_LANGUAGES.len() + LANGUAGES.len();
    let mut labels = Vec::with_capacity(capacity);
    let mut values = Vec::with_capacity(capacity);
    let mut details = Vec::with_capacity(capacity);
    let mut seen: HashSet<String> = HashSet::with_capacity(capacity);

    let recent_group = Some(tr(cx, "matroska-mux-language-group-recent"));
    let common_group = Some(tr(cx, "matroska-mux-language-group-common"));
    let all_group = Some(tr(cx, "matroska-mux-language-group-all"));

    let mut push_entry = |tag: &str, group: &Option<SharedString>| {
        if !seen.insert(tag.to_ascii_lowercase()) {
            return;
        }
        let (label, detail_id) = describe_language(tag, cx);
        labels.push(label);
        values.push(SharedString::from(tag.to_owned()));
        details.push(ChoiceDetail {
            id: detail_id,
            group: group.clone(),
        });
    };

    for tag in recent {
        push_entry(tag, &recent_group);
    }
    for (tag, _) in COMMON_LANGUAGES {
        push_entry(tag, &common_group);
    }
    for entry in LANGUAGES {
        push_entry(entry.tag, &all_group);
    }

    LanguageList {
        labels: labels.into(),
        values: values.into(),
        details: details.into(),
    }
}

fn cached_language_list(project_recent: &[String], cx: &App) -> LanguageList {
    let locale = cx
        .try_global::<I18nHandle>()
        .map(|i18n| i18n.0.read(cx).locale().to_owned())
        .unwrap_or_default();
    let recent = merged_recent(project_recent);
    PICKER_CACHE.with(|cache| {
        if let Some(cached) = cache.borrow().as_ref()
            && cached.locale == locale
            && cached.recent == recent
        {
            return cached.list.clone();
        }
        let list = build_language_list(&recent, cx);
        *cache.borrow_mut() = Some(CachedLanguageList {
            locale,
            recent,
            list: list.clone(),
        });
        list
    })
}

fn set_language(field: &Entity<InputState>, tag: &str, window: &mut Window, cx: &mut App) {
    field.update(cx, |field, cx| {
        if &*field.value() != tag {
            field.set_value(tag.to_owned(), window, cx);
        }
        // gpui-component's `set_value` emits no `Change`.
        cx.emit(InputEvent::Change);
    });
}

/// Searchable BCP 47 language picker with ISO 639-1/639-2 validation and recent languages first.
pub(crate) fn language_box_with_recent(
    id: impl Into<ElementId>,
    field: &Entity<InputState>,
    project_recent: &[String],
    cx: &App,
) -> EditableComboBox {
    let list = cached_language_list(project_recent, cx);
    let typed = field.read(cx).value();
    let trimmed = typed.trim();
    let is_invalid = !trimmed.is_empty() && canonical_language_tag(trimmed).is_none();
    let search = ChoiceSearch {
        placeholder: tr(cx, "matroska-mux-language-search"),
        no_matches: tr(cx, "matroska-mux-language-no-matches"),
    };
    let picks = field.clone();
    let values = Rc::clone(&list.values);
    EditableComboBox::from_shared(id, field, list.labels)
        .shared_values(list.values)
        .searchable(list.details, search)
        .normalize(canonical_language_tag)
        .error(is_invalid)
        .aria_label(tr(cx, "matroska-mux-field-language"))
        .on_select(move |picked, window, cx| {
            if let Some(tag) = values.get(picked) {
                record_recent_language(tag);
                set_language(&picks, tag, window, cx);
            }
        })
}

/// Searchable BCP 47 language picker without extra project-specific recent languages.
pub(crate) fn language_box(
    id: impl Into<ElementId>,
    field: &Entity<InputState>,
    cx: &App,
) -> EditableComboBox {
    language_box_with_recent(id, field, &[], cx)
}

#[cfg(test)]
pub(crate) fn pick_language(
    field: &Entity<InputState>,
    picked: usize,
    window: &mut Window,
    cx: &mut App,
) {
    set_language(field, COMMON_LANGUAGES[picked].0, window, cx);
}
