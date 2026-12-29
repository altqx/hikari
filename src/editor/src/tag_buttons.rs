use gpui::{
    AnyElement, App, Bounds, ClickEvent, Context, ElementId, Empty, Entity, EventEmitter,
    FocusHandle, Focusable as _, KeyDownEvent, Pixels, Render, SharedString, Subscription, Window,
    div, prelude::*, px,
};
use gpui_component::input::{InputEvent, InputState};
use hikari_a11y::ControlA11yExt as _;
use hikari_editor_core::{
    MAX_TAG_BUTTONS, TAG_BUTTON_ICON_ROLES, TagButton, TagButtonProblem, TagButtonType,
    is_known_tag_button_icon, validate_tag_button,
};
use hikari_settings::{SettingValue, WindowId, ids};
use hikari_shell::controls::{
    Button, ComboBox, ControlColours, FooterRole, ICON, Popover, RADIUS, TextField, ToolButton,
    control_focus, focus_outline, footer_order, icon_element, rgba, tab_focused,
};
use hikari_shell::{I18nEntity, SettingsChanged, SettingsEntity};
use hikari_theme::IconManifest;

const TAG_PLACEHOLDER: &str = "\\blur2";
const FIELD_WIDTH: f32 = 220.0;
const PROBLEM_WIDTH: f32 = 264.0;
const ICON_COLUMNS: usize = 7;
const ANCHOR_GAP: f32 = 2.0;

const TAG_BUTTON_KEYS: [&str; MAX_TAG_BUTTONS] = [
    ids::EDITOR_TAG_BUTTON1,
    ids::EDITOR_TAG_BUTTON2,
    ids::EDITOR_TAG_BUTTON3,
    ids::EDITOR_TAG_BUTTON4,
    ids::EDITOR_TAG_BUTTON5,
    ids::EDITOR_TAG_BUTTON6,
    ids::EDITOR_TAG_BUTTON7,
    ids::EDITOR_TAG_BUTTON8,
    ids::EDITOR_TAG_BUTTON9,
    ids::EDITOR_TAG_BUTTON10,
    ids::EDITOR_TAG_BUTTON11,
    ids::EDITOR_TAG_BUTTON12,
    ids::EDITOR_TAG_BUTTON13,
    ids::EDITOR_TAG_BUTTON14,
    ids::EDITOR_TAG_BUTTON15,
    ids::EDITOR_TAG_BUTTON16,
    ids::EDITOR_TAG_BUTTON17,
    ids::EDITOR_TAG_BUTTON18,
    ids::EDITOR_TAG_BUTTON19,
    ids::EDITOR_TAG_BUTTON20,
];

/// Event emitted by [`TagButtonSettingsList`] whenever its configured tag buttons change.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TagButtonsChanged;

fn touches_tag_button_setting(changed_ids: &[&str]) -> bool {
    changed_ids
        .iter()
        .any(|&id| id == ids::EDITOR_TAG_BUTTONS || TAG_BUTTON_KEYS.contains(&id))
}

fn clean_tag_button(button: TagButton) -> Result<TagButton, TagButtonProblem> {
    validate_tag_button(&button.tag, button.kind)?;
    let icon = if is_known_tag_button_icon(&button.icon) {
        button.icon
    } else {
        String::new()
    };
    Ok(TagButton { icon, ..button })
}

/// Events emitted by [`TagButtonEditorPopover`] when a tag button is saved or cancelled.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TagButtonEditorEvent {
    Saved {
        editing_index: Option<usize>,
        button: TagButton,
    },
    Cancelled,
}

/// Accessible name for a tag button (falls back to its tag text for icon-only buttons).
pub fn tag_button_accessible_name(button: &TagButton) -> &str {
    if button.name.is_empty() {
        &button.tag
    } else {
        &button.name
    }
}

/// Visual order of tag button indices from left to right for a given layout direction.
pub fn visual_button_indices(count: usize, right_to_left: bool) -> Vec<usize> {
    if right_to_left {
        (0..count).rev().collect()
    } else {
        (0..count).collect()
    }
}

/// Returns whether button `index` can move visually left or right under `right_to_left`.
pub const fn can_move_visual(index: usize, count: usize, right_to_left: bool) -> (bool, bool) {
    if index >= count || count <= 1 {
        return (false, false);
    }
    if right_to_left {
        (index + 1 < count, index > 0)
    } else {
        (index > 0, index + 1 < count)
    }
}

/// Target store index when moving `index` visually left (`move_right = false`) or right (`true`).
pub fn moved_visual_index(
    index: usize,
    count: usize,
    move_right: bool,
    right_to_left: bool,
) -> Option<usize> {
    let (can_left, can_right) = can_move_visual(index, count, right_to_left);
    if move_right && !can_right || !move_right && !can_left {
        return None;
    }
    let step_forward = move_right ^ right_to_left;
    if step_forward {
        Some(index + 1)
    } else {
        Some(index - 1)
    }
}

/// Persisted tag-button controller synchronized with [`SettingsEntity`].
#[derive(Debug, Clone)]
pub struct TagButtonsModel {
    buttons: Vec<TagButton>,
}

impl Default for TagButtonsModel {
    fn default() -> Self {
        Self::new()
    }
}

impl TagButtonsModel {
    pub fn new() -> Self {
        Self {
            buttons: Vec::new(),
        }
    }

    pub fn load_from_settings(&mut self, settings: &SettingsEntity, window: WindowId) {
        let count = settings
            .integer(ids::EDITOR_TAG_BUTTONS, window)
            .clamp(0, MAX_TAG_BUTTONS as i64) as usize;
        self.buttons.clear();
        for (idx, key) in TAG_BUTTON_KEYS.iter().enumerate().take(count) {
            self.buttons
                .push(TagButton::from_legacy(&settings.text(key, window), idx));
        }
    }

    pub fn persist_to_settings(&self, settings: &Entity<SettingsEntity>, cx: &mut App) -> bool {
        let mut updates: Vec<(&'static str, SettingValue)> =
            Vec::with_capacity(self.buttons.len() + 1);
        updates.push((
            ids::EDITOR_TAG_BUTTONS,
            SettingValue::from(self.buttons.len() as i64),
        ));
        for (idx, button) in self.buttons.iter().enumerate().take(MAX_TAG_BUTTONS) {
            updates.push((TAG_BUTTON_KEYS[idx], SettingValue::from(button.to_legacy())));
        }
        settings
            .update(cx, |s, cx| s.apply_batch(updates, cx))
            .is_ok()
    }

    pub fn count(&self) -> usize {
        self.buttons.len()
    }

    pub fn is_full(&self) -> bool {
        self.buttons.len() >= MAX_TAG_BUTTONS
    }

    pub fn button(&self, index: usize) -> Option<&TagButton> {
        self.buttons.get(index)
    }

    pub fn buttons(&self) -> &[TagButton] {
        &self.buttons
    }

    pub fn add(
        &mut self,
        name: String,
        tag: String,
        kind: TagButtonType,
        icon: String,
        settings: &Entity<SettingsEntity>,
        cx: &mut App,
    ) -> Result<usize, TagButtonProblem> {
        self.add_checked(name, tag, kind, icon, settings, cx)
            .map(|(idx, _)| idx)
    }

    fn add_checked(
        &mut self,
        name: String,
        tag: String,
        kind: TagButtonType,
        icon: String,
        settings: &Entity<SettingsEntity>,
        cx: &mut App,
    ) -> Result<(usize, bool), TagButtonProblem> {
        if self.buttons.len() >= MAX_TAG_BUTTONS {
            return Err(TagButtonProblem::EmptyTag);
        }
        let cleaned = clean_tag_button(TagButton {
            name,
            tag,
            kind,
            icon,
        })?;
        let idx = self.buttons.len();
        self.buttons.push(cleaned);
        let persisted = self.persist_to_settings(settings, cx);
        Ok((idx, persisted))
    }

    #[allow(clippy::too_many_arguments)]
    pub fn replace(
        &mut self,
        index: usize,
        name: String,
        tag: String,
        kind: TagButtonType,
        icon: String,
        settings: &Entity<SettingsEntity>,
        cx: &mut App,
    ) -> Result<(), TagButtonProblem> {
        self.replace_checked(index, name, tag, kind, icon, settings, cx)
            .map(|_| ())
    }

    #[allow(clippy::too_many_arguments)]
    fn replace_checked(
        &mut self,
        index: usize,
        name: String,
        tag: String,
        kind: TagButtonType,
        icon: String,
        settings: &Entity<SettingsEntity>,
        cx: &mut App,
    ) -> Result<bool, TagButtonProblem> {
        if index >= self.buttons.len() {
            return Err(TagButtonProblem::EmptyTag);
        }
        let cleaned = clean_tag_button(TagButton {
            name,
            tag,
            kind,
            icon,
        })?;
        self.buttons[index] = cleaned;
        Ok(self.persist_to_settings(settings, cx))
    }

    /// Replaces the entire tag-button list after validating every entry and `buttons.len() <= MAX_TAG_BUTTONS`.
    pub fn replace_all(
        &mut self,
        buttons: Vec<TagButton>,
        settings: &Entity<SettingsEntity>,
        cx: &mut App,
    ) -> Result<(), TagButtonProblem> {
        self.replace_all_checked(buttons, settings, cx).map(|_| ())
    }

    fn replace_all_checked(
        &mut self,
        buttons: Vec<TagButton>,
        settings: &Entity<SettingsEntity>,
        cx: &mut App,
    ) -> Result<bool, TagButtonProblem> {
        if buttons.len() > MAX_TAG_BUTTONS {
            return Err(TagButtonProblem::EmptyTag);
        }
        let mut cleaned = Vec::with_capacity(buttons.len());
        for button in buttons {
            cleaned.push(clean_tag_button(button)?);
        }
        self.buttons = cleaned;
        Ok(self.persist_to_settings(settings, cx))
    }

    pub fn remove(
        &mut self,
        index: usize,
        settings: &Entity<SettingsEntity>,
        cx: &mut App,
    ) -> bool {
        if index >= self.buttons.len() {
            return false;
        }
        self.buttons.remove(index);
        self.persist_to_settings(settings, cx)
    }

    pub fn move_item(
        &mut self,
        from: usize,
        to: usize,
        settings: &Entity<SettingsEntity>,
        cx: &mut App,
    ) -> bool {
        if from >= self.buttons.len() || to >= self.buttons.len() || from == to {
            return false;
        }
        self.buttons.swap(from, to);
        self.persist_to_settings(settings, cx)
    }

    pub fn move_visual(
        &mut self,
        index: usize,
        move_right: bool,
        right_to_left: bool,
        settings: &Entity<SettingsEntity>,
        cx: &mut App,
    ) -> Option<usize> {
        let target = moved_visual_index(index, self.buttons.len(), move_right, right_to_left)?;
        if self.move_item(index, target, settings, cx) {
            Some(target)
        } else {
            None
        }
    }
}

struct TagButtonFields {
    name: Entity<InputState>,
    tag: Entity<InputState>,
    _subs: [Subscription; 2],
}

/// qt-final's `TagButtonEditor`: adds or edits a tag button in a popover under its anchor.
pub struct TagButtonEditorPopover {
    i18n: Entity<I18nEntity>,
    anchor: Option<Bounds<Pixels>>,
    editing_index: Option<usize>,
    fields: Option<TagButtonFields>,
    opened_tag: String,
    kind: TagButtonType,
    icon: String,
    touched: bool,
    return_focus: Option<FocusHandle>,
}

impl EventEmitter<TagButtonEditorEvent> for TagButtonEditorPopover {}

impl TagButtonEditorPopover {
    pub fn new(i18n: Entity<I18nEntity>) -> Self {
        Self {
            i18n,
            anchor: None,
            editing_index: None,
            fields: None,
            opened_tag: String::new(),
            kind: TagButtonType::AtCaret,
            icon: String::new(),
            touched: false,
            return_focus: None,
        }
    }

    pub fn is_open(&self) -> bool {
        self.fields.is_some()
    }

    /// Opens under `anchor` (window coordinates) with `editing`'s index and button, or empty to add one.
    pub fn open(
        &mut self,
        anchor: Option<Bounds<Pixels>>,
        editing: Option<(usize, &TagButton)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let button = editing.map_or_else(TagButton::default, |(_, button)| button.clone());
        let name = cx.new(|cx| {
            let mut input = InputState::new(window, cx);
            input.set_value(button.name, window, cx);
            input
        });
        let tag = cx.new(|cx| {
            let mut input = InputState::new(window, cx).placeholder(TAG_PLACEHOLDER);
            input.set_value(button.tag.clone(), window, cx);
            input.select_all(window, cx);
            input
        });
        let subs = [&name, &tag].map(|input| {
            cx.subscribe_in(
                input,
                window,
                |this, _, event: &InputEvent, window, cx| match event {
                    InputEvent::PressEnter { .. } => this.save(window, cx),
                    InputEvent::Change => {
                        this.touched |= this.text(|f| &f.tag, cx) != this.opened_tag;
                        cx.notify();
                    }
                    _ => {}
                },
            )
        });
        if !self.is_open() {
            self.return_focus = window.focused(cx);
        }
        self.anchor = anchor;
        self.editing_index = editing.map(|(index, _)| index);
        self.fields = Some(TagButtonFields {
            name,
            tag,
            _subs: subs,
        });
        self.opened_tag = button.tag;
        self.kind = button.kind;
        self.icon = button.icon;
        self.touched = false;
        cx.notify();
    }

    fn dismiss(&mut self, cx: &mut Context<Self>) {
        if self.fields.take().is_some() {
            cx.emit(TagButtonEditorEvent::Cancelled);
            cx.notify();
        }
    }

    fn cancel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.dismiss(cx);
        self.give_focus_back(window, cx);
    }

    fn give_focus_back(&mut self, window: &mut Window, cx: &mut App) {
        if let Some(focus) = self.return_focus.take() {
            window.focus(&focus, cx);
        }
    }

    fn text(&self, field: impl Fn(&TagButtonFields) -> &Entity<InputState>, cx: &App) -> String {
        self.fields
            .as_ref()
            .map(|fields| field(fields).read(cx).value().to_string())
            .unwrap_or_default()
    }

    fn problem_ftl(&self, cx: &App) -> Option<&'static str> {
        match validate_tag_button(&self.text(|f| &f.tag, cx), self.kind) {
            Err(TagButtonProblem::EmptyText) => Some("editor-enter-the-text-the-button"),
            Err(TagButtonProblem::EmptyTag) => Some("editor-enter-the-tag-for-example"),
            Err(TagButtonProblem::ContainsBraces) => Some("editor-leave-out-the-braces-the"),
            Err(TagButtonProblem::MissingBackslash) => Some("editor-a-tag-starts-with-a"),
            Ok(()) => {
                let unnamed = self.text(|f| &f.name, cx).trim().is_empty() && self.icon.is_empty();
                unnamed.then_some("editor-enter-a-name-or-choose")
            }
        }
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.touched = true;
        cx.notify();
        if !self.is_open() || self.problem_ftl(cx).is_some() {
            return;
        }
        let button = TagButton {
            name: self.text(|f| &f.name, cx),
            tag: self.text(|f| &f.tag, cx),
            kind: self.kind,
            icon: self.icon.clone(),
        };
        self.fields = None;
        self.give_focus_back(window, cx);
        cx.emit(TagButtonEditorEvent::Saved {
            editing_index: self.editing_index,
            button,
        });
    }

    fn tr(&self, id: &str, cx: &App) -> SharedString {
        SharedString::from(self.i18n.read(cx).get(id).into_owned())
    }

    fn render_no_icon_button(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let c = ControlColours::active(cx);
        let id = ElementId::from("tagIcon_none");
        let focus = control_focus(&id, None, true, window, cx);
        let ring = tab_focused(&focus, window, cx);
        let label = self.tr("editor-none", cx);
        div()
            .id(id)
            .relative()
            .track_focus(&focus)
            .a11y_button(label.clone())
            .h(px(30.0))
            .px(px(6.0))
            .flex()
            .items_center()
            .rounded(px(RADIUS))
            .when(self.icon.is_empty(), |el| el.bg(rgba(c.select)))
            .hover(|style| style.bg(rgba(c.hover)))
            .when(ring, |el| el.child(focus_outline(RADIUS, 0.0, &c)))
            .child(label)
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.icon.clear();
                cx.notify();
            }))
            .into_any_element()
    }

    fn render_icons(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let rows: Vec<AnyElement> = TAG_BUTTON_ICON_ROLES
            .chunks(ICON_COLUMNS)
            .map(|roles| {
                let buttons: Vec<ToolButton> = roles
                    .iter()
                    .map(|&role| {
                        let label = IconManifest::global().label(role).unwrap_or(role);
                        ToolButton::new(format!("tagIcon_{role}"), role, label)
                            .checked(self.icon == role)
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                role.clone_into(&mut this.icon);
                                cx.notify();
                            }))
                    })
                    .collect();
                div()
                    .flex()
                    .gap(px(2.0))
                    .children(buttons)
                    .into_any_element()
            })
            .collect();
        div()
            .flex()
            .flex_col()
            .items_start()
            .gap(px(2.0))
            .child(self.render_no_icon_button(window, cx))
            .children(rows)
            .into_any_element()
    }

    fn render_footer(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let c = ControlColours::active(cx);
        let name = self.text(|f| &f.name, cx);
        let preview = if self.icon.is_empty() {
            SharedString::from(name).into_any_element()
        } else {
            icon_element(&self.icon, ICON, c.text, false, window, cx)
                .unwrap_or_else(|| Empty.into_any_element())
        };
        let blocked = self.touched && self.problem_ftl(cx).is_some();
        let mut buttons = [
            Some(
                Button::new("saveTag", self.tr("editor-save", cx))
                    .disabled(blocked)
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.save(window, cx);
                    })),
            ),
            Some(
                Button::new("cancelTag", self.tr("editor-cancel", cx)).on_click(cx.listener(
                    |this, _: &ClickEvent, window, cx| {
                        this.cancel(window, cx);
                    },
                )),
            ),
        ];
        let ordered: Vec<Button> = footer_order(&[FooterRole::Accept, FooterRole::Reject])
            .into_iter()
            .filter_map(|index| buttons[index].take())
            .collect();
        div()
            .h(px(30.0))
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(
                div()
                    .text_color(rgba(c.muted))
                    .child(self.tr("editor-preview", cx)),
            )
            .child(
                div()
                    .id("tagPreview")
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .px(px(6.0))
                    .child(preview),
            )
            .child(div().flex().gap(px(6.0)).children(ordered))
            .into_any_element()
    }
}

impl Render for TagButtonEditorPopover {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(fields) = &self.fields else {
            return Empty.into_any_element();
        };
        let (name, tag) = (fields.name.clone(), fields.tag.clone());
        let c = ControlColours::active(cx);
        let problem = self
            .problem_ftl(cx)
            .filter(|_| self.touched)
            .map(|id| self.tr(id, cx));
        let kinds = [
            "editor-tag-inserted-in-place-of",
            "editor-insert-tag-at-start-of",
            "editor-plain-text",
        ]
        .map(|id| self.tr(id, cx));
        let kind_box = ComboBox::new("tagType", kinds.to_vec(), Some(self.kind as usize))
            .aria_label(self.tr("editor-insertion", cx))
            .min_width(FIELD_WIDTH)
            .on_select({
                let this = cx.weak_entity();
                move |index, _, cx| {
                    this.update(cx, |this, cx| {
                        this.kind = TagButtonType::from_clamped_i32(index as i32);
                        cx.notify();
                    })
                    .ok();
                }
            });
        let rows: Vec<(&str, f32, AnyElement)> = vec![
            (
                "editor-name",
                24.0,
                TextField::new("tagName", &name)
                    .aria_label(self.tr("editor-button-name", cx))
                    .into_any_element(),
            ),
            (
                "editor-tag",
                24.0,
                TextField::new("tagText", &tag)
                    .aria_label(self.tr("editor-button-tag", cx))
                    .into_any_element(),
            ),
            ("editor-insert", 24.0, kind_box.into_any_element()),
            ("editor-icon", 26.0, self.render_icons(window, cx)),
        ];
        let labels: Vec<_> = rows
            .iter()
            .map(|(id, height, _)| {
                div()
                    .h(px(*height))
                    .flex()
                    .items_center()
                    .child(self.tr(id, cx))
            })
            .collect();
        let controls: Vec<_> = rows
            .into_iter()
            .map(|(_, _, control)| div().w(px(FIELD_WIDTH)).child(control))
            .collect();
        let grid = div()
            .flex()
            .gap(px(8.0))
            .child(
                div()
                    .flex_none()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .children(labels),
            )
            .child(div().flex().flex_col().gap(px(6.0)).children(controls));
        let content = div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "enter" && !event.keystroke.modifiers.modified() {
                    this.save(window, cx);
                    cx.stop_propagation();
                }
            }))
            .child(grid)
            .children(problem.map(|text| {
                div()
                    .w_full()
                    .max_w(px(PROBLEM_WIDTH))
                    .text_color(rgba(c.danger))
                    .child(text)
            }))
            .child(self.render_footer(window, cx));
        let (outside, escape) = (cx.weak_entity(), cx.weak_entity());
        let anchor = self.anchor.map(|mut at| {
            at.size.height -= px(Popover::GAP - ANCHOR_GAP);
            at
        });
        let title = if self.editing_index.is_some() {
            "options-edit-the-tag-button"
        } else {
            "editor-add-a-tag-button"
        };
        Popover::new("tagButtonEditor", anchor, self.tr(title, cx))
            .initial_focus(&tag.focus_handle(cx))
            .on_keep(move |_, cx| {
                outside.update(cx, |this, cx| this.dismiss(cx)).ok();
            })
            .on_revert(move |_, cx| {
                escape.update(cx, |this, cx| this.dismiss(cx)).ok();
            })
            .child(content)
            .into_any_element()
    }
}

/// Settings-dialog list controller for reordering, adding, editing, and removing custom tag buttons.
pub struct TagButtonSettingsList {
    settings: Entity<SettingsEntity>,
    settings_window: WindowId,
    model: TagButtonsModel,
    current_index: Option<usize>,
    popover: Entity<TagButtonEditorPopover>,
    _popover_sub: Subscription,
    _settings_sub: Subscription,
    pending_self_writes: usize,
}

impl EventEmitter<TagButtonsChanged> for TagButtonSettingsList {}

impl TagButtonSettingsList {
    pub fn new(
        settings: Entity<SettingsEntity>,
        i18n: Entity<I18nEntity>,
        window: WindowId,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut model = TagButtonsModel::new();
        model.load_from_settings(settings.read(cx), window);
        let popover = cx.new(|_| TagButtonEditorPopover::new(i18n));
        let _popover_sub = cx.subscribe(&popover, |this, _, event: &TagButtonEditorEvent, cx| {
            if let TagButtonEditorEvent::Saved {
                editing_index,
                button,
            } = event
            {
                let res = match editing_index {
                    Some(idx) => this.replace_button(
                        *idx,
                        button.name.clone(),
                        button.tag.clone(),
                        button.kind,
                        button.icon.clone(),
                        cx,
                    ),
                    None => this
                        .add(
                            button.name.clone(),
                            button.tag.clone(),
                            button.kind,
                            button.icon.clone(),
                            cx,
                        )
                        .map(|idx| {
                            this.current_index = Some(idx);
                        }),
                };
                if res.is_ok() {
                    cx.notify();
                }
            }
        });
        let _settings_sub =
            cx.subscribe(&settings, move |this, entity, ev: &SettingsChanged, cx| {
                if this.pending_self_writes > 0 && !ev.full_reload {
                    this.pending_self_writes -= 1;
                    return;
                }
                let prev = this.model.buttons().to_vec();
                this.model
                    .load_from_settings(entity.read(cx), this.settings_window);
                this.clamp_current_index();
                let changed = if ev.full_reload {
                    this.model.buttons() != prev.as_slice()
                } else {
                    touches_tag_button_setting(&ev.changed_ids)
                        || this.model.buttons() != prev.as_slice()
                };
                if changed {
                    cx.emit(TagButtonsChanged);
                    cx.notify();
                }
            });
        Self {
            settings,
            settings_window: window,
            model,
            current_index: None,
            popover,
            _popover_sub,
            _settings_sub,
            pending_self_writes: 0,
        }
    }

    fn clamp_current_index(&mut self) {
        if let Some(cur) = self.current_index
            && cur >= self.model.count()
        {
            self.current_index = self.model.count().checked_sub(1);
        }
    }

    pub fn reload(&mut self, window: WindowId, cx: &mut Context<Self>) {
        self.settings_window = window;
        self.model
            .load_from_settings(self.settings.read(cx), window);
        self.clamp_current_index();
        cx.notify();
    }

    pub fn count(&self) -> usize {
        self.model.count()
    }

    pub fn button(&self, index: usize) -> Option<&TagButton> {
        self.model.button(index)
    }

    pub fn buttons(&self) -> &[TagButton] {
        self.model.buttons()
    }

    pub fn current_index(&self) -> Option<usize> {
        self.current_index
    }

    pub fn set_current_index(&mut self, index: Option<usize>, cx: &mut Context<Self>) {
        self.current_index = index.filter(|&i| i < self.model.count());
        cx.notify();
    }

    pub fn popover(&self) -> &Entity<TagButtonEditorPopover> {
        &self.popover
    }

    pub fn add(
        &mut self,
        name: String,
        tag: String,
        kind: TagButtonType,
        icon: String,
        cx: &mut Context<Self>,
    ) -> Result<usize, TagButtonProblem> {
        let prev = self.pending_self_writes;
        self.pending_self_writes += 1;
        let res = self
            .model
            .add_checked(name, tag, kind, icon, &self.settings, cx);
        match res {
            Ok((idx, persisted)) => {
                if !persisted && self.pending_self_writes > prev {
                    self.pending_self_writes -= 1;
                }
                cx.emit(TagButtonsChanged);
                cx.notify();
                Ok(idx)
            }
            Err(err) => {
                if self.pending_self_writes > prev {
                    self.pending_self_writes -= 1;
                }
                Err(err)
            }
        }
    }

    pub fn replace_button(
        &mut self,
        index: usize,
        name: String,
        tag: String,
        kind: TagButtonType,
        icon: String,
        cx: &mut Context<Self>,
    ) -> Result<(), TagButtonProblem> {
        let prev = self.pending_self_writes;
        self.pending_self_writes += 1;
        let res = self
            .model
            .replace_checked(index, name, tag, kind, icon, &self.settings, cx);
        match res {
            Ok(persisted) => {
                if !persisted && self.pending_self_writes > prev {
                    self.pending_self_writes -= 1;
                }
                cx.emit(TagButtonsChanged);
                cx.notify();
                Ok(())
            }
            Err(err) => {
                if self.pending_self_writes > prev {
                    self.pending_self_writes -= 1;
                }
                Err(err)
            }
        }
    }

    pub fn replace_all(
        &mut self,
        buttons: Vec<TagButton>,
        cx: &mut Context<Self>,
    ) -> Result<(), TagButtonProblem> {
        let prev = self.pending_self_writes;
        self.pending_self_writes += 1;
        let res = self.model.replace_all_checked(buttons, &self.settings, cx);
        match res {
            Ok(persisted) => {
                if !persisted && self.pending_self_writes > prev {
                    self.pending_self_writes -= 1;
                }
                self.clamp_current_index();
                cx.emit(TagButtonsChanged);
                cx.notify();
                Ok(())
            }
            Err(err) => {
                if self.pending_self_writes > prev {
                    self.pending_self_writes -= 1;
                }
                Err(err)
            }
        }
    }

    pub fn move_item(&mut self, from: usize, to: usize, cx: &mut Context<Self>) -> bool {
        let prev = self.pending_self_writes;
        self.pending_self_writes += 1;
        if self.model.move_item(from, to, &self.settings, cx) {
            if self.current_index == Some(from) {
                self.current_index = Some(to);
            }
            cx.emit(TagButtonsChanged);
            cx.notify();
            true
        } else {
            if self.pending_self_writes > prev {
                self.pending_self_writes -= 1;
            }
            false
        }
    }

    pub fn remove(&mut self, index: usize, cx: &mut Context<Self>) -> bool {
        let prev = self.pending_self_writes;
        self.pending_self_writes += 1;
        if self.model.remove(index, &self.settings, cx) {
            self.clamp_current_index();
            cx.emit(TagButtonsChanged);
            cx.notify();
            true
        } else {
            if self.pending_self_writes > prev {
                self.pending_self_writes -= 1;
            }
            false
        }
    }

    pub fn move_up(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(cur) = self.current_index else {
            return false;
        };
        if cur == 0 {
            return false;
        }
        self.move_item(cur, cur - 1, cx)
    }

    pub fn move_down(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(cur) = self.current_index else {
            return false;
        };
        if cur + 1 >= self.model.count() {
            return false;
        }
        self.move_item(cur, cur + 1, cx)
    }

    pub fn remove_current(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(cur) = self.current_index else {
            return false;
        };
        self.remove(cur, cx)
    }
}
