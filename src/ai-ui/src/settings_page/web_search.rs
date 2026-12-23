use gpui::{
    App, AppContext as _, Context, Div, Entity, InteractiveElement as _, ParentElement as _, Rgba,
    SharedString, Styled as _, Subscription, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::input::{InputEvent, InputState};
use hikari_ai::providers::search_service_from_id;
use hikari_ai::settings_controller::{ProviderRow, SearchState, search_keys_url};
use hikari_settings::{SettingValue, ids as setting_ids};
use hikari_shell::active_theme;
use hikari_shell::controls::{
    Button, ComboBox, ControlColours, LinkButton, TextField, ToolButton, rgba,
};

use super::AiSettingsPageView;
use super::models::CHOICE_WIDTH;
use super::parts::{
    BOX_RADIUS, NOTE_INSET, Tone, check_note, failure_text, form_row, indented, muted_text, row,
    section, status_dot, tr_arg,
};
use crate::tr_cx;

const SERVICES: [&str; 5] = ["", "brave", "tavily", "exa", "firecrawl"];
const KEY_NOTE_INSET: f32 = 208.0;
const KEY_LINK_INSET: f32 = 206.0;

fn service_name(service: &str, cx: &App) -> SharedString {
    match service {
        "" => tr_cx(cx, "options-none"),
        "brave" => "Brave Search".into(),
        "tavily" => "Tavily".into(),
        "exa" => "Exa".into(),
        "firecrawl" => "Firecrawl".into(),
        other => SharedString::from(other.to_owned()),
    }
}

fn service_choice(service: &str, cx: &App) -> SharedString {
    match service {
        "brave" => tr_cx(cx, "options-brave-search-search-only"),
        _ => service_name(service, cx),
    }
}

fn status_text(search: &SearchState, cx: &App) -> SharedString {
    let with_status = |id| tr_arg(cx, id, &search.http_status.to_string());
    match (search.state.as_str(), search.error.as_str()) {
        ("checking", _) => SharedString::default(),
        ("saving", _) => tr_cx(cx, "options-saving-db7d613f"),
        ("testing", _) => tr_cx(cx, "options-testing"),
        ("ok", _) => tr_cx(cx, "options-connected"),
        ("failed", "rateLimited") => with_status("options-searches-used-up"),
        ("failed", "noProvider") => tr_cx(cx, "options-add-a-provider-to-test"),
        ("failed", "network") => tr_arg(
            cx,
            "options-can-t-reach",
            &service_name(&search.service, cx),
        ),
        ("failed", "server") => with_status("options-search-service-error"),
        ("failed", error) => failure_text(error, search.http_status, "", cx),
        _ => tr_cx(cx, "options-not-tested"),
    }
}

fn status_colour(search: &SearchState, cx: &App) -> Rgba {
    if search.state == "failed" && search.error == "rateLimited" {
        rgba(ControlColours::active(cx).warning)
    } else {
        Tone::of_state(&search.state).colour(cx)
    }
}

/// The key field and what belongs to the search service it is for.
pub(super) struct SearchKeyEntry {
    service: String,
    field: Option<SearchKeyField>,
    shown: bool,
    replacing: bool,
    tested: String,
    saved_keys: usize,
}

struct SearchKeyField {
    text: Entity<InputState>,
    _events: Subscription,
}

impl SearchKeyEntry {
    fn new(service: String, shown: bool, saved_keys: usize) -> Self {
        Self {
            service,
            field: None,
            shown,
            replacing: false,
            tested: String::new(),
            saved_keys,
        }
    }
}

impl AiSettingsPageView {
    /// The name of the search service that gets the web searches, when there is one.
    pub(super) fn search_service_in_use(&self, cx: &App) -> Option<SharedString> {
        let on = self.stored(setting_ids::AI_WEB_SEARCH, cx) == SettingValue::Bool(true);
        let service = &self.search_key.as_ref()?.service;
        (on && !service.is_empty()).then(|| service_name(service, cx))
    }

    /// Empties the key field after a save or another choice of service, and looks up whether the
    /// chosen service has a key.
    pub(super) fn sync_search_service(&mut self, cx: &Context<Self>) {
        if !self.ai_on() {
            self.search_key = None;
            return;
        }
        let SettingValue::Text(service) = self.stored(setting_ids::AI_SEARCH_SERVICE, cx) else {
            return;
        };
        let saved_keys = self.controller.search().saved_keys;
        let entry = self.search_key.as_ref();
        let shown = entry.is_some_and(|entry| entry.shown);
        let same_service = entry.is_some_and(|entry| entry.service == service);
        if same_service && entry.is_some_and(|entry| entry.saved_keys == saved_keys) {
            return;
        }
        self.search_key = Some(SearchKeyEntry::new(service.clone(), shown, saved_keys));
        if !same_service {
            self.controller.check_search_key(&service).in_background();
        }
    }

    fn key_field(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<InputState>> {
        let entry = self.search_key.as_mut()?;
        let masked = !entry.shown;
        let field = entry.field.get_or_insert_with(|| {
            let text = cx.new(|cx| InputState::new(window, cx).masked(masked));
            let events = cx.subscribe(&text, |this, _, event: &InputEvent, cx| match event {
                InputEvent::PressEnter { .. } => this.test_search_key(cx),
                InputEvent::Change => cx.notify(),
                _ => {}
            });
            SearchKeyField {
                text,
                _events: events,
            }
        });
        Some(field.text.clone())
    }

    fn typed_key(&self, cx: &App) -> Option<String> {
        let field = self.search_key.as_ref()?.field.as_ref()?;
        Some(field.text.read(cx).value().to_string())
    }

    fn search_key_saved(&self, search: &SearchState) -> bool {
        search.has_key
            && self
                .search_key
                .as_ref()
                .is_some_and(|entry| entry.service == search.service)
    }

    fn test_search_key(&mut self, cx: &mut Context<Self>) {
        let search = self.controller.search();
        if matches!(search.state.as_str(), "testing" | "saving") {
            return;
        }
        let typed = self.typed_key(cx).unwrap_or_default();
        let saved = self.search_key_saved(&search);
        let Some(entry) = self.search_key.as_mut() else {
            return;
        };
        if saved && !entry.replacing {
            self.controller
                .test_search_key(&entry.service)
                .in_background();
        } else if !typed.trim().is_empty() {
            entry.tested.clone_from(&typed);
            self.controller
                .save_search_key(&entry.service, &typed)
                .in_background();
        }
    }

    fn toggle_search_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(entry) = self.search_key.as_mut() else {
            return;
        };
        entry.shown = !entry.shown;
        let masked = !entry.shown;
        if let Some(field) = &entry.field {
            field
                .text
                .update(cx, |text, cx| text.set_masked(masked, window, cx));
        }
        cx.notify();
    }

    fn ask_remove_search_key(&mut self, service: String, cx: &mut Context<Self>) {
        let controller = self.controller.clone();
        self.ask_first(
            tr_cx(cx, "options-remove-key"),
            tr_arg(cx, "options-remove-the-key", &service_name(&service, cx)),
            tr_cx(cx, "options-it-is-deleted-from-the"),
            tr_cx(cx, "options-remove"),
            move || controller.remove_search_key(&service).in_background(),
            cx,
        );
    }

    pub(super) fn web_search_section(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let on = self.stored(setting_ids::AI_WEB_SEARCH, cx) == SettingValue::Bool(true);
        let service = self
            .search_key
            .as_ref()
            .map(|entry| entry.service.clone())
            .unwrap_or_default();
        let search = self.controller.search();
        let mut rows = div()
            .child(self.setting_check(
                setting_ids::AI_WEB_SEARCH,
                "options-let-ai-search-the-web",
                cx,
            ))
            .child(check_note(tr_cx(cx, "options-the-agent-can-look-up"), cx));
        let providers = self.controller.providers();
        if on && !providers.is_empty() {
            rows = rows.child(self.search_providers(&providers, &search, &service, cx));
        }
        if on
            && providers
                .iter()
                .any(|provider| provider.preset == "gemini" && provider.searches_on_its_own)
        {
            rows = rows.child(muted_text(
                NOTE_INSET,
                tr_cx(cx, "options-gemini-answers-that-searched-show"),
                cx,
            ));
        }
        rows = rows
            .child(self.service_row(&service, on, cx))
            .child(key_note(
                tr_cx(
                    cx,
                    if service == "brave" {
                        "options-brave-search-only-searches-providers"
                    } else {
                        "options-for-providers-without-their-own"
                    },
                ),
                cx,
            ));
        if on && !service.is_empty() && search.state != "checking" {
            rows = self.search_key_rows(rows, service, &search, window, cx);
        }
        section(tr_cx(cx, "options-web-search"), true, None, rows, cx)
    }

    fn search_providers(
        &self,
        providers: &[ProviderRow],
        search: &SearchState,
        service: &str,
        cx: &Context<Self>,
    ) -> Div {
        let c = ControlColours::active(cx);
        let saved = self.search_key_saved(search);
        let list = providers.iter().map(|provider| {
            let how = match (provider.searches_on_its_own, provider.preset.as_str()) {
                (true, "gemini") => tr_cx(cx, "options-google-search-and-reads-pages"),
                (true, _) => tr_cx(cx, "options-its-own-search-and-reads"),
                (false, _) if saved => service_name(service, cx),
                (false, _) => tr_cx(cx, "options-needs-a-search-service"),
            };
            let colour = if provider.searches_on_its_own || saved {
                active_theme(cx).roles.success()
            } else {
                c.warning
            };
            row(cx)
                .p(px(6.0))
                .pl(px(10.0))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(SharedString::from(provider.name.clone())),
                )
                .child(div().flex_shrink_0().text_color(rgba(colour)).child(how))
        });
        indented(NOTE_INSET, cx).child(
            div()
                .id("aiSearchProviders")
                .flex()
                .flex_col()
                .w_full()
                .border_1()
                .border_color(rgba(c.line))
                .rounded(px(BOX_RADIUS))
                .children(list),
        )
    }

    fn service_row(
        &self,
        service: &str,
        on: bool,
        cx: &mut Context<Self>,
    ) -> impl gpui::IntoElement {
        let label = tr_cx(cx, "options-search-service");
        let names = SERVICES
            .into_iter()
            .map(|service| service_choice(service, cx))
            .collect();
        let current = SERVICES.into_iter().position(|known| known == service);
        let this = cx.entity().downgrade();
        let choice = ComboBox::new("setting_ai.searchService", names, current.or(Some(0)))
            .aria_label(label.clone())
            .disabled(!on)
            .on_select(move |index, _, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.put(setting_ids::AI_SEARCH_SERVICE, SERVICES[index], cx);
                });
            });
        form_row(
            "aiSearchServiceRow",
            label,
            div().w_full().max_w(px(CHOICE_WIDTH)).child(choice),
            cx,
        )
    }

    fn search_key_rows(
        &mut self,
        rows: Div,
        service: String,
        search: &SearchState,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let name = service_name(&service, cx);
        let saved = self.search_key_saved(search);
        let replacing = self.search_key.as_ref().is_some_and(|key| key.replacing);
        let typing = !saved || replacing;
        let field = typing.then(|| self.key_field(window, cx)).flatten();
        let label = tr_arg(cx, "options-key", &name);
        let controls = self.search_key_controls(field, &label, &service, search, cx);
        let note = match (search.state.as_str(), search.error.as_str()) {
            _ if typing => "options-saved-in-the-keychain-hikarisub",
            ("failed", "unauthorized") => "options-refused-the-key-paste-a",
            ("failed", "rateLimited") => "options-your-plan-has-no-searches",
            _ => "options-the-key-is-in-the",
        };
        let rows = rows
            .child(form_row("aiSearchKeyRow", label, controls, cx))
            .child(key_note(tr_arg(cx, note, &name), cx));
        let Some(id) = search_service_from_id(&service).filter(|_| typing) else {
            return rows;
        };
        rows.child(
            indented(KEY_LINK_INSET, cx).child(
                row(cx).child(
                    LinkButton::new("aiSearchKeys", tr_arg(cx, "options-get-a-key", &name))
                        .icon("open-link")
                        .on_click(move |_, _, cx| cx.open_url(search_keys_url(id))),
                ),
            ),
        )
    }

    fn search_key_controls(
        &self,
        field: Option<Entity<InputState>>,
        label: &SharedString,
        service: &str,
        search: &SearchState,
        cx: &mut Context<Self>,
    ) -> Div {
        let typing = field.is_some();
        let typed = self.typed_key(cx).unwrap_or_default();
        let entry = self.search_key.as_ref();
        let status = if search.service == service {
            status_text(search, cx)
        } else {
            SharedString::default()
        };
        let busy = matches!(search.state.as_str(), "testing" | "saving");
        let mut controls = row(cx);
        if let Some(field) = field {
            let (icon, tip) = if entry.is_some_and(|entry| entry.shown) {
                ("hide", "options-hide-key")
            } else {
                ("show", "options-show-key")
            };
            controls = controls
                .child(
                    div()
                        .on_action(|_: &gpui_component::input::Enter, _, _| {})
                        .flex_1()
                        .min_w_0()
                        .child(TextField::new("aiSearchKey", &field).aria_label(label.clone())),
                )
                .child(
                    ToolButton::new("aiSearchShowKey", icon, tr_cx(cx, tip))
                        .checked(icon == "hide")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.toggle_search_key(window, cx);
                        })),
                );
        }
        if !status.is_empty() {
            controls = controls
                .child(status_dot(Tone::of_state(&search.state), cx))
                .child(
                    div()
                        .id("aiSearchStatus")
                        .min_w_0()
                        .truncate()
                        .when(!typing, |status| status.flex_1())
                        .text_color(status_colour(search, cx))
                        .child(status),
                );
        }
        controls = controls.child(
            Button::new("aiSearchTest", tr_cx(cx, "options-test-connection"))
                .icon("test-connection")
                .disabled(busy || (typing && typed.trim().is_empty()))
                .on_click(cx.listener(|this, _, _, cx| this.test_search_key(cx))),
        );
        let refused_as_typed = entry.is_some_and(|entry| entry.tested == typed);
        if typing && search.service == service && search.can_add_anyway && refused_as_typed {
            let controller = self.controller.clone();
            let service = service.to_owned();
            controls = controls.child(
                Button::new("aiSearchAddAnyway", tr_cx(cx, "options-add-anyway")).on_click(
                    move |_, _, _| {
                        controller
                            .add_search_key_anyway(&service, &typed)
                            .in_background();
                    },
                ),
            );
        }
        if typing {
            return controls;
        }
        if search.error == "unauthorized" {
            controls = controls.child(
                Button::new("aiSearchReplaceKey", tr_cx(cx, "options-replace-key")).on_click(
                    cx.listener(|this, _, _, cx| {
                        if let Some(entry) = this.search_key.as_mut() {
                            entry.replacing = true;
                        }
                        cx.notify();
                    }),
                ),
            );
        }
        let service = service.to_owned();
        controls.child(
            Button::new("aiSearchRemoveKey", tr_cx(cx, "options-remove-key")).on_click(
                cx.listener(move |this, _, _, cx| {
                    this.ask_remove_search_key(service.clone(), cx);
                }),
            ),
        )
    }
}

fn key_note(text: SharedString, cx: &App) -> Div {
    muted_text(KEY_NOTE_INSET, text, cx).mt(px(-2.0))
}
