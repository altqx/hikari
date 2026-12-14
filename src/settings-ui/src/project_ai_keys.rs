use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use gpui::{
    AnyElement, App, AppContext as _, Context, Div, Entity, Focusable as _, FontWeight, Global,
    InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use gpui_component::input::{InputEvent, InputState};
use hikari_i18n::FluentArgs;
use hikari_settings::WindowId;
use hikari_shell::{
    ButtonRole, CommandRegistry, OpenProject, active_theme, colour_to_rgba, control_colours,
    field_frame, load_project_tier, push_button, themed_icon, tool_button, window_project,
};
use hikari_workspace::project_credentials::ProjectCredentials;
use hikari_workspace::project_file::ProjectFile;
use hikari_workspace::project_keys::{KeyName, KeySource, resolve_project_key};
use serde_json::Value;

use crate::panel::SettingsPanelView;
use crate::qt_page::{body_text_px, sized_input, text_tooltip};

const WINDOW: WindowId = WindowId(0);
const TYPING_PAUSE: Duration = Duration::from_millis(500);
const PROVIDER_WIDTH: f32 = 140.0;
const ENV_WIDTH: f32 = 160.0;
const ENTRY_WIDTH: f32 = 120.0;
const TRUST_COMMAND: &str = "project.trust";
const RELOAD_COMMAND: &str = "project.reload";

/// An AI provider the Project › AI › Keys table lists: Settings › AI's providers, in order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectKeyProvider {
    pub id: String,
    pub name: String,
    pub needs_key: bool,
}

/// Lists the configured AI providers for the Project › AI › Keys table; the app installs it.
#[derive(Clone)]
pub struct ProjectKeyProviders(pub Arc<dyn Fn() -> Vec<ProjectKeyProvider> + Send + Sync>);

impl Global for ProjectKeyProviders {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum KeyUsed {
    Yours,
    Untrusted,
    Environment,
    File,
    NoFile,
    NotFound,
    NoKey,
}

#[derive(Debug, Clone)]
struct KeyRow {
    id: String,
    name: String,
    needs_key: bool,
    known: bool,
    names: KeyName,
    used: KeyUsed,
    from: String,
}

impl KeyRow {
    fn editable(&self) -> bool {
        self.needs_key && self.known
    }
}

struct KeysState {
    trusted: bool,
    rows: Vec<KeyRow>,
    values_found: Vec<String>,
    credentials_exists: bool,
    credentials_path: PathBuf,
}

fn environment(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.is_empty())
}

fn keys_state(project: &OpenProject, providers: &[ProjectKeyProvider]) -> KeysState {
    let file = ProjectFile::open(&project.root);
    let names = file.ai_key_names();
    let credentials = ProjectCredentials::new(&project.root);
    let (stored, _) = credentials.keys();
    let exists = credentials.exists();
    let row = |id: &str, label: &str, needs_key: bool| {
        let named = names.by_provider.get(id);
        let key = named.and_then(|name| resolve_project_key(name, environment, &stored));
        let used = match (needs_key, named, &key) {
            (false, _, _) => KeyUsed::NoKey,
            (true, None, _) => KeyUsed::Yours,
            _ if !project.trusted => KeyUsed::Untrusted,
            (true, Some(_), Some(found)) if found.source == KeySource::Environment => {
                KeyUsed::Environment
            }
            (true, Some(_), Some(_)) => KeyUsed::File,
            (true, Some(name), None) if !name.entry.is_empty() && !exists => KeyUsed::NoFile,
            (true, Some(_), None) => KeyUsed::NotFound,
        };
        KeyRow {
            id: id.to_owned(),
            name: label.to_owned(),
            needs_key,
            known: !label.is_empty(),
            names: named.cloned().unwrap_or_default(),
            used,
            from: key.map(|k| k.from).unwrap_or_default(),
        }
    };
    let mut rows: Vec<KeyRow> = providers
        .iter()
        .map(|p| {
            let label = if p.name.is_empty() { &p.id } else { &p.name };
            row(&p.id, label, p.needs_key)
        })
        .collect();
    for id in names.by_provider.keys() {
        if !rows.iter().any(|r| &r.id == id) {
            rows.push(row(id, "", true));
        }
    }
    KeysState {
        trusted: project.trusted,
        rows,
        values_found: names.values_found,
        credentials_exists: exists,
        credentials_path: credentials.path(),
    }
}

fn apply_key_name(id: &str, env: &str, entry: &str, cx: &mut App) -> bool {
    let Some(project) = window_project(WINDOW, cx) else {
        return false;
    };
    let mut file = ProjectFile::open(&project.root);
    let name = KeyName {
        env: env.trim().to_owned(),
        entry: entry.trim().to_owned(),
    };
    let unchanged = file
        .ai_key_names()
        .by_provider
        .get(id)
        .map_or(name.is_empty(), |current| *current == name);
    if unchanged {
        return true;
    }
    let ok = file.set_ai_key_name(id, &name);
    reload_project(cx);
    ok
}

fn reload_project(cx: &mut App) {
    if CommandRegistry::dispatch_global(RELOAD_COMMAND, &Value::Null, None, cx).is_err() {
        load_project_tier(WINDOW, cx);
    }
}

fn create_credentials(root: &Path) -> bool {
    let names = ProjectFile::open(root).ai_key_names();
    let entries: Vec<&str> = names
        .by_provider
        .values()
        .filter(|n| !n.entry.is_empty())
        .map(|n| n.entry.as_str())
        .collect();
    ProjectCredentials::new(root).create(&entries)
}

fn move_keys_to_credentials(root: &Path) -> bool {
    let mut file = ProjectFile::open(root);
    let credentials = ProjectCredentials::new(root);
    let mut ok = true;
    for value in file.ai_key_values() {
        if !credentials.put(&value.provider, &value.key) {
            ok = false;
            continue;
        }
        let moved = if value.in_keys_table {
            file.remove_keys_entry(&value.provider)
        } else {
            file.set_ai_key_name(
                &value.provider,
                &KeyName {
                    env: String::new(),
                    entry: value.provider.clone(),
                },
            )
        };
        ok = moved && ok;
    }
    ok
}

fn inline_bar(icon: AnyElement, text: SharedString, action: AnyElement, cx: &App) -> Div {
    let c = control_colours(cx);
    div()
        .w_full()
        .py(px(6.0))
        .pl(px(10.0))
        .pr(px(6.0))
        .flex()
        .items_center()
        .gap(px(8.0))
        .bg(c.raised)
        .border_t_1()
        .border_b_1()
        .border_color(c.line)
        .child(icon)
        .child(div().flex_1().min_w_0().child(text))
        .child(action)
}

impl SettingsPanelView {
    fn keys_tr(&self, id: &str, cx: &App) -> SharedString {
        self.i18n.read(cx).get(id).into_owned().into()
    }

    fn keys_tr1(&self, id: &str, arg: impl Into<String>, cx: &App) -> SharedString {
        let mut args = FluentArgs::new();
        args.set("arg1", arg.into());
        self.i18n.read(cx).format(id, &args).into()
    }

    fn key_input(
        &mut self,
        row: &KeyRow,
        entry: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        let field = if entry { "entry" } else { "env" };
        let key = format!("aikey:{field}:{}", row.id);
        let current = if entry {
            &row.names.entry
        } else {
            &row.names.env
        };
        if let Some(existing) = self.inputs.get(&key).cloned() {
            let focused = existing.read(cx).focus_handle(cx).is_focused(window);
            if !focused && existing.read(cx).value().as_ref() != current.as_str() {
                let current = current.clone();
                existing.update(cx, |state, cx| state.set_value(current, window, cx));
            }
            return existing;
        }
        let placeholder = self.keys_tr("project-none", cx);
        let initial = current.clone();
        let state = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(initial)
                .placeholder(placeholder)
        });
        let id = row.id.clone();
        let sub = cx.subscribe_in(
            &state,
            window,
            move |this, state, event: &InputEvent, _window, cx| match event {
                InputEvent::Change => {
                    let typed = state.read(cx).value().to_string();
                    let state = state.clone();
                    let id = id.clone();
                    cx.spawn(async move |this, cx| {
                        cx.background_executor().timer(TYPING_PAUSE).await;
                        let _ = this.update(cx, |this, cx| {
                            if state.read(cx).value().as_ref() == typed {
                                this.apply_key_inputs(&id, cx);
                            }
                        });
                    })
                    .detach();
                }
                InputEvent::Blur | InputEvent::PressEnter { .. } => this.apply_key_inputs(&id, cx),
                _ => {}
            },
        );
        self.input_subscriptions.push(sub);
        self.inputs.insert(key, state.clone());
        state
    }

    fn apply_key_inputs(&mut self, id: &str, cx: &mut Context<Self>) {
        let text = |field: &str| {
            self.inputs
                .get(&format!("aikey:{field}:{id}"))
                .map(|s| s.read(cx).value().to_string())
                .unwrap_or_default()
        };
        let (env, entry) = (text("env"), text("entry"));
        apply_key_name(id, &env, &entry, cx);
        cx.notify();
    }

    fn use_yours(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        for field in ["env", "entry"] {
            if let Some(state) = self.inputs.get(&format!("aikey:{field}:{id}")).cloned() {
                state.update(cx, |s, cx| s.set_value("", window, cx));
            }
        }
        apply_key_name(id, "", "", cx);
        cx.notify();
    }

    fn used_text(&self, row: &KeyRow, cx: &App) -> SharedString {
        match row.used {
            KeyUsed::Environment => self.keys_tr1("project-from", row.from.clone(), cx),
            KeyUsed::File => self.keys_tr("project-from-the-credentials-file", cx),
            KeyUsed::Untrusted => self.keys_tr("project-yours-project-not-trusted", cx),
            KeyUsed::NoFile => self.keys_tr("project-no-credentials-file-uses-yours", cx),
            KeyUsed::NotFound => self.keys_tr("project-not-found-uses-yours", cx),
            KeyUsed::NoKey => self.keys_tr("project-needs-no-key", cx),
            KeyUsed::Yours => self.keys_tr("project-uses-yours", cx),
        }
    }

    /// qt-final `ProjectAiKeysPage`: the Project › AI › Keys table, its bars and the credentials file.
    pub(crate) fn render_project_ai_keys(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let project = window_project(WINDOW, cx)?;
        let providers = cx
            .try_global::<ProjectKeyProviders>()
            .map(|p| (p.0)())
            .unwrap_or_default();
        let state = keys_state(&project, &providers);
        let c = control_colours(cx);
        let roles = active_theme(cx).roles;
        let (warning, success) = (
            colour_to_rgba(roles.warning()),
            colour_to_rgba(roles.success()),
        );
        let font_px = body_text_px(cx);
        let mut column = div().w_full().flex().flex_col().gap(px(10.0));

        if !state.values_found.is_empty() {
            let root = project.root.clone();
            let text = self.keys_tr1(
                "project-project-toml-holds-an-ai-088e0148",
                state.values_found.join(", "),
                cx,
            );
            let icon = themed_icon("notice-warning", 16.0, warning, window, cx)
                .unwrap_or_else(|| div().into_any_element());
            let action = push_button(
                "projectAiKeysMove",
                None,
                self.keys_tr("project-move-to-credentials-file", cx),
                ButtonRole::Normal,
                true,
                window,
                cx,
            )
            .on_click(cx.listener(move |_, _, _, cx| {
                move_keys_to_credentials(&root);
                reload_project(cx);
                cx.notify();
            }))
            .into_any_element();
            column = column.child(inline_bar(icon, text, action, cx));
        }

        if !state.trusted {
            let text = self.keys_tr1("project-isn-t-trusted-so-its", project.name.clone(), cx);
            let icon = themed_icon("untrusted", 16.0, c.text, window, cx)
                .unwrap_or_else(|| div().into_any_element());
            let action = push_button(
                "projectAiKeysTrust",
                Some("trust"),
                self.keys_tr("project-trust-folder", cx),
                ButtonRole::Normal,
                true,
                window,
                cx,
            )
            .on_click(cx.listener(|_, _, window, cx| {
                let _ =
                    CommandRegistry::dispatch_global(TRUST_COMMAND, &Value::Null, Some(window), cx);
                cx.notify();
            }))
            .into_any_element();
            column = column.child(inline_bar(icon, text, action, cx));
        }

        column = column.child(
            div()
                .w_full()
                .text_color(c.muted)
                .child(self.keys_tr("project-a-key-from-this-machine", cx)),
        );

        let heading = |text: SharedString, width: Option<f32>| {
            let cell = div()
                .flex_none()
                .font_weight(FontWeight::BOLD)
                .text_color(c.muted)
                .child(text);
            match width {
                Some(w) => cell.w(px(w)),
                None => cell.flex_1().min_w_0(),
            }
        };
        let mut table = div().w_full().flex().flex_col().gap(px(6.0)).child(
            div()
                .w_full()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(heading(
                    self.keys_tr("project-provider", cx),
                    Some(PROVIDER_WIDTH),
                ))
                .child(heading(
                    self.keys_tr("project-environment-variable", cx),
                    Some(ENV_WIDTH),
                ))
                .child(heading(
                    self.keys_tr("project-credentials-entry", cx),
                    Some(ENTRY_WIDTH),
                ))
                .child(heading(self.keys_tr("project-key-used", cx), None)),
        );
        for row in &state.rows {
            let editable = row.editable();
            let env = self.key_input(row, false, window, cx);
            let entry = self.key_input(row, true, window, cx);
            let field = |input: &Entity<InputState>, width: f32, window: &Window, cx: &App| {
                let focused = input.read(cx).focus_handle(cx).is_focused(window);
                field_frame(focused, editable, cx)
                    .flex_none()
                    .w(px(width))
                    .child(sized_input(input, font_px).disabled(!editable))
            };
            let used_colour = match row.used {
                KeyUsed::Environment | KeyUsed::File => success,
                KeyUsed::NoFile | KeyUsed::NotFound => warning,
                _ => c.muted,
            };
            let named = !row.names.is_empty();
            let id = row.id.clone();
            let use_yours = named.then(|| {
                tool_button(
                    SharedString::from(format!("projectAiKeyUseYours_{}", row.id)),
                    "restore-default",
                    false,
                    window,
                    cx,
                )
                .tooltip(text_tooltip(self.keys_tr("project-use-yours", cx)))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.use_yours(&id, window, cx);
                }))
            });
            let label = if row.known { &row.name } else { &row.id };
            table = table.child(
                div()
                    .id(SharedString::from(format!("projectAiKeyRow_{}", row.id)))
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex_none()
                            .w(px(PROVIDER_WIDTH))
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .text_color(if editable { c.text } else { c.disabled })
                            .child(SharedString::from(label.clone())),
                    )
                    .child(field(&env, ENV_WIDTH, window, cx))
                    .child(field(&entry, ENTRY_WIDTH, window, cx))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap(px(4.0))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .text_ellipsis()
                                    .whitespace_nowrap()
                                    .text_color(used_colour)
                                    .child(self.used_text(row, cx)),
                            )
                            .children(use_yours),
                    ),
            );
        }
        column = column.child(table);

        let file_name = ".hikari/credentials.toml";
        let file_state = if state.credentials_exists {
            self.keys_tr1("project-git-ignores-it", file_name, cx)
        } else {
            self.keys_tr1("project-not-created", file_name, cx)
        };
        let mut file_row = div()
            .w_full()
            .mt(px(6.0))
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(
                div()
                    .flex_none()
                    .w(px(ENTRY_WIDTH))
                    .child(self.keys_tr("project-credentials-file", cx)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .text_color(c.muted)
                    .child(file_state),
            );
        let root = project.root.clone();
        let path = state.credentials_path.clone();
        if state.credentials_exists {
            let open_path = path.clone();
            file_row = file_row
                .child(
                    push_button(
                        "projectCredentialsOpen",
                        None,
                        self.keys_tr("project-open-file", cx),
                        ButtonRole::Normal,
                        true,
                        window,
                        cx,
                    )
                    .on_click(move |_, _, cx| cx.open_with_system(&open_path)),
                )
                .child(
                    push_button(
                        "projectCredentialsReveal",
                        Some("show-in-folder"),
                        self.keys_tr("project-show-in-folder", cx),
                        ButtonRole::Normal,
                        true,
                        window,
                        cx,
                    )
                    .on_click(move |_, _, cx| cx.reveal_path(&path)),
                );
        } else {
            file_row = file_row.child(
                push_button(
                    "projectCredentialsCreate",
                    Some("add"),
                    self.keys_tr("project-create-credentials-file", cx),
                    ButtonRole::Normal,
                    true,
                    window,
                    cx,
                )
                .on_click(cx.listener(move |_, _, _, cx| {
                    create_credentials(&root);
                    reload_project(cx);
                    cx.notify();
                })),
            );
        }
        column = column.child(file_row);
        if !state.credentials_exists {
            column = column.child(
                div()
                    .w_full()
                    .text_color(c.muted)
                    .child(self.keys_tr("project-creates-the-file-and-hikari", cx)),
            );
        }
        Some(column.into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn project_keys_report_qt_final_used_states_and_move_values_out_of_project_toml() {
        let root = std::env::temp_dir().join(format!("hikari-w9-keys-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join(".hikari")).unwrap();
        fs::write(
            root.join(".hikari/project.toml"),
            "version = 1\n\n[ai.keys.openai]\nenv = \"HIKARI_W9_UNSET_KEY\"\n\n\
             [ai.keys.anthropic]\nentry = \"anthropic\"\n\n[ai.keys.gemini]\nkey = \"sk-leak\"\n",
        )
        .unwrap();
        let project = |trusted| OpenProject {
            root: root.clone(),
            name: "keys".to_owned(),
            trusted,
        };
        let providers = [
            ProjectKeyProvider {
                id: "openai".to_owned(),
                name: "OpenAI".to_owned(),
                needs_key: true,
            },
            ProjectKeyProvider {
                id: "local".to_owned(),
                name: String::new(),
                needs_key: false,
            },
        ];
        let used = |state: &KeysState| -> Vec<(String, KeyUsed, bool)> {
            state
                .rows
                .iter()
                .map(|r| (r.id.clone(), r.used, r.editable()))
                .collect()
        };

        let untrusted = keys_state(&project(false), &providers);
        assert_eq!(untrusted.values_found, ["gemini"]);
        assert_eq!(
            used(&untrusted),
            [
                ("openai".to_owned(), KeyUsed::Untrusted, true),
                ("local".to_owned(), KeyUsed::NoKey, false),
                ("anthropic".to_owned(), KeyUsed::Untrusted, false),
            ]
        );
        let trusted = keys_state(&project(true), &providers);
        assert_eq!(trusted.rows[0].used, KeyUsed::NotFound);
        assert_eq!(trusted.rows[2].used, KeyUsed::NoFile);

        assert!(move_keys_to_credentials(&root));
        let moved = keys_state(&project(true), &providers);
        assert!(moved.values_found.is_empty());
        assert!(moved.credentials_exists);
        let gemini = moved.rows.iter().find(|r| r.id == "gemini").unwrap();
        assert_eq!(
            (gemini.used, gemini.from.as_str()),
            (KeyUsed::File, "gemini")
        );
        let ignored = fs::read_to_string(root.join(".hikari/.gitignore")).unwrap();
        assert!(ignored.contains("credentials.toml"));
        assert!(
            !fs::read_to_string(root.join(".hikari/project.toml"))
                .unwrap()
                .contains("sk-leak")
        );
        let _ = fs::remove_dir_all(&root);
    }
}
