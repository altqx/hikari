use std::rc::Rc;
use std::sync::Arc;

use gpui::{AnyView, App, AppContext as _, Entity, Window};
use hikari_ai::inline_controller::{
    InlineAiController, InlineAsk, make_custom_ask, make_inline_ask, make_rewrite_ask,
    make_translate_ask,
};
use hikari_ai::providers::Role;
use hikari_i18n::FluentArgs;
use hikari_shell::{
    CommandError, EDITOR_AI_SUBMENU, EditedText, GRID_AI_SUBMENU, InlineAi, InlineAiHandle,
    KeymapHandle, LiteralMenuItem, MenuItem, refresh_open_submenus, register_submenu_closed,
    register_submenu_opened, register_submenu_provider,
};
use serde_json::{Value, json};

use crate::commands::{CMD_REPEAT_AI_ACTION, selected_lines};
use crate::inline_ui::{
    InlineAiBarView, InlineAiLayer, InlineBoxRequest, InlineTextField, open_ai_settings,
};
use crate::translation_run::TranslationRunView;
use crate::{tr_cx, tr_fmt_cx};

pub(crate) const CMD_INLINE_ACTION: &str = "ai.inline_action";
const SYNONYMS_SUBMENU: &str = "inline-ai-synonyms";

fn row(
    editor: bool,
    action: &str,
    icon: &'static str,
    label: impl Into<gpui::SharedString>,
    enabled: bool,
) -> LiteralMenuItem {
    LiteralMenuItem::new(CMD_INLINE_ACTION, label)
        .args(json!({ "action": action, "editor": editor }))
        .icon(icon)
        .enabled(enabled)
}

fn repeat_row(layer: &InlineAiLayer, editor: bool, cx: &App) -> LiteralMenuItem {
    let label = tr_cx(cx, "hotkeys-repeat-last-ai-action");
    let row = row(editor, "repeat", "repeat-run", label, layer.has_last());
    let keys = cx.try_global::<KeymapHandle>().and_then(|keymap| {
        keymap
            .0
            .read(cx)
            .display_shortcut_for(CMD_REPEAT_AI_ACTION, None)
    });
    match (keys, layer.controller().last()) {
        (Some(keys), _) => row.shortcut(keys),
        (None, Some(last)) => row.detail(last.label),
        (None, None) => row,
    }
}

fn synonym_word(layer: &InlineAiLayer) -> Option<String> {
    let field = layer.edited()?;
    layer
        .controller()
        .synonym_word(field.start, field.end, &field.text)
        .filter(|word| !word.is_empty())
}

/// The AI actions menu rows, in the order and with the enablement of InlineAiMenu.qml.
fn menu_rows(layer: &InlineAiLayer, editor: bool, cx: &App) -> Vec<MenuItem> {
    let controller = layer.controller();
    if !controller.on() {
        return Vec::new();
    }
    layer.catch_up(cx);
    let ready = controller.ready();
    let language = controller.translate_to();
    let mut cps = FluentArgs::new();
    cps.set("arg1", i64::from(controller.max_cps()));
    let mut to = FluentArgs::new();
    to.set("arg1", language.as_str());

    let rewrite = tr_cx(cx, "inline-ai-rewrite-2c9969e5");
    let mut rewrite = row(editor, "rewrite", "edit", rewrite, ready.chat);
    if !editor {
        let mut lines = FluentArgs::new();
        lines.set("count", selected_lines(cx) as i64);
        rewrite = rewrite.detail(tr_fmt_cx(cx, "inline-ai-line-s-72ff3084", &lines));
    }
    let shorten = tr_fmt_cx(cx, "inline-ai-shorten-to-cps", &cps);
    let shorten = row(editor, "shorten", "compact", shorten, ready.chat).help(tr_fmt_cx(
        cx,
        "inline-ai-rewrites-each-line-over-characters",
        &cps,
    ));
    let spelling = tr_cx(cx, "inline-ai-fix-spelling-and-grammar");
    let spelling = row(editor, "spelling", "dictionary", spelling, ready.reviewer);
    let mut rows: Vec<MenuItem> = vec![rewrite.into(), shorten.into(), spelling.into()];

    if editor && synonym_word(layer).is_some() {
        let synonyms = synonym_rows(layer, cx);
        rows.push(
            MenuItem::submenu(SYNONYMS_SUBMENU, "inline-ai-suggest-synonyms", synonyms)
                .submenu_icon("dictionary")
                .submenu_enabled(ready.chat),
        );
    }
    let translate = tr_fmt_cx(cx, "inline-ai-translate-to-53957e44", &to);
    let translate_to = tr_cx(cx, "inline-ai-translate-to-bd4422fb");
    rows.extend([
        row(editor, "translate", "language", translate, ready.translator).into(),
        row(
            editor,
            "translate_to",
            "language",
            translate_to,
            ready.translator,
        )
        .into(),
        MenuItem::Separator,
    ]);
    for (index, action) in controller.actions().iter().enumerate() {
        let enabled = match action.parsed_role() {
            Role::Translator => ready.translator,
            Role::Reviewer => ready.reviewer,
            _ => ready.chat,
        };
        let label = if action.ask {
            let mut args = FluentArgs::new();
            args.set("arg1", action.name.as_str());
            tr_fmt_cx(cx, "inline-ai-text", &args)
        } else {
            action.name.clone().into()
        };
        rows.push(
            row(editor, "custom", "ai-assistant", label, enabled)
                .args(json!({ "action": "custom", "index": index, "editor": editor }))
                .help(action.instruction.clone())
                .into(),
        );
    }
    let settings = if ready.any {
        "inline-ai-edit-actions"
    } else {
        "inline-ai-add-a-model-in-settings"
    };
    rows.extend([
        MenuItem::Separator,
        repeat_row(layer, editor, cx).into(),
        row(editor, "settings", "settings", tr_cx(cx, settings), true).into(),
    ]);
    rows
}

fn synonym_rows(layer: &InlineAiLayer, cx: &App) -> Vec<MenuItem> {
    let synonyms = layer.controller().synonyms().unwrap_or_default();
    let named = |id: &str, name: &str| {
        let mut args = FluentArgs::new();
        args.set("arg1", name);
        tr_fmt_cx(cx, id, &args)
    };
    let state = match synonyms.state.as_str() {
        "found" => None,
        "none" => Some((
            "notice-info",
            named("inline-ai-no-synonyms-for", &synonyms.word),
        )),
        "failed" => Some((
            "notice-warning",
            named("inline-ai-couldn-t-suggest-synonyms", &synonyms.error),
        )),
        "dailyCap" => Some(("notice-warning", tr_cx(cx, "inline-ai-today-s-cost-cap-is"))),
        _ => Some(("run-busy", tr_cx(cx, "inline-ai-finding-synonyms"))),
    };
    let state = state.map(|(icon, text)| row(true, "", icon, text, false).into());
    let words = synonyms.words.iter().map(|word| {
        row(true, "synonym", "dictionary", word.clone(), true)
            .args(json!({ "action": "synonym", "word": word, "editor": true }))
            .into()
    });
    state.into_iter().chain(words).collect()
}

fn begin(
    window: Option<&Window>,
    layer: &Entity<InlineAiLayer>,
    editor: bool,
    request: InlineBoxRequest,
    cx: &mut App,
) {
    layer.update(cx, |layer, cx| {
        let field = layer.edited().filter(|_| editor).cloned();
        layer.begin(window, request, editor, field, cx);
    });
}

/// Runs the menu row that `args` names, as [`menu_rows`] and [`synonym_rows`] write them.
pub(crate) fn run_row(
    args: &Value,
    window: Option<&Window>,
    cx: &mut App,
) -> Result<Value, CommandError> {
    let Some(layer) = InlineAiLayer::global(cx) else {
        return Ok(Value::Null);
    };
    let editor = args["editor"].as_bool().unwrap_or_default();
    let controller = layer.read(cx).controller().clone();
    let action = args["action"].as_str().unwrap_or_default();
    if action == "synonym" {
        controller.use_synonym(args["word"].as_str().unwrap_or_default());
        return Ok(Value::Null);
    }
    controller.cancel_synonyms();
    layer.read(cx).catch_up(cx);
    let ask = |ask: InlineAsk| InlineBoxRequest {
        ask,
        ..InlineBoxRequest::default()
    };
    let request = match action {
        "rewrite" => ask(make_rewrite_ask("")),
        "shorten" | "spelling" => ask(make_inline_ask(action)),
        "translate" => ask(make_translate_ask(controller.translate_to())),
        "translate_to" => InlineBoxRequest {
            choose: true,
            ..ask(make_translate_ask(""))
        },
        "custom" => {
            let index = args["index"].as_u64().unwrap_or_default() as usize;
            let actions = controller.actions();
            let Some(custom) = actions.get(index) else {
                return Ok(Value::Null);
            };
            let instruction = if custom.ask { "" } else { &custom.instruction };
            InlineBoxRequest {
                ask_each: custom.ask,
                ..ask(make_custom_ask(index, instruction))
            }
        }
        "repeat" => {
            layer.update(cx, |layer, cx| {
                let field = layer.edited().filter(|_| editor).cloned();
                layer.repeat(window, editor, field, cx);
            });
            return Ok(Value::Null);
        }
        "settings" => {
            cx.defer(|cx| open_ai_settings(None, cx));
            return Ok(Value::Null);
        }
        _ => return Ok(Value::Null),
    };
    begin(window, &layer, editor, request, cx);
    Ok(Value::Null)
}

struct InlineAiInApp(Entity<InlineAiLayer>);

impl InlineAi for InlineAiInApp {
    fn is_on(&self, cx: &App) -> bool {
        self.0.read(cx).controller().on()
    }

    fn review_strip(&self, cx: &mut App) -> AnyView {
        crate::review_strip::review_strip(cx).into()
    }

    fn progress_bar(&self, cx: &mut App) -> AnyView {
        cx.new(|cx| InlineAiBarView::new(self.0.clone(), cx)).into()
    }

    fn translation_run(&self, cx: &mut App) -> AnyView {
        cx.new(|cx| TranslationRunView::new(self.0.clone(), cx))
            .into()
    }

    fn set_edited_text(&self, edited: EditedText, cx: &mut App) {
        let EditedText { text, start, end } = edited;
        self.0.update(cx, |layer, _| {
            layer.set_edited(InlineTextField { start, end, text });
        });
    }

    fn menu_rows(&self, submenu: &'static str, cx: &mut App) -> Vec<MenuItem> {
        menu_rows(self.0.read(cx), submenu == EDITOR_AI_SUBMENU, cx)
    }
}

fn cancel_synonyms_after_the_chosen_row_ran(controller: InlineAiController, cx: &mut App) {
    let (sender, mut closed) = futures::channel::mpsc::unbounded::<()>();
    register_submenu_closed(cx, EDITOR_AI_SUBMENU, move || {
        let _ = sender.unbounded_send(());
    });
    cx.spawn(async move |_| {
        use futures::StreamExt as _;
        while closed.next().await.is_some() {
            controller.cancel_synonyms();
        }
    })
    .detach();
}

pub(crate) fn install(layer: &Entity<InlineAiLayer>, cx: &mut App) {
    let ai: Rc<dyn InlineAi> = Rc::new(InlineAiInApp(layer.clone()));
    for submenu in [EDITOR_AI_SUBMENU, GRID_AI_SUBMENU] {
        let rows = Rc::clone(&ai);
        register_submenu_provider(cx, submenu, move |cx| rows.menu_rows(submenu, cx));
    }
    cx.set_global(InlineAiHandle(ai));

    let synonyms = layer.clone();
    register_submenu_provider(cx, SYNONYMS_SUBMENU, move |cx| {
        synonym_rows(synonyms.read(cx), cx)
    });
    let asking = layer.clone();
    register_submenu_opened(cx, SYNONYMS_SUBMENU, move |cx| {
        let layer = asking.read(cx);
        if let Some(field) = layer.edited() {
            layer.catch_up(cx);
            layer
                .controller()
                .suggest_synonyms(field.start, field.end, &field.text);
        }
    });
    let controller = layer.read(cx).controller().clone();
    cancel_synonyms_after_the_chosen_row_ran(controller.clone(), cx);
    let (sender, mut found) = futures::channel::mpsc::unbounded::<()>();
    controller.on_synonyms_changed(Arc::new(move || {
        let _ = sender.unbounded_send(());
    }));
    cx.spawn(async move |cx| {
        use futures::StreamExt as _;
        while found.next().await.is_some() {
            cx.update(refresh_open_submenus);
        }
    })
    .detach();
}
