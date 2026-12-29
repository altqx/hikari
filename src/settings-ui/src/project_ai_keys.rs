use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui::{
    AnyElement, App, AppContext as _, Context, Div, ElementId, Entity, FontWeight, Global,
    IntoElement as _, ParentElement as _, SharedString, Styled as _, Subscription, Window, div, px,
};
use gpui_component::input::{InputEvent, InputState};
use hikari_i18n::FluentArgs;
use hikari_settings::WindowId;
use hikari_shell::controls::{
    Button, ControlColours, TextField, ToolButton, icon_element, label_height, rgba,
};
use hikari_shell::{
    CommandRegistry, I18nHandle, LocaleDirectionExt as _, OpenProject, ToastHandle, ToastLevel,
    active_theme, load_project_tier, program_direction, tell_unreadable_settings, window_project,
};
use hikari_workspace::project_credentials::ProjectCredentials;
use hikari_workspace::project_file::ProjectFile;
use hikari_workspace::project_keys::{KeyName, KeySource, resolve_project_key};
use serde_json::{Value, json};

use crate::panel::SettingsPanelView;
use crate::qt_page::{RowInput, SaveTyped};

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
        rows,
        values_found: names.values_found,
        credentials_exists: exists,
        credentials_path: credentials.path(),
    }
}

/// The Keys table as last read from the project's files.
pub(crate) struct ProjectKeysPage {
    project: OpenProject,
    providers: Vec<ProjectKeyProvider>,
    state: Arc<KeysState>,
    _reread_on_activation: Subscription,
}

#[derive(Clone, Copy)]
enum Field {
    Env,
    Entry,
}

impl Field {
    fn key(self, provider: &str) -> String {
        match self {
            Self::Env => format!("aikey:env:{provider}"),
            Self::Entry => format!("aikey:entry:{provider}"),
        }
    }

    fn stored(self, row: &KeyRow) -> &str {
        match self {
            Self::Env => &row.names.env,
            Self::Entry => &row.names.entry,
        }
    }
}

/// Returns whether `project.toml` changed.
fn apply_key_name(window: WindowId, id: &str, env: &str, entry: &str, cx: &mut App) -> bool {
    let Some(project) = window_project(window, cx) else {
        return false;
    };
    let mut file = ProjectFile::open(&project.root);
    let name = KeyName {
        env: env.trim().to_owned(),
        entry: entry.trim().to_owned(),
    };
    let current = file.ai_key_names().by_provider.remove(id);
    if current.unwrap_or_default() == name {
        return false;
    }
    let is_written = file.set_ai_key_name(id, &name);
    if !is_written {
        tell_unreadable_settings(&file, cx);
    }
    is_written
}

fn reload_project(window: WindowId, cx: &mut App) {
    let args = json!({ "window": window.0 });
    if CommandRegistry::dispatch_global(RELOAD_COMMAND, &args, None, cx).is_err() {
        load_project_tier(window, cx);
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
    if credentials.keys().1.is_some() {
        return false;
    }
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

fn tell_credentials_not_written(root: &Path, cx: &mut App) {
    let Some(toasts) = cx.try_global::<ToastHandle>().map(|h| h.0.clone()) else {
        return;
    };
    let Some(i18n) = cx.try_global::<I18nHandle>().map(|h| h.0.clone()) else {
        return;
    };
    let mut args = FluentArgs::new();
    let path = ProjectCredentials::new(root).path();
    args.set("arg1", path.display().to_string());
    let text = i18n.read(cx).format("project-keys-not-written", &args);
    toasts.update(cx, |host, cx| {
        host.push(ToastLevel::Warning, text, None, cx);
    });
}

fn inline_bar(
    icon: &str,
    colour: hikari_theme::Colour,
    text: SharedString,
    action: Button,
    window: &Window,
    cx: &App,
) -> Div {
    let c = ControlColours::active(cx);
    div()
        .w_full()
        .py(px(8.0))
        .px(px(12.0))
        .rounded(px(6.0))
        .flex()
        .flex_row_for(program_direction(cx))
        .items_center()
        .gap(px(8.0))
        .bg(rgba(c.raised))
        .border_1()
        .border_color(rgba(c.line))
        .children(icon_element(icon, 16.0, colour, false, window, cx))
        .child(div().flex_1().min_w_0().child(text))
        .child(action)
}

fn elided(text: impl Into<SharedString>) -> Div {
    div()
        .min_w_0()
        .overflow_hidden()
        .text_ellipsis()
        .whitespace_nowrap()
        .child(text.into())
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

    fn keys_page(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<(OpenProject, Arc<KeysState>)> {
        let project = window_project(self.shell_window, cx)?;
        let providers = cx
            .try_global::<ProjectKeyProviders>()
            .map(|p| (p.0)())
            .unwrap_or_default();
        if let Some(page) = &self.project_keys
            && page.project == project
            && page.providers == providers
        {
            return Some((project, Arc::clone(&page.state)));
        }
        let state = Arc::new(keys_state(&project, &providers));
        self.project_keys = Some(ProjectKeysPage {
            project: project.clone(),
            providers,
            state: Arc::clone(&state),
            _reread_on_activation: cx.observe_window_activation(window, |this, _, cx| {
                this.project_keys = None;
                cx.notify();
            }),
        });
        Some((project, state))
    }

    fn reload_keys(&mut self, cx: &mut Context<Self>) {
        reload_project(self.shell_window, cx);
        self.project_keys = None;
        cx.notify();
    }

    fn key_input(
        &mut self,
        row: &KeyRow,
        field: Field,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        let key = field.key(&row.id);
        let stored = field.stored(row);
        let placeholder = self.keys_tr("project-none", cx);
        if let Some(existing) =
            self.row_input_with_placeholder(&key, stored, &placeholder, window, cx)
        {
            return existing;
        }
        let state = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(stored.to_owned())
                .placeholder(placeholder)
        });
        let id = row.id.clone();
        let sub = cx.subscribe_in(
            &state,
            window,
            move |this, state, event: &InputEvent, _window, cx| match event {
                InputEvent::Change => {
                    let typed = state.read(cx).value();
                    let state = state.clone();
                    let id = id.clone();
                    cx.spawn(async move |this, cx| {
                        cx.background_executor().timer(TYPING_PAUSE).await;
                        let _ = this.update(cx, |this, cx| {
                            if state.read(cx).value() == typed {
                                this.apply_typed_names(&id, cx);
                            }
                        });
                    })
                    .detach();
                }
                InputEvent::Blur | InputEvent::PressEnter { .. } => {
                    this.apply_typed_names(&id, cx);
                }
                _ => {}
            },
        );
        self.input_subscriptions.push(sub);
        let id = row.id.clone();
        let save: SaveTyped = Rc::new(move |this, _, cx| this.apply_typed_names(&id, cx));
        self.inputs.insert(key, RowInput::new(&state, stored, save));
        state
    }

    fn apply_typed_names(&mut self, id: &str, cx: &mut Context<Self>) {
        let typed = |field: Field| {
            self.inputs
                .get(&field.key(id))
                .map(|input| input.typed(cx).to_string())
        };
        let (Some(env), Some(entry)) = (typed(Field::Env), typed(Field::Entry)) else {
            return;
        };
        self.apply_names(id, &env, &entry, cx);
    }

    fn apply_names(&mut self, id: &str, env: &str, entry: &str, cx: &mut Context<Self>) {
        if apply_key_name(self.shell_window, id, env, entry, cx) {
            self.reload_keys(cx);
        }
    }

    fn use_yours(&mut self, id: &str, cx: &mut Context<Self>) {
        for field in [Field::Env, Field::Entry] {
            self.show_stored_value(&field.key(id));
        }
        self.apply_names(id, "", "", cx);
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
        let (project, state) = self.keys_page(window, cx)?;
        let c = ControlColours::active(cx);
        let mut column = div().w_full().flex().flex_col().gap(px(10.0));

        if !state.values_found.is_empty() {
            let text = self.keys_tr1(
                "project-project-toml-holds-an-ai-088e0148",
                state.values_found.join(", "),
                cx,
            );
            let root = project.root.clone();
            let action = Button::new(
                "projectAiKeysMove",
                self.keys_tr("project-move-to-credentials-file", cx),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                if !move_keys_to_credentials(&root) {
                    tell_credentials_not_written(&root, cx);
                }
                this.reload_keys(cx);
            }));
            column = column.child(inline_bar(
                "notice-warning",
                c.warning,
                text,
                action,
                window,
                cx,
            ));
        }

        if !project.trusted {
            let text = self.keys_tr1("project-isn-t-trusted-so-its", project.name.clone(), cx);
            let action = Button::new(
                "projectAiKeysTrust",
                self.keys_tr("project-trust-folder-ask", cx),
            )
            .icon("trust")
            .on_click(cx.listener(|_, _, window, cx| {
                let _ =
                    CommandRegistry::dispatch_global(TRUST_COMMAND, &Value::Null, Some(window), cx);
                cx.notify();
            }));
            column = column.child(inline_bar("untrusted", c.text, text, action, window, cx));
        }

        Some(
            column
                .child(
                    div()
                        .w_full()
                        .text_color(rgba(c.muted))
                        .child(self.keys_tr("project-a-key-from-this-machine", cx)),
                )
                .child(self.render_keys_table(&state, window, cx))
                .children(self.render_credentials_file(&project.root, &state, cx))
                .into_any_element(),
        )
    }

    fn render_keys_table(
        &mut self,
        state: &KeysState,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let c = ControlColours::active(cx);
        let line = px(label_height(window, cx));
        let heading = |id: &str, cx: &App| {
            div()
                .line_height(line)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgba(c.muted))
                .child(self.keys_tr(id, cx))
        };
        let dir = program_direction(cx);
        let columns = || {
            div()
                .w_full()
                .flex()
                .flex_row_for(dir)
                .items_center()
                .gap(px(8.0))
        };
        let mut table = div().w_full().flex().flex_col().gap(px(6.0)).child(
            columns()
                .child(
                    heading("project-provider", cx)
                        .flex_none()
                        .w(px(PROVIDER_WIDTH)),
                )
                .child(
                    heading("project-environment-variable", cx)
                        .flex_none()
                        .w(px(ENV_WIDTH)),
                )
                .child(
                    heading("project-credentials-entry", cx)
                        .flex_none()
                        .w(px(ENTRY_WIDTH)),
                )
                .child(heading("project-key-used", cx).flex_1().min_w_0()),
        );
        for row in &state.rows {
            let editable = row.editable();
            let env = self.key_input(row, Field::Env, window, cx);
            let entry = self.key_input(row, Field::Entry, window, cx);
            let used_colour = match row.used {
                KeyUsed::Environment | KeyUsed::File => active_theme(cx).roles.success(),
                KeyUsed::NoFile | KeyUsed::NotFound => c.warning,
                _ => c.muted,
            };
            let use_yours = (!row.names.is_empty()).then(|| {
                let id = row.id.clone();
                ToolButton::new(
                    ElementId::Name(format!("projectAiKeyUseYours_{}", row.id).into()),
                    "restore-default",
                    self.keys_tr("project-use-yours", cx),
                )
                .on_click(cx.listener(move |this, _, _, cx| this.use_yours(&id, cx)))
            });
            let label = if row.known { &row.name } else { &row.id };
            table = table.child(
                columns()
                    .child(
                        elided(label.clone())
                            .flex_none()
                            .w(px(PROVIDER_WIDTH))
                            .text_color(rgba(if editable { c.text } else { c.disabled })),
                    )
                    .child(
                        div().flex_none().w(px(ENV_WIDTH)).child(
                            TextField::new(
                                ElementId::Name(format!("projectAiKeyEnv_{}", row.id).into()),
                                &env,
                            )
                            .aria_label(self.keys_tr1(
                                "project-environment-variable-for",
                                label.clone(),
                                cx,
                            ))
                            .disabled(!editable),
                        ),
                    )
                    .child(
                        div().flex_none().w(px(ENTRY_WIDTH)).child(
                            TextField::new(
                                ElementId::Name(format!("projectAiKeyEntry_{}", row.id).into()),
                                &entry,
                            )
                            .aria_label(self.keys_tr1(
                                "project-credentials-entry-for",
                                label.clone(),
                                cx,
                            ))
                            .disabled(!editable),
                        ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_row_for(dir)
                            .items_center()
                            .gap(px(4.0))
                            .child(
                                elided(self.used_text(row, cx))
                                    .flex_1()
                                    .text_color(rgba(used_colour)),
                            )
                            .children(use_yours),
                    ),
            );
        }
        table
    }

    fn render_credentials_file(
        &self,
        root: &Path,
        state: &KeysState,
        cx: &mut Context<Self>,
    ) -> Vec<Div> {
        let c = ControlColours::active(cx);
        let exists = state.credentials_exists;
        let status = if exists {
            "project-git-ignores-it"
        } else {
            "project-not-created"
        };
        let row = div()
            .w_full()
            .mt(px(6.0))
            .flex()
            .flex_row_for(program_direction(cx))
            .items_center()
            .gap(px(8.0))
            .child(
                div()
                    .flex_none()
                    .w(px(ENTRY_WIDTH))
                    .child(self.keys_tr("project-credentials-file", cx)),
            )
            .child(
                elided(self.keys_tr1(status, ".hikari/credentials.toml", cx))
                    .flex_1()
                    .text_color(rgba(c.muted)),
            );
        if exists {
            let (open, reveal) = (
                state.credentials_path.clone(),
                state.credentials_path.clone(),
            );
            return vec![
                row.child(
                    Button::new(
                        "projectCredentialsOpen",
                        self.keys_tr("project-open-file", cx),
                    )
                    .on_click(move |_, _, cx| cx.open_with_system(&open)),
                )
                .child(
                    Button::new(
                        "projectCredentialsReveal",
                        self.keys_tr("project-show-in-folder", cx),
                    )
                    .icon("show-in-folder")
                    .on_click(move |_, _, cx| cx.reveal_path(&reveal)),
                ),
            ];
        }
        let root = root.to_path_buf();
        let ids: Vec<String> = state.rows.iter().map(|row| row.id.clone()).collect();
        vec![
            row.child(
                Button::new(
                    "projectCredentialsCreate",
                    self.keys_tr("project-create-credentials-file", cx),
                )
                .icon("add")
                .on_click(cx.listener(move |this, _, _, cx| {
                    for id in &ids {
                        this.apply_typed_names(id, cx);
                    }
                    if !create_credentials(&root) {
                        tell_credentials_not_written(&root, cx);
                    }
                    this.reload_keys(cx);
                })),
            ),
            div()
                .w_full()
                .text_color(rgba(c.muted))
                .child(self.keys_tr("project-creates-the-file-and-hikari", cx)),
        ]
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

        let credentials = root.join(".hikari/credentials.toml");
        fs::write(&credentials, "version = 1\n[keys\n").unwrap();
        assert!(!move_keys_to_credentials(&root));
        assert_eq!(
            keys_state(&project(true), &providers).values_found,
            ["gemini"]
        );
        fs::remove_file(&credentials).unwrap();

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
