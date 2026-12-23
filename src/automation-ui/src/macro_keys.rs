use std::collections::{BTreeMap, BTreeSet};

use gpui::{App, BorrowAppContext as _, Entity, Global};
use hikari_automation::{
    AliasProblem, AutomationRegistry, MacroIdentity, alias_of_legacy_name, script_file_name,
};
use hikari_hotkeys::{
    MacroProblem, RegisteredMacroCommand, UnusableMacro, is_plugin_command, legacy_name_of,
};
use hikari_lua_protocol::{ScriptState, ScriptStatus};
use hikari_settings::AutomationHotkey;
use hikari_shell::{CommandRegistry, KeymapEntity, KeymapHandle};
use serde_json::json;

use crate::runtime::{AutomationRuntime, AutomationRuntimeHandle};
use crate::wiring::{runtime, script_guard};

/// Shortcut ids whose commands are registered, so that a script's keys go free when it unloads.
#[derive(Default)]
struct BoundMacros(BTreeSet<String>);

impl Global for BoundMacros {}

/// The id qt-final saves a macro's shortcut under.
pub(crate) fn shortcut_id(path: &str, ordinal: usize) -> String {
    let ordinal = i32::try_from(ordinal).unwrap_or(i32::MAX);
    legacy_name_of(script_file_name(path), ordinal)
}

fn keymap(cx: &App) -> Option<Entity<KeymapEntity>> {
    cx.try_global::<KeymapHandle>().map(|h| h.0.clone())
}

fn command_of(identity: &MacroIdentity, scripts: &[ScriptStatus]) -> RegisteredMacroCommand {
    let file = script_file_name(&identity.script_path);
    let script = scripts.iter().find(|s| s.path == identity.script_path);
    let own_name = script.map_or("", |script| script.info.name.as_str());
    RegisteredMacroCommand {
        id: legacy_name_of(file, identity.ordinal),
        title: identity.name.clone(),
        script_name: if own_name.is_empty() { file } else { own_name }.to_owned(),
        script_sha256: identity.script_sha256.clone(),
    }
}

fn problem_of(problem: AliasProblem) -> MacroProblem {
    match problem {
        AliasProblem::MalformedAlias => MacroProblem::NotAMacro,
        AliasProblem::MissingScript => MacroProblem::MissingScript,
        AliasProblem::BasenameCollision => MacroProblem::SeveralScripts,
        AliasProblem::OrdinalOutOfRange => MacroProblem::NoSuchMacro,
        AliasProblem::RegistrationChanged => MacroProblem::Changed,
    }
}

/// Says why a shortcut imported for a macro would run nothing with the scripts loaded now; empty
/// when it works or its script is still loading.
pub fn imported_macro_problems(cx: &mut App) -> impl Fn(&str) -> String + Send + Sync + use<> {
    let scripts = runtime(cx).ok().map(|handle| {
        let registry = handle.update(cx, |rt, _| rt.registry().clone());
        (registry, handle.read(cx).scripts().to_vec())
    });
    move |alias| {
        let problem = scripts
            .as_ref()
            .and_then(|(registry, scripts)| imported_macro_problem(alias, registry, scripts));
        problem.unwrap_or_default().to_owned()
    }
}

fn imported_macro_problem(
    alias: &str,
    registry: &AutomationRegistry,
    scripts: &[ScriptStatus],
) -> Option<&'static str> {
    let file = alias.rsplit_once(':').map_or(alias, |(file, _)| file);
    let mut same_file = scripts.iter().filter(|s| script_file_name(&s.path) == file);
    if same_file.any(|s| s.state == ScriptState::Loading) {
        return None;
    }
    Some(match registry.resolve(alias, None).problem? {
        AliasProblem::MissingScript => "no loaded script has this file name",
        AliasProblem::BasenameCollision => "several loaded scripts have this file name",
        AliasProblem::OrdinalOutOfRange => "the script has no macro of this ordinal",
        AliasProblem::MalformedAlias | AliasProblem::RegistrationChanged => {
            "the script's registration differs"
        }
    })
}

/// Whether several loaded scripts share the file name, so a shortcut can't tell their macros apart.
pub(crate) fn is_ambiguous(runtime: &Entity<AutomationRuntime>, path: &str, cx: &App) -> bool {
    let name = script_file_name(path);
    let loaded = runtime.read(cx).scripts().iter();
    loaded.filter(|s| script_file_name(&s.path) == name).count() > 1
}

/// Why the saved shortcut `saved` can't be used, and the macro a new one would be saved for.
fn unusable(
    saved: &AutomationHotkey,
    registry: &AutomationRegistry,
    scripts: &[ScriptStatus],
) -> Option<UnusableMacro> {
    let alias = alias_of_legacy_name(&saved.id).unwrap_or_default();
    let recorded = (!saved.name.is_empty()).then(|| MacroIdentity {
        script_path: String::new(),
        script_sha256: saved.script_sha256.clone(),
        ordinal: 0,
        name: saved.name.clone(),
    });
    let problem = registry.resolve(&alias, recorded.as_ref()).problem?;
    let current = registry.resolve(&alias, None).identity;
    Some(UnusableMacro {
        problem: problem_of(problem),
        current: current.map(|identity| command_of(&identity, scripts)),
    })
}

/// Lists the loaded macros in the keymap, makes their shortcuts run them, and drops the others'.
pub(crate) fn sync(handle: &Entity<AutomationRuntime>, cx: &mut App) {
    let Some(keymap) = keymap(cx) else {
        return;
    };
    let registry = handle.update(cx, |rt, _| rt.registry().clone());
    let scripts = handle.read(cx).scripts();
    let saved = keymap.read(cx).saved_script_bindings();
    let held_back: BTreeMap<String, UnusableMacro> = saved
        .iter()
        .filter(|saved| !is_plugin_command(&saved.id))
        .filter_map(|saved| Some((saved.id.clone(), unusable(saved, &registry, scripts)?)))
        .collect();
    let macros: Vec<_> = registry
        .macros()
        .into_iter()
        .filter(|identity| {
            registry
                .resolve(&identity.legacy_alias(), None)
                .problem
                .is_none()
        })
        .map(|identity| (command_of(&identity, scripts), identity))
        .filter(|(command, _)| !held_back.contains_key(&command.id))
        .collect();
    if cx.has_global::<CommandRegistry>() {
        let bound: BTreeSet<String> = macros.iter().map(|(c, _)| c.id.clone()).collect();
        let before = std::mem::replace(&mut cx.default_global::<BoundMacros>().0, bound.clone());
        cx.update_global::<CommandRegistry, _>(|registry, _| {
            for gone in before.difference(&bound) {
                registry.unregister(gone);
            }
            for (command, identity) in &macros {
                let id = &command.id;
                let ordinal = usize::try_from(identity.ordinal).unwrap_or_default();
                let (path, guarded) = (identity.script_path.clone(), identity.script_path.clone());
                registry.register_handler(id, move |_, _, cx| {
                    let ran =
                        runtime(cx)?.update(cx, |rt, cx| rt.run_from_shortcut(&path, ordinal, cx));
                    Ok(json!({ "ran": ran }))
                });
                registry.set_api_guard(id, script_guard(move |_| Some(guarded.clone())));
            }
        });
    }
    let commands: Vec<_> = macros.into_iter().map(|(command, _)| command).collect();
    keymap.update(cx, |keymap, cx| keymap.set_macros(commands, held_back, cx));
}

/// Gives the macro `id` the shortcut `accel`, taking it from its other users when `take`.
pub(crate) fn assign(id: &str, accel: &str, take: bool, cx: &mut App) {
    let handle = cx.global::<AutomationRuntimeHandle>().0.clone();
    let Some(keymap) = keymap(cx) else {
        return;
    };
    keymap.update(cx, |keymap, cx| {
        if take {
            keymap.take_keys(accel, cx);
        }
        keymap.record_macro_shortcut(id, accel, cx);
    });
    sync(&handle, cx);
}

pub(crate) fn clear(id: &str, cx: &mut App) {
    if let Some(keymap) = keymap(cx) {
        keymap.update(cx, |keymap, cx| keymap.clear_script_binding(id, cx));
    }
}

/// The macro's shortcut as shown, and as the keymap stores it.
pub(crate) fn keys_of(id: &str, cx: &App) -> Option<(String, String)> {
    let keymap = keymap(cx)?;
    let keymap = keymap.read(cx);
    let (_, accel) = keymap.script_registry().active_shortcut(id)?;
    Some((keymap.display_shortcut_for(id, None)?, accel.to_owned()))
}

#[cfg(test)]
mod tests {
    use hikari_automation::RegisteredScript;

    use super::*;

    #[test]
    fn an_imported_shortcut_names_its_problem_unless_its_script_is_still_loading() {
        let mut registry = AutomationRegistry::new();
        for path in ["/a/one.lua", "/a/twice.lua", "/b/twice.lua"] {
            registry.set_script(RegisteredScript {
                path: path.to_owned(),
                sha256: String::new(),
                macros: vec!["First".to_owned()],
            });
        }
        let loading = [ScriptStatus {
            path: "/a/late.lua".to_owned(),
            state: ScriptState::Loading,
            ..ScriptStatus::default()
        }];
        let cases = [
            ("one.lua:0", None),
            ("late.lua:0", None),
            ("one.lua:1", Some("the script has no macro of this ordinal")),
            ("gone.lua:0", Some("no loaded script has this file name")),
            (
                "twice.lua:0",
                Some("several loaded scripts have this file name"),
            ),
        ];
        for (alias, problem) in cases {
            assert_eq!(
                imported_macro_problem(alias, &registry, &loading),
                problem,
                "{alias}"
            );
        }
    }
}
