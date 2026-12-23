use gpui::{
    AnyElement, App, AppContext as _, Context, Div, Entity, Focusable as _,
    InteractiveElement as _, IntoElement as _, ParentElement as _, SharedString, Styled as _,
    Subscription, Window, div, px,
};
use gpui_component::input::{Enter, InputEvent, InputState, TextareaState};
use hikari_ai::inline_controller::{
    CustomInlineAction, inline_action_rows, inline_role_id, stored_inline_actions,
};
use hikari_ai::providers::Role;
use hikari_settings::{SettingValue, ids as setting_ids};
use hikari_shell::controls::{
    Button, CheckBox, ComboBox, ControlColours, SpinBox, TextArea, TextField, ToolButton, rgba,
    with_tooltip,
};

use super::AiSettingsPageView;
use super::agent::{SHORT_CHOICE_WIDTH, SettingSpinBox};
use super::models::{CHOICE_WIDTH, role_name};
use super::parts::{form_row, muted_text, row, section};
use crate::tr_cx;

const INSTRUCTION_HEIGHT: f32 = 60.0;
const SPIN_WIDTH: f32 = 120.0;
const MOST_CONTEXT_LINES: i64 = 5;
const ROLES: [Role; 3] = [Role::Chat, Role::Translator, Role::Reviewer];

/// The open form that adds an inline action, or edits the one at `editing`.
pub(super) struct ActionEditor {
    editing: Option<usize>,
    name: Entity<InputState>,
    instruction: Entity<TextareaState>,
    role: usize,
    ask: bool,
    _typed: [Subscription; 2],
}

impl ActionEditor {
    fn new(
        editing: Option<usize>,
        action: Option<&CustomInlineAction>,
        window: &mut Window,
        cx: &mut Context<AiSettingsPageView>,
    ) -> Self {
        let (name, instruction) = action
            .map(|action| (action.name.clone(), action.instruction.clone()))
            .unwrap_or_default();
        let hint = tr_cx(cx, "options-for-example-make-it-sound");
        let name = cx.new(|cx| InputState::new(window, cx).default_value(name));
        let instruction = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder(hint)
                .default_value(instruction)
        });
        window.focus(&name.focus_handle(cx), cx);
        let typed = [
            cx.subscribe(&name, |_, _, _: &InputEvent, cx| cx.notify()),
            cx.subscribe(&instruction, |_, _, _: &InputEvent, cx| cx.notify()),
        ];
        Self {
            editing,
            name,
            instruction,
            role: action
                .and_then(|action| ROLES.iter().position(|r| *r == action.parsed_role()))
                .unwrap_or(0),
            ask: action.is_some_and(|action| action.ask),
            _typed: typed,
        }
    }

    fn action(&self, cx: &App) -> CustomInlineAction {
        CustomInlineAction {
            name: self.name.read(cx).value().trim().to_owned(),
            instruction: self.instruction.read(cx).value().trim().to_owned(),
            role: inline_role_id(ROLES[self.role]).to_owned(),
            ask: self.ask,
        }
    }
}

fn can_save(action: &CustomInlineAction) -> bool {
    !action.name.is_empty() && (action.ask || !action.instruction.is_empty())
}

/// The fields below the list of actions.
pub(super) struct InlineFields {
    translate_to: Entity<InputState>,
    context_lines: SettingSpinBox,
    _typed: Subscription,
}

impl InlineFields {
    fn new(window: &mut Window, cx: &mut Context<AiSettingsPageView>) -> Self {
        let translate_to = cx.new(|cx| InputState::new(window, cx));
        let typed = cx.subscribe(&translate_to, |this, field, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                let language = field.read(cx).value().to_string();
                this.put(setting_ids::AI_INLINE_TRANSLATE_TO, language, cx);
            }
        });
        Self {
            translate_to,
            context_lines: SettingSpinBox::new(
                setting_ids::AI_INLINE_CONTEXT_LINES,
                "options-lines-of-context",
                MOST_CONTEXT_LINES,
                window,
                cx,
            ),
            _typed: typed,
        }
    }
}

impl AiSettingsPageView {
    fn inline_actions(&self, cx: &App) -> Vec<CustomInlineAction> {
        match self.stored(setting_ids::AI_INLINE_ACTIONS, cx) {
            SettingValue::List(rows) => stored_inline_actions(&rows),
            _ => Vec::new(),
        }
    }

    fn change_inline_actions(
        &mut self,
        change: impl FnOnce(&mut Vec<CustomInlineAction>),
        cx: &mut Context<Self>,
    ) {
        let mut actions = self.inline_actions(cx);
        change(&mut actions);
        self.put(
            setting_ids::AI_INLINE_ACTIONS,
            inline_action_rows(&actions),
            cx,
        );
    }

    fn edit_inline_action(
        &mut self,
        index: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let actions = self.inline_actions(cx);
        let action = index.and_then(|index| actions.get(index));
        self.action_editor = Some(ActionEditor::new(index, action, window, cx));
        cx.notify();
    }

    fn remove_inline_action(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(editor) = &mut self.action_editor {
            editor.editing = match editor.editing {
                Some(editing) if editing > index => Some(editing - 1),
                Some(editing) if editing == index => None,
                editing => editing,
            };
        }
        self.change_inline_actions(
            |actions| {
                actions.remove(index);
            },
            cx,
        );
    }

    fn move_inline_action(&mut self, index: usize, to: usize, cx: &mut Context<Self>) {
        if let Some(editor) = &mut self.action_editor {
            editor.editing = match editor.editing {
                Some(editing) if editing == index => Some(to),
                Some(editing) if editing == to => Some(index),
                editing => editing,
            };
        }
        self.change_inline_actions(|actions| actions.swap(index, to), cx);
    }

    fn save_inline_action(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = self.action_editor.take() else {
            return;
        };
        let action = editor.action(cx);
        self.change_inline_actions(
            |actions| match editor.editing.and_then(|at| actions.get_mut(at)) {
                Some(edited) => *edited = action,
                None => actions.push(action),
            },
            cx,
        );
    }

    pub(super) fn inline_section(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let fields = self
            .inline_fields
            .take()
            .unwrap_or_else(|| InlineFields::new(window, cx));
        let actions = self.inline_actions(cx);
        let count = actions.len();
        let list: Vec<_> = actions
            .iter()
            .enumerate()
            .map(|(index, action)| self.action_row(index, count, action, cx))
            .collect();
        let editor = match &self.action_editor {
            Some(editor) => self.action_form(editor, cx),
            None => row(cx)
                .child(
                    Button::new("aiInlineAdd", tr_cx(cx, "options-add-an-action"))
                        .icon("add")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.edit_inline_action(None, window, cx);
                        })),
                )
                .into_any_element(),
        };
        let rows = div()
            .child(muted_text(
                0.0,
                tr_cx(cx, "options-your-actions-appear-in-the"),
                cx,
            ))
            .children(list)
            .child(editor)
            .child(self.translate_to_row(&fields, window, cx))
            .child(self.context_lines_row(&fields, window, cx));
        self.inline_fields = Some(fields);
        section(tr_cx(cx, "options-inline-actions"), true, None, rows, cx)
    }

    fn action_row(
        &self,
        index: usize,
        count: usize,
        action: &CustomInlineAction,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut about = tr_cx(cx, role_name(action.parsed_role())).to_string();
        if action.ask {
            about.push_str(" · ");
            about.push_str(&tr_cx(cx, "options-asks-each-time"));
        }
        let name = div()
            .id(("aiInlineActionName", index))
            .w_full()
            .truncate()
            .child(SharedString::from(action.name.clone()));
        let instruction = SharedString::from(action.instruction.clone());
        let up = ToolButton::new(
            ("aiInlineUp", index),
            "move-up",
            tr_cx(cx, "options-move-up"),
        )
        .disabled(index == 0)
        .on_click(cx.listener(move |this, _, _, cx| {
            this.move_inline_action(index, index - 1, cx);
        }));
        let down = ToolButton::new(
            ("aiInlineDown", index),
            "move-down",
            tr_cx(cx, "options-move-down"),
        )
        .disabled(index + 1 == count)
        .on_click(cx.listener(move |this, _, _, cx| {
            this.move_inline_action(index, index + 1, cx);
        }));
        let edit = ToolButton::new(
            ("aiInlineEdit", index),
            "edit",
            tr_cx(cx, "options-edit-62ea6522"),
        )
        .on_click(cx.listener(move |this, _, window, cx| {
            this.edit_inline_action(Some(index), window, cx);
        }));
        let delete = ToolButton::new(
            ("aiInlineDelete", index),
            "remove",
            tr_cx(cx, "options-delete"),
        )
        .on_click(cx.listener(move |this, _, _, cx| this.remove_inline_action(index, cx)));
        row(cx)
            .gap(px(6.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(with_tooltip(name, Some(instruction))),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .text_color(rgba(ControlColours::active(cx).muted))
                    .child(SharedString::from(about)),
            )
            .children([up, down, edit, delete])
            .into_any_element()
    }

    fn action_form(&self, editor: &ActionEditor, cx: &mut Context<Self>) -> AnyElement {
        let name = tr_cx(cx, "options-name");
        let instruction = tr_cx(cx, "options-instruction");
        let model = tr_cx(cx, "options-model");
        let roles = ROLES.map(|role| tr_cx(cx, role_name(role))).to_vec();
        let this = cx.entity().downgrade();
        let role = ComboBox::new("aiInlineRole", roles, Some(editor.role))
            .aria_label(model.clone())
            .on_select(move |index, _, cx| {
                let _ = this.update(cx, |this, cx| {
                    if let Some(editor) = &mut this.action_editor {
                        editor.role = index;
                    }
                    cx.notify();
                });
            });
        let this = cx.entity().downgrade();
        let ask = CheckBox::new(
            "aiInlineAsk",
            tr_cx(cx, "options-ask-each-time-starting-from"),
        )
        .wrap()
        .checked(editor.ask)
        .on_toggle(move |ask, _, cx| {
            let _ = this.update(cx, |this, cx| {
                if let Some(editor) = &mut this.action_editor {
                    editor.ask = ask;
                }
                cx.notify();
            });
        });
        let cancel = Button::new("aiInlineCancel", tr_cx(cx, "options-cancel")).on_click(
            cx.listener(|this, _, _, cx| {
                this.action_editor = None;
                cx.notify();
            }),
        );
        let save = Button::new("aiInlineSave", tr_cx(cx, "options-save-action"))
            .primary()
            .disabled(!can_save(&editor.action(cx)))
            .on_click(cx.listener(|this, _, _, cx| this.save_inline_action(cx)));
        let field = |control: AnyElement| div().w_full().max_w(px(CHOICE_WIDTH)).child(control);
        div()
            .id("aiInlineEditor")
            .on_action(|_: &Enter, _, _| {})
            .flex()
            .flex_col()
            .w_full()
            .gap(px(6.0))
            .child(form_row(
                "aiInlineNameRow",
                name.clone(),
                field(
                    TextField::new("aiInlineName", &editor.name)
                        .aria_label(name)
                        .into_any_element(),
                ),
                cx,
            ))
            .child(form_row(
                "aiInlineInstructionRow",
                instruction.clone(),
                field(
                    TextArea::new("aiInlineInstruction", &editor.instruction)
                        .aria_label(instruction)
                        .height(INSTRUCTION_HEIGHT)
                        .into_any_element(),
                ),
                cx,
            ))
            .child(form_row(
                "aiInlineRoleRow",
                model,
                row(cx).child(div().w(px(SHORT_CHOICE_WIDTH)).child(role)),
                cx,
            ))
            .child(ask)
            .child(row(cx).child(cancel).child(save))
            .into_any_element()
    }

    fn translate_to_row(
        &self,
        fields: &InlineFields,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if let SettingValue::Text(language) = self.stored(setting_ids::AI_INLINE_TRANSLATE_TO, cx)
            && fields.translate_to.read(cx).value() != language.as_str()
        {
            fields
                .translate_to
                .update(cx, |field, cx| field.set_value(language, window, cx));
        }
        let label = tr_cx(cx, "options-translate-to");
        let field = TextField::new("setting_ai.inline.translateTo", &fields.translate_to)
            .aria_label(label.clone());
        form_row(
            "aiInlineTranslateToRow",
            label,
            row(cx).child(div().w(px(SHORT_CHOICE_WIDTH)).child(field)),
            cx,
        )
        .into_any_element()
    }

    fn context_lines_row(
        &self,
        fields: &InlineFields,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let stored = self.stored(setting_ids::AI_INLINE_CONTEXT_LINES, cx);
        fields.context_lines.show(&stored, window, cx);
        let spin: Entity<SpinBox> = fields.context_lines.spin.clone();
        let muted = rgba(ControlColours::active(cx).muted);
        form_row(
            "aiInlineContextLinesRow",
            tr_cx(cx, "options-lines-of-context"),
            row(cx).child(div().w(px(SPIN_WIDTH)).child(spin)).child(
                div()
                    .text_color(muted)
                    .child(tr_cx(cx, "options-before-and-after-each-line")),
            ),
            cx,
        )
        .into_any_element()
    }
}
