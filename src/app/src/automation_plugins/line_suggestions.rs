use std::rc::Rc;

use futures::channel::oneshot;
use gpui::{App, Task};
use hikari_automation::LanguageRequest;
use hikari_editor_core::{ProviderHover, ProviderRow};
use hikari_plugin_runtime::suggestions::MAX_COMPLETIONS;
use hikari_plugins_ui::{
    EditorPlace, complete_with_plugins, hover_with_plugins, plugins_complete, plugins_hover,
};
use hikari_seams::EditorField;
use hikari_shell::{EditedPlace, LineSuggestions, LineSuggestionsHandle};

use super::plugin_programs::PluginProgramsGlobal;

pub(super) fn install(cx: &mut App) {
    cx.set_global(LineSuggestionsHandle(Rc::new(PluginSuggestions)));
}

struct PluginSuggestions;

fn field_name(field: EditorField) -> &'static str {
    match field {
        EditorField::Translation => "translation",
        _ => "text",
    }
}

fn place_for_plugins(place: &EditedPlace) -> EditorPlace {
    EditorPlace {
        document: place.document.0,
        line: place.line.0,
        field: field_name(place.field).to_owned(),
        text: place.text.clone(),
        offset: place.offset_utf16,
    }
}

fn request_for_servers(place: &EditedPlace, typed: Option<char>) -> LanguageRequest {
    LanguageRequest {
        document: place.document.0,
        line: place.line.0,
        field: field_name(place.field).to_owned(),
        text: place.text.clone(),
        offset: place.offset_utf16,
        trigger: typed.map(String::from).unwrap_or_default(),
    }
}

impl LineSuggestions for PluginSuggestions {
    fn completes_after(&self, typed: char, field: EditorField, cx: &App) -> bool {
        let (field, typed) = (field_name(field), typed.to_string());
        plugins_complete(field, Some(&typed), cx)
            || cx
                .try_global::<PluginProgramsGlobal>()
                .is_some_and(|programs| programs.servers_complete_after(&typed, field))
    }

    fn explains(&self, field: EditorField, cx: &App) -> bool {
        let field = field_name(field);
        plugins_hover(field, cx)
            || cx
                .try_global::<PluginProgramsGlobal>()
                .is_some_and(|programs| programs.servers_hover(field))
    }

    fn complete(
        &self,
        place: &EditedPlace,
        typed: Option<char>,
        cx: &mut App,
    ) -> Task<Vec<ProviderRow>> {
        let (tell, plugins) = oneshot::channel();
        let trigger = typed.map(String::from);
        complete_with_plugins(
            &place_for_plugins(place),
            trigger.as_deref(),
            move |items, _| {
                let _ = tell.send(items);
            },
            cx,
        );
        let servers = cx
            .try_global::<PluginProgramsGlobal>()
            .map(|programs| programs.complete_with_servers(request_for_servers(place, typed)));
        cx.spawn(async move |_| {
            let plugins = plugins.await.unwrap_or_default();
            let servers = match servers {
                Some(servers) => servers.await.unwrap_or_default(),
                None => Vec::new(),
            };
            let plugins = plugins.into_iter().map(|item| ProviderRow {
                label: item.label,
                insert: item.insert,
                detail: item.detail,
                source: item.source,
                from: item.from,
                to: item.to,
                snippet: item.is_snippet,
            });
            let servers = servers.into_iter().map(|item| ProviderRow {
                label: item.label,
                insert: item.insert,
                detail: item.detail,
                source: item.source,
                from: item.from,
                to: item.to,
                snippet: item.snippet,
            });
            plugins.chain(servers).take(MAX_COMPLETIONS).collect()
        })
    }

    fn explain(&self, place: &EditedPlace, cx: &mut App) -> Task<Option<ProviderHover>> {
        let (tell, plugins) = oneshot::channel();
        hover_with_plugins(
            &place_for_plugins(place),
            move |hover, _| {
                let _ = tell.send(hover);
            },
            cx,
        );
        let servers = cx
            .try_global::<PluginProgramsGlobal>()
            .map(|programs| programs.hover_with_servers(request_for_servers(place, None)));
        cx.spawn(async move |_| {
            if let Some(hover) = plugins.await.ok().flatten() {
                return Some(ProviderHover {
                    text: hover.text,
                    source: hover.source,
                    from: hover.from,
                    to: hover.to,
                });
            }
            let hover = servers?.await.ok().flatten()?;
            Some(ProviderHover {
                text: hover.contents,
                source: hover.source,
                from: hover.from,
                to: hover.to,
            })
        })
    }
}
