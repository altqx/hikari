use gpui::{
    App, Context, Entity, EventEmitter, MouseButton, Render, SharedString, Subscription, Window,
    div, prelude::*, px,
};
use hikari_a11y::ControlA11yExt as _;
use hikari_editor_core::{
    MAX_TAG_BUTTONS, TAG_BUTTON_ICON_ROLES, TagButton, TagButtonProblem, TagButtonType,
    is_known_tag_button_icon, validate_tag_button,
};
use hikari_settings::{SettingValue, WindowId, ids};
use hikari_shell::{
    I18nEntity, LocaleChanged, LocaleDirectionExt as _, SettingsChanged, SettingsEntity,
    active_theme, colour_to_rgba,
};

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

/// Interactive popover view for adding or editing a custom tag button.
pub struct TagButtonEditorPopover {
    i18n: Entity<I18nEntity>,
    editing_index: Option<usize>,
    name: String,
    tag: String,
    kind: TagButtonType,
    icon: String,
    open: bool,
    _i18n_sub: Option<Subscription>,
}

impl EventEmitter<TagButtonEditorEvent> for TagButtonEditorPopover {}

impl TagButtonEditorPopover {
    pub fn new(i18n: Entity<I18nEntity>) -> Self {
        Self {
            i18n,
            editing_index: None,
            name: String::new(),
            tag: String::new(),
            kind: TagButtonType::AtCaret,
            icon: String::new(),
            open: false,
            _i18n_sub: None,
        }
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn editing_index(&self) -> Option<usize> {
        self.editing_index
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn tag(&self) -> &str {
        &self.tag
    }

    pub fn kind(&self) -> TagButtonType {
        self.kind
    }

    pub fn icon(&self) -> &str {
        &self.icon
    }

    pub fn preview_label(&self) -> &str {
        if self.name.is_empty() {
            &self.tag
        } else {
            &self.name
        }
    }

    pub fn open_for_add(&mut self, cx: &mut Context<Self>) {
        self.editing_index = None;
        self.name.clear();
        self.tag.clear();
        self.kind = TagButtonType::AtCaret;
        self.icon.clear();
        self.open = true;
        cx.notify();
    }

    pub fn open_for_edit(&mut self, index: usize, button: &TagButton, cx: &mut Context<Self>) {
        self.editing_index = Some(index);
        self.name = button.name.clone();
        self.tag = button.tag.clone();
        self.kind = button.kind;
        self.icon = button.icon.clone();
        self.open = true;
        cx.notify();
    }

    pub fn close(&mut self, cx: &mut Context<Self>) {
        if self.open {
            self.open = false;
            cx.emit(TagButtonEditorEvent::Cancelled);
            cx.notify();
        }
    }

    pub fn set_name(&mut self, name: impl Into<String>, cx: &mut Context<Self>) {
        self.name = name.into();
        cx.notify();
    }

    pub fn set_tag(&mut self, tag: impl Into<String>, cx: &mut Context<Self>) {
        self.tag = tag.into();
        cx.notify();
    }

    pub fn set_kind(&mut self, kind: TagButtonType, cx: &mut Context<Self>) {
        self.kind = kind;
        cx.notify();
    }

    pub fn set_icon(&mut self, icon: impl Into<String>, cx: &mut Context<Self>) {
        self.icon = icon.into();
        cx.notify();
    }

    pub fn problem(&self) -> Option<TagButtonProblem> {
        validate_tag_button(&self.tag, self.kind).err()
    }

    pub fn can_save(&self) -> bool {
        self.problem().is_none()
    }

    pub fn try_save(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.open || !self.can_save() {
            return false;
        }
        let button = TagButton {
            name: self.name.clone(),
            tag: self.tag.clone(),
            kind: self.kind,
            icon: self.icon.clone(),
        };
        let editing_index = self.editing_index;
        self.open = false;
        cx.emit(TagButtonEditorEvent::Saved {
            editing_index,
            button,
        });
        cx.notify();
        true
    }
}

impl Render for TagButtonEditorPopover {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.open {
            return div().id("tag-button-editor-popover-closed");
        }
        let theme = active_theme(cx);
        let roles = theme.roles;
        let title = SharedString::from(
            self.i18n
                .read(cx)
                .get("editor-add-a-tag-button")
                .into_owned(),
        );
        let problem = self.problem();
        let can_save = problem.is_none();
        let preview = SharedString::from(self.preview_label().to_owned());

        let mut icons_row = div().flex().flex_wrap().gap_1();
        for &role in TAG_BUTTON_ICON_ROLES {
            let selected = self.icon == role;
            let role_str = role.to_owned();
            icons_row = icons_row.child(
                div()
                    .id(SharedString::from(format!("tag-icon-{role}")))
                    .px_1()
                    .py(px(2.0))
                    .rounded(px(3.0))
                    .bg(colour_to_rgba(if selected {
                        roles.select()
                    } else {
                        roles.control()
                    }))
                    .a11y_button(role)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            this.set_icon(role_str.clone(), cx);
                        }),
                    )
                    .child(role),
            );
        }

        div()
            .id("tag-button-editor-popover")
            .flex()
            .flex_col()
            .gap_2()
            .p_2()
            .rounded(px(6.0))
            .bg(colour_to_rgba(roles.raised()))
            .border_1()
            .border_color(colour_to_rgba(roles.line()))
            .text_color(colour_to_rgba(roles.text()))
            .child(div().text_sm().child(title))
            .child(div().text_xs().child(SharedString::from(self.name.clone())))
            .child(div().text_xs().child(SharedString::from(self.tag.clone())))
            .child(icons_row)
            .child(
                div()
                    .id("tag-button-preview")
                    .px_2()
                    .py(px(2.0))
                    .rounded(px(4.0))
                    .bg(colour_to_rgba(roles.control()))
                    .child(preview),
            )
            .when(problem.is_some(), |this| {
                this.child(
                    div()
                        .id("tag-button-problem")
                        .text_xs()
                        .text_color(colour_to_rgba(roles.danger()))
                        .child(SharedString::from(format!("{problem:?}"))),
                )
            })
            .child({
                if self._i18n_sub.is_none() {
                    self._i18n_sub =
                        Some(cx.subscribe(&self.i18n, |_, _, _: &LocaleChanged, cx| {
                            cx.notify();
                        }));
                }
                let (dir, save_label, cancel_label) = {
                    let i18n = self.i18n.read(cx);
                    (
                        i18n.direction(),
                        SharedString::from(i18n.get("editor-save").into_owned()),
                        SharedString::from(i18n.get("editor-cancel").into_owned()),
                    )
                };
                div()
                    .flex()
                    .flex_row_for(dir)
                    .gap_2()
                    .child(
                        div()
                            .id("tag-button-save")
                            .px_2()
                            .py_1()
                            .rounded(px(4.0))
                            .bg(colour_to_rgba(if can_save {
                                roles.accent()
                            } else {
                                roles.disabled()
                            }))
                            .a11y_button(save_label.clone())
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    this.try_save(cx);
                                }),
                            )
                            .child(save_label),
                    )
                    .child(
                        div()
                            .id("tag-button-cancel")
                            .px_2()
                            .py_1()
                            .rounded(px(4.0))
                            .bg(colour_to_rgba(roles.control()))
                            .a11y_button(cancel_label.clone())
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    this.close(cx);
                                }),
                            )
                            .child(cancel_label),
                    )
            })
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

    pub fn open_add(&mut self, cx: &mut Context<Self>) {
        if !self.model.is_full() {
            self.popover.update(cx, |p, cx| p.open_for_add(cx));
        }
    }
}

impl Render for TagButtonSettingsList {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = active_theme(cx);
        let roles = theme.roles;
        let mut list = div().flex().flex_col().gap_1();
        for (idx, button) in self.model.buttons().iter().enumerate() {
            let selected = self.current_index == Some(idx);
            let label = SharedString::from(tag_button_accessible_name(button).to_owned());
            list = list.child(
                div()
                    .id(("settings-tag-button-row", idx))
                    .px_2()
                    .py_1()
                    .rounded(px(4.0))
                    .bg(colour_to_rgba(if selected {
                        roles.select()
                    } else {
                        roles.panel()
                    }))
                    .a11y_button(label.clone())
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            this.set_current_index(Some(idx), cx);
                        }),
                    )
                    .child(label),
            );
        }
        div()
            .id("settings-tag-button-list")
            .flex()
            .flex_col()
            .gap_2()
            .child(list)
            .child(self.popover.clone())
    }
}
