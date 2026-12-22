use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;

use gpui::{
    AnyWindowHandle, App, AppContext as _, Context, Entity, Global, IntoElement,
    ParentElement as _, Render, WeakEntity, Window, div,
};
use hikari_plugin_protocol::rpc::PluginRpcError;
use hikari_plugin_protocol::wire::ServiceReply;
use hikari_plugin_runtime::popups::{
    self, Popup, PopupController, PopupKind, PopupOutcome, Severity,
};
use hikari_settings::WindowId;
use hikari_shell::controls::{
    InputBox, InputBoxEvent, InputBoxOptions, QuickPick, QuickPickEvent, QuickPickOptions,
    QuickPlace,
};
use hikari_shell::{
    I18nEntity, I18nHandle, MessageBoxEvent, MessageBoxSpec, MessageBoxView, NoticeSeverity,
    command_window,
};
use hikari_theme::plugin_icon_role;
use hikari_workspace::quick_pick::{
    QuickPickButton, QuickPickItem, QuickPickItemKind, QuickPickMatchField, QuickPickModel,
};
use serde_json::{Value, json};

use crate::files::folder_question_answered;
use crate::processes::{PluginCall, answer_plugin, deliver_to_plugin, plugin_answers_user};
use crate::runtime::PluginRuntimeGlobal;

/// The gap between the title bar and the pick, as in qt-final.
const HANG_GAP: f32 = 8.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PopupVerb {
    Ask,
    Open,
    Update,
    Close,
}

/// The quick pick or input box service that `operation` names.
pub(crate) fn popup_operation(operation: &str) -> Option<(PopupKind, PopupVerb)> {
    let (kind, verb) = operation.split_once('.')?;
    let kind = match kind {
        "quick_pick" => PopupKind::QuickPick,
        "input_box" => PopupKind::InputBox,
        _ => return None,
    };
    let verb = match verb {
        "ask" => PopupVerb::Ask,
        "open" => PopupVerb::Open,
        "update" => PopupVerb::Update,
        "close" => PopupVerb::Close,
        _ => return None,
    };
    Some((kind, verb))
}

#[derive(Default)]
struct PluginPopups {
    hosts: HashMap<WindowId, (AnyWindowHandle, WeakEntity<PluginQuickInput>)>,
    asked: Option<(String, PluginCall)>,
}

impl Global for PluginPopups {}

/// What an `update` named, so that the rest keeps what the user did to it.
#[derive(Clone, Copy, Debug, Default)]
struct Named {
    value: bool,
    active: bool,
    items: bool,
}

impl Named {
    fn of(params: &Value) -> Self {
        let names = |key: &str| params.get(key).is_some();
        Self {
            value: names("value"),
            active: names("active"),
            items: names("items"),
        }
    }
}

fn with_popups<R>(cx: &App, f: impl FnOnce(&mut PopupController) -> R) -> Option<R> {
    let rt = cx.try_global::<PluginRuntimeGlobal>()?;
    Some(rt.with_state_mut(|st, _| f(&mut st.popups)))
}

/// Serves a quick pick or input box call; `None` when the user's answer comes later.
pub(crate) fn serve_popup(
    call: &PluginCall,
    kind: PopupKind,
    verb: PopupVerb,
    params: &Value,
    cx: &mut App,
) -> Option<ServiceReply> {
    let plugin = call.plugin();
    let answers_user = plugin_answers_user(plugin, cx);
    let done = with_popups(cx, |popups| match verb {
        PopupVerb::Ask => popups.open(plugin, kind, false, params, answers_user),
        PopupVerb::Open => popups.open(plugin, kind, true, params, answers_user),
        PopupVerb::Update => popups.update(plugin, kind, params).map(|_| String::new()),
        PopupVerb::Close => popups.close(plugin, kind, params).map(|_| String::new()),
    });
    let id = match done {
        Some(Ok(id)) => id,
        Some(Err(error)) => return Some(ServiceReply::refused(error)),
        None => {
            let error = PluginRpcError::refused("unavailable", "Plugin is not running.");
            return Some(ServiceReply::refused(error));
        }
    };
    settle(cx);
    let id = match verb {
        PopupVerb::Ask => {
            cx.default_global::<PluginPopups>().asked = Some((id, call.clone()));
            show_opened(cx);
            return None;
        }
        PopupVerb::Open => {
            show_opened(cx);
            json!(id)
        }
        PopupVerb::Update => {
            refresh(Named::of(params), cx);
            params[kind.key()].clone()
        }
        PopupVerb::Close => {
            refresh(Named::default(), cx);
            params[kind.key()].clone()
        }
    };
    Some(ServiceReply::value(&json!({ kind.key(): id })))
}

/// Tells the plugins what became of their popups.
fn settle(cx: &mut App) {
    for outcome in with_popups(cx, PopupController::take_outcomes).unwrap_or_default() {
        match outcome {
            PopupOutcome::Event {
                plugin,
                name,
                data,
                coalesce,
            } => {
                deliver_to_plugin(&plugin, name, data, coalesce, cx);
            }
            PopupOutcome::Answer { popup, result } => {
                let asked = &mut cx.default_global::<PluginPopups>().asked;
                if let Some((_, call)) = asked.take_if(|(id, _)| *id == popup) {
                    answer_plugin(&call, &ServiceReply::value(&result), cx);
                }
            }
        }
    }
}

/// Closes what `plugin` has open, because it stopped.
pub(crate) fn forget_popups(plugin: &str, cx: &mut App) {
    let popups = cx.default_global::<PluginPopups>();
    popups.asked.take_if(|(_, call)| call.plugin() == plugin);
    with_popups(cx, |popups| {
        popups.close_of(plugin);
        popups.take_outcomes();
    });
    refresh(Named::default(), cx);
}

fn hosts(cx: &App) -> Vec<(AnyWindowHandle, Entity<PluginQuickInput>)> {
    let Some(popups) = cx.try_global::<PluginPopups>() else {
        return Vec::new();
    };
    let hosts = popups.hosts.values();
    hosts
        .filter_map(|(window, host)| Some((*window, host.upgrade()?)))
        .collect()
}

fn active_host(cx: &mut App) -> Option<(AnyWindowHandle, Entity<PluginQuickInput>)> {
    let active = command_window(None, cx)?;
    let (window, host) = cx.try_global::<PluginPopups>()?.hosts.get(&active)?;
    Some((*window, host.upgrade()?))
}

/// The main window that plugins' questions open over.
pub(crate) fn main_window(cx: &mut App) -> Option<AnyWindowHandle> {
    active_host(cx).map(|(window, _)| window)
}

/// Asks over the window the user works in; false when there is none.
pub(crate) fn ask_in_main_window(id: u64, spec: MessageBoxSpec, cx: &mut App) -> bool {
    let Some((_, host)) = active_host(cx) else {
        return false;
    };
    host.update(cx, |host, cx| {
        host.asking = Some(id);
        host.question
            .update(cx, |question, cx| question.ask(spec, None, cx));
        cx.notify();
    });
    true
}

/// Takes the question `id` off the screen unanswered.
pub(crate) fn withdraw_question(id: u64, cx: &mut App) {
    for (_, host) in hosts(cx) {
        host.update(cx, |host, cx| {
            if host.asking.take_if(|asking| *asking == id).is_some() {
                host.question
                    .update(cx, |question, cx| question.press_escape(cx));
            }
        });
    }
}

fn show_opened(cx: &mut App) {
    cx.defer(|cx| {
        let Some(popup) = shown(cx) else {
            return;
        };
        let host = active_host(cx);
        let opened = host.is_some_and(|(window, host)| {
            window
                .update(cx, |_, window, cx| {
                    host.update(cx, |host, cx| host.show(&popup, window, cx));
                })
                .is_ok()
        });
        if !opened {
            with_popups(cx, PopupController::dismiss);
            settle(cx);
        }
        refresh(Named::default(), cx);
    });
}

fn refresh(named: Named, cx: &mut App) {
    cx.defer(move |cx| {
        for (window, host) in hosts(cx) {
            let _ = window.update(cx, |_, window, cx| {
                host.update(cx, |host, cx| host.refresh(named, window, cx));
            });
        }
    });
}

fn shown(cx: &App) -> Option<Popup> {
    with_popups(cx, |popups| popups.shown().cloned()).flatten()
}

fn step_text(popup: &Popup) -> String {
    let step = popup.step.map(|(at, of)| format!("{at} / {of}"));
    step.unwrap_or_default()
}

fn plugin_name(plugin: &str, cx: &App) -> String {
    let name = cx
        .try_global::<PluginRuntimeGlobal>()
        .and_then(|rt| rt.with_state(|st| st.plugins.get(plugin).map(|known| known.name.clone())));
    name.unwrap_or_else(|| plugin.to_owned())
}

fn buttons(plugin: &str, buttons: &[popups::QuickPickButton]) -> Vec<QuickPickButton> {
    let shown = buttons.iter().map(|button| QuickPickButton {
        id: button.id.clone(),
        icon: plugin_icon_role(plugin, &button.icon),
        tooltip: button.tooltip.clone(),
    });
    shown.collect()
}

fn item(plugin: &str, item: &popups::QuickPickItem) -> QuickPickItem {
    QuickPickItem {
        kind: if item.is_separator() {
            QuickPickItemKind::Separator
        } else {
            QuickPickItemKind::Item
        },
        id: item.id.clone(),
        label: item.label.clone(),
        description: item.description.clone(),
        detail: item.detail.clone(),
        icon: if item.icon.is_empty() {
            String::new()
        } else {
            plugin_icon_role(plugin, &item.icon)
        },
        picked: item.picked,
        always_show: item.always_show,
        disabled: item.disabled.clone().unwrap_or_default(),
        buttons: buttons(plugin, &item.buttons),
        ..QuickPickItem::default()
    }
}

fn set_list(model: &mut QuickPickModel, popup: &Popup) {
    model.set_many(popup.many);
    model.set_keep_order(popup.keep_order);
    model.set_filtering(popup.filtering);
    let fields = popup.match_on.iter().map(|field| match field.as_str() {
        "detail" => QuickPickMatchField::Detail,
        _ => QuickPickMatchField::Description,
    });
    model.set_match_on(fields.collect());
}

fn set_items(model: &mut QuickPickModel, popup: &Popup) {
    let items = popup.items.iter().map(|known| item(&popup.plugin, known));
    model.set_items(items.collect());
}

fn utf8_range(text: &str, utf16: (usize, usize)) -> Range<usize> {
    let byte_at = |units: usize| {
        let mut before = 0;
        let found = text.char_indices().find(|(_, c)| {
            let here = before;
            before += c.len_utf16();
            here >= units
        });
        found.map_or(text.len(), |(byte, _)| byte)
    };
    byte_at(utf16.0)..byte_at(utf16.1)
}

type TitleBarEnd = Rc<dyn Fn(&Window, &App) -> f32>;

/// Shows the quick picks and input boxes of plugins in one main window.
pub struct PluginQuickInput {
    pick: Entity<QuickPick>,
    input: Entity<InputBox>,
    showing: Option<String>,
    pub(crate) question: Entity<MessageBoxView>,
    asking: Option<u64>,
    top: TitleBarEnd,
}

impl PluginQuickInput {
    /// `top` is where the window's title bar ends.
    pub fn new(
        shell: WindowId,
        top: impl Fn(&Window, &App) -> f32 + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let pick = cx.new(|cx| QuickPick::new(window, cx));
        let input = cx.new(|cx| InputBox::new(window, cx));
        cx.subscribe(&pick, |host, _, event, cx| host.on_pick(event, cx))
            .detach();
        cx.subscribe(&input, |host, _, event, cx| host.on_input(event, cx))
            .detach();
        let i18n = cx
            .try_global::<I18nHandle>()
            .map(|handle| handle.0.clone())
            .unwrap_or_else(|| cx.new(|_| I18nEntity::bundled()));
        let question = cx.new(|cx| MessageBoxView::new(i18n, cx));
        cx.subscribe(
            &question,
            |host, _, MessageBoxEvent::Finished(outcome), cx| {
                if let Some(id) = host.asking.take() {
                    let outcome = outcome.clone();
                    cx.defer(move |cx| {
                        let remember = outcome.dont_ask_again;
                        folder_question_answered(id, &outcome.choice_id, remember, cx);
                    });
                }
            },
        )
        .detach();
        cx.on_release(|host, cx| {
            if let Some(id) = host.showing.take() {
                cx.defer(move |cx| tell(&id, PopupController::dismiss, cx));
            }
            if let Some(id) = host.asking.take() {
                cx.defer(move |cx| folder_question_answered(id, "", false, cx));
            }
        })
        .detach();
        let this = (window.window_handle(), cx.entity().downgrade());
        let hosts = &mut cx.default_global::<PluginPopups>().hosts;
        hosts.retain(|_, (_, host)| host.upgrade().is_some());
        hosts.insert(shell, this);
        Self {
            pick,
            input,
            showing: None,
            question,
            asking: None,
            top: Rc::new(top),
        }
    }

    fn change(&self, f: impl FnOnce(&mut PopupController) + 'static, cx: &mut Context<Self>) {
        if let Some(id) = self.showing.clone() {
            cx.defer(move |cx| tell(&id, f, cx));
        }
    }

    fn on_pick(&mut self, event: &QuickPickEvent, cx: &mut Context<Self>) {
        match event.clone() {
            QuickPickEvent::Edited { after, .. } => self.change(move |p| p.edit(&after), cx),
            QuickPickEvent::Current(item) => {
                self.change(move |p| p.activate(&item.unwrap_or_default()), cx);
            }
            QuickPickEvent::Accepted(item) => self.change(move |p| p.accept_picks(&[item]), cx),
            QuickPickEvent::Secondary(item) => {
                let current = self.pick.read(cx).model().current_item();
                if let Some(item) = item
                    && current.is_some_and(|current| current.disabled.is_empty())
                {
                    self.change(move |p| p.accept_picks(&[item]), cx);
                }
            }
            QuickPickEvent::Picked(items) => self.change(move |p| p.accept_picks(&items), cx),
            QuickPickEvent::Button { button, item } => {
                self.change(move |p| p.press(&button, item.as_deref()), cx);
            }
            QuickPickEvent::Back => self.change(PopupController::go_back, cx),
            QuickPickEvent::Cancelled => self.change(PopupController::dismiss, cx),
        }
    }

    fn on_input(&mut self, event: &InputBoxEvent, cx: &mut Context<Self>) {
        match event.clone() {
            InputBoxEvent::Edited(text) => self.change(move |p| p.edit(&text), cx),
            InputBoxEvent::Accepted(text) => self.change(
                move |p| {
                    p.edit(&text);
                    p.accept_box();
                },
                cx,
            ),
            InputBoxEvent::Back => self.change(PopupController::go_back, cx),
            InputBoxEvent::Cancelled => self.change(PopupController::dismiss, cx),
        }
    }

    fn pick_options(&self, popup: &Popup, window: &Window, cx: &App) -> QuickPickOptions {
        QuickPickOptions {
            title: popup.title.clone(),
            step: step_text(popup),
            owner: plugin_name(&popup.plugin, cx),
            placeholder: popup.placeholder.clone(),
            busy: popup.busy,
            back: popup.back,
            title_buttons: buttons(&popup.plugin, &popup.buttons),
            place: QuickPlace::Top {
                hang_from: (self.top)(window, cx) + HANG_GAP,
            },
            ..QuickPickOptions::default()
        }
    }

    fn input_options(&self, popup: &Popup, window: &Window, cx: &App) -> InputBoxOptions {
        let message = popup.message().map(|(severity, text)| {
            let severity = match severity {
                Severity::Error => NoticeSeverity::Error,
                Severity::Warning => NoticeSeverity::Warning,
                Severity::Info => NoticeSeverity::Info,
            };
            (severity, text.to_owned())
        });
        InputBoxOptions {
            title: popup.title.clone(),
            step: step_text(popup),
            owner: plugin_name(&popup.plugin, cx),
            placeholder: popup.placeholder.clone(),
            prompt: popup.prompt.clone(),
            message,
            password: popup.password,
            busy: popup.busy,
            back: popup.back,
            hang_from: Some((self.top)(window, cx) + HANG_GAP),
        }
    }

    fn show(&mut self, popup: &Popup, window: &mut Window, cx: &mut Context<Self>) {
        self.finish(window, cx);
        self.showing = Some(popup.id.clone());
        if popup.kind == PopupKind::InputBox {
            let options = self.input_options(popup, window, cx);
            let selection = popup.selection.map(|range| utf8_range(&popup.value, range));
            self.input.update(cx, |input, cx| {
                input.show(options, &popup.value, selection, window, cx);
            });
            return;
        }
        let options = self.pick_options(popup, window, cx);
        self.pick.update(cx, |pick, cx| {
            pick.change(
                |model| {
                    *model = QuickPickModel::new();
                    set_list(model, popup);
                    set_items(model, popup);
                },
                cx,
            );
            pick.show(options, &popup.value, window, cx);
            pick.change(
                |model| {
                    if !model.set_current_by_id(&popup.active) {
                        model.first();
                    }
                },
                cx,
            );
        });
    }

    fn finish(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.showing = None;
        self.pick.update(cx, |pick, cx| {
            if pick.is_open() {
                pick.finish(window, cx);
            }
        });
        self.input.update(cx, |input, cx| {
            if input.is_open() {
                input.finish(window, cx);
            }
        });
    }

    fn refresh(&mut self, named: Named, window: &mut Window, cx: &mut Context<Self>) {
        let Some(showing) = &self.showing else {
            return;
        };
        let Some(popup) = shown(cx).filter(|popup| popup.id == *showing) else {
            self.finish(window, cx);
            return;
        };
        if popup.kind == PopupKind::InputBox {
            let options = self.input_options(&popup, window, cx);
            let selection = popup.selection.map(|range| utf8_range(&popup.value, range));
            self.input.update(cx, |input, cx| {
                input.configure(|shown| *shown = options, window, cx);
                if named.value {
                    input.set_text(&popup.value, selection, window, cx);
                }
            });
            return;
        }
        let options = self.pick_options(&popup, window, cx);
        self.pick.update(cx, |pick, cx| {
            pick.configure(|shown| *shown = options, window, cx);
            pick.change(
                |model| {
                    set_list(model, &popup);
                    if named.items {
                        set_items(model, &popup);
                    }
                },
                cx,
            );
            if named.value {
                pick.set_text(&popup.value, window, cx);
            }
            if named.active {
                pick.change(
                    |model| {
                        model.set_current_by_id(&popup.active);
                    },
                    cx,
                );
            }
        });
    }
}

/// Applies what the user did to the popup `id`, unless another took its place meanwhile.
fn tell(id: &str, f: impl FnOnce(&mut PopupController), cx: &mut App) {
    with_popups(cx, |popups| {
        if popups.shown().is_some_and(|popup| popup.id == id) {
            f(popups);
        }
    });
    settle(cx);
    refresh(Named::default(), cx);
}

impl Render for PluginQuickInput {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .child(self.pick.clone())
            .child(self.input.clone())
            .child(self.question.clone())
    }
}
