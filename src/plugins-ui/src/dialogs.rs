use std::collections::BTreeMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyElement, App, AppContext as _, BorrowAppContext as _, Context, Entity, FocusHandle, Global,
    Render, WindowId, div, prelude::*, px,
};
use gpui::{ScrollHandle, Window};
use hikari_plugin_protocol::rpc::PluginRpcError;
use hikari_plugin_protocol::surface::{dialog_problem, input_values};
use hikari_plugin_protocol::wire::ServiceReply;
use hikari_shell::controls::{BODY_TEXT, Button, FooterRole, ScrollBar, footer_order};
use hikari_shell::{
    DialogContent, DialogWindowHandle, DialogWindowSpec, Modality, open_dialog_window,
};
use serde_json::{Map, Value, json};

use crate::processes::{PluginCall, answer_plugin, deliver_to_plugin};
use crate::quick_input::main_window;
use crate::runtime::PluginRuntimeGlobal;
use crate::surface::PluginSurface;
use crate::surface::values::{flag, items, number, take_event, text};

const DIALOG_EVENT: &str = "dialog.event";
const LEAST_WIDTH: f32 = 280.0;
const NATURAL_WIDTH: f32 = 640.0;
const LARGEST_SIDE: f64 = 4000.0;

type OnEnter = Rc<dyn Fn(&mut Window, &mut App)>;

struct PluginDialog {
    plugin: String,
    id: String,
    spec: Arc<Value>,
    values: Map<String, Value>,
    asked: Option<PluginCall>,
    view: Entity<PluginDialogView>,
    window: Option<DialogWindowHandle>,
}

/// The dialogs plugins have open, by the key their size and place are remembered under.
#[derive(Default)]
struct PluginDialogs(BTreeMap<String, PluginDialog>);

impl Global for PluginDialogs {}

fn dialog_key(plugin: &str, dialog: &str) -> String {
    format!("plugin.{plugin}.{dialog}")
}

fn is_dialog_id(id: &str) -> bool {
    (1..=64).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn refused(message: impl Into<String>) -> ServiceReply {
    ServiceReply::refused(PluginRpcError::invalid_params(message))
}

/// Serves a `dialogs.*` call; `None` when the user's answer comes later.
pub(crate) fn serve_dialog(
    call: &PluginCall,
    operation: &str,
    params: &Value,
    cx: &mut App,
) -> Option<ServiceReply> {
    let id = text(params, "dialog");
    match operation {
        "dialogs.close" => {
            close(&dialog_key(call.plugin(), id), cx);
            Some(ServiceReply::done())
        }
        "dialogs.show" => Some(match present(call, id, &params["spec"], false, cx) {
            Ok(()) => ServiceReply::done(),
            Err(reply) => reply,
        }),
        "dialogs.ask" => present(call, id, &params["spec"], true, cx).err(),
        _ => Some(ServiceReply::refused(PluginRpcError::unknown_operation(
            operation,
        ))),
    }
}

fn present(
    call: &PluginCall,
    id: &str,
    spec: &Value,
    asks: bool,
    cx: &mut App,
) -> Result<(), ServiceReply> {
    if !is_dialog_id(id) {
        return Err(refused(
            "a dialog id is 1 to 64 lowercase letters, digits and -",
        ));
    }
    if let Some(problem) = dialog_problem(spec) {
        return Err(refused(problem));
    }
    let plugin = call.plugin();
    let key = dialog_key(plugin, id);
    let spec = Arc::new(spec.clone());
    let asked = asks.then(|| call.clone());
    let open = cx.default_global::<PluginDialogs>().0.get_mut(&key);
    if let Some(dialog) = open.filter(|dialog| dialog.asked.is_some() == asks) {
        dialog.spec = Arc::clone(&spec);
        dialog.values = values_of(&spec);
        dialog.asked = asked;
        let (view, window) = (dialog.view.clone(), dialog.window.clone());
        view.update(cx, |view, cx| view.set_spec(&spec, cx));
        if let Some(window) = window {
            window.set_title(text(&spec, "title").to_owned(), cx);
        }
        return Ok(());
    }
    close(&key, cx);
    let root = cx
        .try_global::<PluginRuntimeGlobal>()
        .and_then(|rt| rt.with_state(|st| Some(st.plugins.get(plugin)?.package_root.clone())));
    let view = cx.new(|cx| PluginDialogView::new(key.clone(), root.unwrap_or_default(), cx));
    view.update(cx, |view, cx| view.set_spec(&spec, cx));
    let dialog = PluginDialog {
        plugin: plugin.to_owned(),
        id: id.to_owned(),
        values: values_of(&spec),
        spec,
        asked,
        view,
        window: None,
    };
    cx.default_global::<PluginDialogs>()
        .0
        .insert(key.clone(), dialog);
    cx.defer(move |cx| open_window(&key, cx));
    Ok(())
}

fn values_of(spec: &Value) -> Map<String, Value> {
    match input_values(&spec["body"]) {
        Value::Object(values) => values,
        _ => Map::new(),
    }
}

fn open_window(key: &str, cx: &mut App) {
    let dialogs = &cx.default_global::<PluginDialogs>().0;
    let Some(dialog) = dialogs.get(key).filter(|dialog| dialog.window.is_none()) else {
        return;
    };
    let (spec, view) = (Arc::clone(&dialog.spec), dialog.view.clone());
    let modality = if dialog.asked.is_some() {
        Modality::Window
    } else {
        Modality::None
    };
    let (pressed, dismissed) = (key.to_owned(), key.to_owned());
    let has_default = default_button(&spec).is_some();
    let window_spec = DialogWindowSpec {
        modality,
        resizable: true,
        smallest_width: Some(px(LEAST_WIDTH)),
        default_button: view.read(cx).default_focus(&spec),
        on_enter: has_default
            .then(|| -> OnEnter { Rc::new(move |_, cx| press_default(&pressed, cx)) }),
        on_reject: Some(Rc::new(move |_, cx| dismiss(&dismissed, cx))),
        ..DialogWindowSpec::new(key, text(&spec, "title").to_owned())
    };
    let opened = main_window(cx).and_then(|window| {
        window
            .update(cx, |_, window, cx| {
                let opener = window.window_handle().window_id();
                view.update(cx, |view, _| view.opener = Some(opener));
                open_dialog_window(window, cx, view, window_spec)
            })
            .ok()?
    });
    if opened.is_none() {
        dismiss(key, cx);
        return;
    }
    if let Some(dialog) = cx.default_global::<PluginDialogs>().0.get_mut(key) {
        dialog.window = opened;
    }
}

fn default_button(spec: &Value) -> Option<&str> {
    let buttons = items(spec, "buttons");
    let default = buttons.iter().find(|button| flag(button, "default"))?;
    Some(text(default, "id"))
}

/// Closes a dialog without telling its plugin.
fn close(key: &str, cx: &mut App) {
    let closed = cx.default_global::<PluginDialogs>().0.remove(key);
    if let Some(window) = closed.and_then(|dialog| dialog.window) {
        window.accept(cx);
    }
}

pub(crate) fn close_dialogs_of(plugin: &str, cx: &mut App) {
    let dialogs = &cx.default_global::<PluginDialogs>().0;
    let keys: Vec<String> = dialogs
        .iter()
        .filter(|(_, dialog)| dialog.plugin == plugin)
        .map(|(key, _)| key.clone())
        .collect();
    for key in keys {
        close(&key, cx);
    }
}

fn answer(key: &str, button: Option<&str>, cx: &mut App) {
    let Some(dialog) = cx.default_global::<PluginDialogs>().0.get(key) else {
        return;
    };
    let reply = json!({ "button": button, "values": dialog.values });
    let asked = dialog.asked.clone();
    close(key, cx);
    if let Some(call) = asked {
        answer_plugin(&call, &ServiceReply::value(&reply), cx);
    }
}

fn send(key: &str, event: Value, cx: &mut App) {
    let Value::Object(mut event) = event else {
        return;
    };
    let told = cx.update_global::<PluginDialogs, _>(|dialogs, _| {
        let dialog = dialogs.0.get_mut(key)?;
        let replaces = take_event(key, &event, &mut dialog.values);
        event.insert("dialog".to_owned(), json!(dialog.id));
        event.insert("values".to_owned(), Value::Object(dialog.values.clone()));
        let hears = dialog.asked.is_none();
        hears.then(|| (dialog.plugin.clone(), replaces))
    });
    if let Some((plugin, replaces)) = told {
        deliver_to_plugin(&plugin, DIALOG_EVENT, Value::Object(event), replaces, cx);
    }
}

fn press(key: &str, button: &str, cx: &mut App) {
    let Some(dialog) = cx.default_global::<PluginDialogs>().0.get(key) else {
        return;
    };
    let buttons = items(&dialog.spec, "buttons");
    let Some(pressed) = buttons.iter().find(|b| text(b, "id") == button) else {
        return;
    };
    if dialog.asked.is_some() {
        answer(key, Some(button), cx);
        return;
    }
    let stays = flag(pressed, "stays_open");
    send(key, json!({ "kind": "button", "button": button }), cx);
    if !stays {
        close(key, cx);
    }
}

fn press_default(key: &str, cx: &mut App) {
    let dialogs = &cx.default_global::<PluginDialogs>().0;
    let spec = dialogs.get(key).map(|dialog| Arc::clone(&dialog.spec));
    if let Some(button) = spec.as_deref().and_then(default_button) {
        press(key, button, cx);
    }
}

/// The close button or Esc: the `cancel` button's answer when there is one.
fn dismiss(key: &str, cx: &mut App) {
    let Some(dialog) = cx.default_global::<PluginDialogs>().0.get(key) else {
        return;
    };
    let buttons = items(&dialog.spec, "buttons");
    let cancel = buttons.iter().find(|button| flag(button, "cancel"));
    let cancel = cancel.map(|button| text(button, "id").to_owned());
    if dialog.asked.is_some() {
        answer(key, cancel.as_deref(), cx);
        return;
    }
    let event = match cancel {
        Some(button) => json!({ "kind": "button", "button": button }),
        None => json!({ "kind": "closed" }),
    };
    send(key, event, cx);
    close(key, cx);
}

/// The body and buttons of one plugin dialog.
struct PluginDialogView {
    key: String,
    spec: Arc<Value>,
    surface: Entity<PluginSurface>,
    focuses: BTreeMap<String, FocusHandle>,
    opener: Option<WindowId>,
    scroll: ScrollHandle,
}

impl PluginDialogView {
    fn new(key: String, package_root: PathBuf, cx: &mut Context<Self>) -> Self {
        let sends = key.clone();
        let events = Rc::new(move |event, cx: &mut App| send(&sends, Value::Object(event), cx));
        Self {
            key,
            spec: Arc::new(Value::Null),
            surface: cx.new(|_| PluginSurface::new(package_root, events)),
            focuses: BTreeMap::new(),
            opener: None,
            scroll: ScrollHandle::new(),
        }
    }

    fn set_spec(&mut self, spec: &Arc<Value>, cx: &mut Context<Self>) {
        self.spec = Arc::clone(spec);
        let mut before = std::mem::take(&mut self.focuses);
        for button in items(spec, "buttons") {
            let id = text(button, "id");
            let focus = before.remove(id);
            let focus = focus.unwrap_or_else(|| cx.focus_handle().tab_stop(true));
            self.focuses.insert(id.to_owned(), focus);
        }
        let body = Arc::new(spec["body"].clone());
        self.surface
            .update(cx, |surface, cx| surface.set_tree(Some(body), cx));
        cx.notify();
    }

    fn default_focus(&self, spec: &Value) -> Option<FocusHandle> {
        self.focuses.get(default_button(spec)?).cloned()
    }

    fn side(&self, key: &str) -> Option<f32> {
        let side = number(&self.spec, key).filter(|side| *side > 0.0)?;
        Some(side.min(LARGEST_SIDE) as f32)
    }
}

impl DialogContent for PluginDialogView {
    fn buttons(&mut self, _: &mut Window, _: &mut Context<Self>) -> Vec<AnyElement> {
        let specs = items(&self.spec, "buttons");
        let roles: Vec<FooterRole> = specs
            .iter()
            .map(|spec| match flag(spec, "cancel") {
                true => FooterRole::Reject,
                false => FooterRole::Accept,
            })
            .collect();
        footer_order(&roles)
            .into_iter()
            .map(|index| {
                let spec = &specs[index];
                let id = text(spec, "id").to_owned();
                let key = self.key.clone();
                let mut button = Button::new(
                    gpui::SharedString::from(format!("pluginDialogButton_{id}")),
                    text(spec, "text").to_owned(),
                );
                if let Some(focus) = self.focuses.get(&id) {
                    button = button.track_focus(focus);
                }
                button = match text(spec, "style") {
                    "primary" => button.primary(),
                    "danger" => button.danger(),
                    _ => button,
                };
                button
                    .on_click(move |_, _, cx| press(&key, &id, cx))
                    .into_any_element()
            })
            .collect()
    }
}

impl Render for PluginDialogView {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let measuring = self.opener == Some(window.window_handle().window_id());
        let (width, height) = (self.side("width"), self.side("height"));
        let body = div()
            .id("pluginDialogBody")
            .text_size(px(BODY_TEXT))
            .flex()
            .flex_col();
        if measuring {
            let least = width.unwrap_or_default().max(LEAST_WIDTH);
            return body
                .min_w(px(least))
                .max_w(px(least.max(NATURAL_WIDTH)))
                .when_some(height, |body, height| body.h(px(height)))
                .child(self.surface.clone());
        }
        body.relative()
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .child(self.surface.clone())
            .child(ScrollBar::vertical("bar", &self.scroll))
    }
}
