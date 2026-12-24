use gpui::prelude::*;
use gpui::{
    AnyElement, App, Bounds, ClickEvent, Context, Div, FontWeight, KeyDownEvent, Pixels,
    SharedString, Window, canvas, div, px,
};
use gpui_component::input::InputState;
use hikari_shell::controls::{
    Button, CheckBox, ComboBox, ControlColours, EditableComboBox, FieldError, RADIUS, ScrollBar,
    Segment, SegmentedButtons, TextField, ToolButton, control_focus, focus_outline, rgba,
    tab_focused, with_tooltip,
};
use hikari_shell::{
    LayoutDirection, LocaleDirectionExt as _, UiFont, UiFontStyled as _, active_theme,
    colour_to_rgba, panel_padding_px, program_direction,
};
use hikari_tools::find_replace::{FindField, FindInText, FindLines, FindMatchAt, FindScope};

use super::{FindReplacePanelView, RecentField};
use crate::qt_controls::{mono_font_family, text_width};

const EDITOR_PANEL: &str = "Editor";
const WIDE: f32 = 640.0;
const GAP: f32 = 4.0;
const FOLD_WIDTH: f32 = 22.0;
const FOLD_HEIGHT: f32 = 28.0;
const COUNT_WIDTH: f32 = 64.0;
const TOOL_WIDTH: f32 = 24.0;
const TOOL_GAP: f32 = 2.0;
const BUTTON_PADDING: f32 = 12.0;
const LABEL_GAP: f32 = 8.0;
const STYLES_WIDTH: f32 = 240.0;
const OPTIONS_BAR_WIDTH: f32 = 10.0;

const SCOPES: [(FindScope, &str); 3] = [
    (FindScope::Document, "search-this-document"),
    (FindScope::OpenDocuments, "search-open-documents"),
    (FindScope::Folder, "search-folder"),
];
const FIELDS: [(FindField, &str); 4] = [
    (FindField::Text, "search-text-a0c30920"),
    (FindField::Style, "search-style"),
    (FindField::Actor, "search-actor"),
    (FindField::Effect, "search-effect"),
];
const LINES: [(FindLines, &str); 3] = [
    (FindLines::All, "search-all"),
    (FindLines::Selected, "search-selected"),
    (FindLines::FromSelection, "search-from-selected"),
];
const IN_TEXT: [(FindInText, &str); 3] = [
    (FindInText::All, "search-all-text"),
    (FindInText::OutsideTags, "search-outside-tags"),
    (FindInText::InsideTags, "search-inside-tags"),
];
const MATCH_AT: [(FindMatchAt, &str); 3] = [
    (FindMatchAt::Anywhere, "search-anywhere"),
    (FindMatchAt::Start, "search-start"),
    (FindMatchAt::End, "search-end"),
];

struct Toggle {
    id: &'static str,
    text: &'static str,
    tip: &'static str,
    on: bool,
    set: fn(&mut FindReplacePanelView, &mut Context<FindReplacePanelView>),
}

type OptionRow = (Option<&'static str>, AnyElement);

fn index_of<T: PartialEq>(choices: &[(T, &str)], value: &T) -> usize {
    choices
        .iter()
        .position(|(choice, _)| choice == value)
        .unwrap_or(0)
}

fn row(dir: LayoutDirection) -> Div {
    div().flex().flex_row_for(dir).items_center()
}

// GPUI clicks a focused button on Enter; Qt's buttons pass Enter on to the panel.
fn leave_enter_to_the_panel(event: &KeyDownEvent, window: &mut Window, _: &mut App) {
    if event.keystroke.key == "enter" {
        window.prevent_default();
    }
}

impl FindReplacePanelView {
    fn tr(&self, key: &str, cx: &App) -> SharedString {
        self.i18n.read(cx).get(key).into_owned().into()
    }

    fn wide(&self) -> bool {
        self.size.width >= px(WIDE)
    }

    fn in_folder(&self) -> bool {
        self.opts.scope == FindScope::Folder
    }

    /// The options that differ from the defaults, as the chips below the Find field name them.
    fn non_defaults(&self, cx: &App) -> Vec<SharedString> {
        let opts = &self.opts;
        let mut keys = Vec::new();
        if opts.scope != FindScope::Document {
            keys.push(SCOPES[index_of(&SCOPES, &opts.scope)].1);
        }
        if opts.field != FindField::Text {
            keys.push(FIELDS[index_of(&FIELDS, &opts.field)].1);
        }
        if opts.scope == FindScope::Document {
            match opts.lines {
                FindLines::All => {}
                FindLines::Selected => keys.push("search-selected-lines"),
                FindLines::FromSelection => keys.push("search-from-the-selection"),
            }
        }
        let mut names: Vec<SharedString> = keys.iter().map(|key| self.tr(key, cx)).collect();
        if !self.in_folder() && !opts.styles.is_empty() {
            names.push(self.styles_text().into());
        }
        let mut keys = Vec::new();
        if opts.in_text != FindInText::All {
            keys.push(IN_TEXT[index_of(&IN_TEXT, &opts.in_text)].1);
        }
        match opts.match_at {
            FindMatchAt::Anywhere => {}
            FindMatchAt::Start => keys.push("search-match-at-start"),
            FindMatchAt::End => keys.push("search-match-at-end"),
        }
        if opts.include_comments {
            keys.push("search-comments-too");
        }
        if self.in_folder() && opts.subfolders {
            keys.push("search-subfolders");
        }
        if self.in_folder() && opts.hidden_folders {
            keys.push("search-hidden-folders");
        }
        names.extend(keys.iter().map(|key| self.tr(key, cx)));
        names
    }

    fn styles_text(&self) -> String {
        self.style_names().join(", ")
    }

    pub(super) fn handle_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let keystroke = &event.keystroke;
        let mods = keystroke.modifiers;
        if mods.platform || mods.function {
            return;
        }
        let in_replace = self.has_focus(RecentField::Replace, window, cx);
        match (keystroke.key.as_str(), mods.control, mods.alt, mods.shift) {
            ("enter", true, true, false) => {
                if self.opts.replace_shown {
                    self.replace_all(cx);
                }
            }
            ("enter", false, true, false) => self.find_all(cx),
            ("enter", false, false, true) => self.find_previous(cx),
            ("enter", false, false, false) if in_replace => self.replace(cx),
            ("enter", false, false, false) => self.find_next(cx),
            ("c", false, true, false) => self.toggle_match_case(cx),
            ("r", false, true, false) => self.toggle_regex(cx),
            ("escape", false, false, false) => {
                hikari_shell::show_panel(EDITOR_PANEL, cx);
            }
            ("up" | "down", false, false, false) => {
                let field = if in_replace {
                    RecentField::Replace
                } else if self.has_focus(RecentField::Find, window, cx) {
                    RecentField::Find
                } else {
                    return;
                };
                self.step_recent(field, keystroke.key == "up", window, cx);
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    fn toggle(
        &self,
        Toggle {
            id,
            text,
            tip,
            on,
            set,
        }: Toggle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let tip = self.tr(tip, cx);
        let colours = ControlColours::active(cx);
        let roles = active_theme(cx).roles;
        let focus = control_focus(&id.into(), None, true, window, cx);
        let raised = colour_to_rgba(roles.raised());
        let ringed = tab_focused(&focus, window, cx);
        let button = div()
            .id(id)
            .role(gpui::accesskit::Role::CheckBox)
            .aria_label(tip.clone())
            .aria_toggled(if on {
                gpui::accesskit::Toggled::True
            } else {
                gpui::accesskit::Toggled::False
            })
            .track_focus(&focus)
            .relative()
            .h(px(22.0))
            .min_w(px(24.0))
            .px(px(GAP - 1.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(RADIUS))
            .border_1()
            .border_color(gpui::transparent_black())
            .text_size(px(11.0))
            .font_weight(FontWeight::BOLD)
            .text_color(colour_to_rgba(if on {
                roles.text()
            } else {
                roles.muted()
            }))
            .when(on, |d| {
                d.bg(colour_to_rgba(roles.select()))
                    .border_color(rgba(colours.accent))
            })
            .when(!on, |d| d.hover(move |s| s.bg(raised)))
            .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                if !event.is_keyboard() {
                    set(this, cx);
                }
            }))
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "space" && !event.keystroke.modifiers.modified() {
                    cx.stop_propagation();
                    set(this, cx);
                }
            }))
            .when(ringed, |d| d.child(focus_outline(RADIUS, 1.0, &colours)))
            .child(text);
        with_tooltip(button, Some(tip))
    }

    fn find_row_buttons(&self, cx: &mut Context<Self>) -> Div {
        let roles = active_theme(cx).roles;
        let off = !self.find_enabled();
        let count = self.count_text(cx);
        let none = count == self.tr("search-no-matches", cx);
        let non_defaults = !self.non_defaults(cx).is_empty() && !self.options_shown;
        let dir = program_direction(cx);
        row(dir)
            .justify_end()
            .gap(px(TOOL_GAP))
            .when(!self.in_folder(), |d| {
                d.child(
                    div()
                        .id("findCount")
                        .role(gpui::accesskit::Role::Label)
                        .aria_label(self.spoken_count(cx))
                        .min_w(px(COUNT_WIDTH))
                        .flex()
                        .justify_center()
                        .text_color(colour_to_rgba(if none {
                            roles.danger()
                        } else {
                            roles.muted()
                        }))
                        .child(count),
                )
                .child(
                    ToolButton::new(
                        "findPreviousButton",
                        "match-previous",
                        self.tr("search-find-previous", cx),
                    )
                    .disabled(off)
                    .on_click(cx.listener(|this, _, _, cx| this.find_previous(cx))),
                )
                .child(
                    ToolButton::new("findButton", "match-next", self.tr("search-find-next", cx))
                        .disabled(off)
                        .on_click(cx.listener(|this, _, _, cx| this.find_next(cx))),
                )
            })
            .child(
                ToolButton::new(
                    "findAllButton",
                    "find-in-files",
                    self.tr("search-find-all", cx),
                )
                .disabled(off)
                .on_click(cx.listener(|this, _, _, cx| this.find_all(cx))),
            )
            .child(
                div()
                    .relative()
                    .child(
                        ToolButton::new(
                            "findOptionsButton",
                            "filter",
                            self.tr("search-options", cx),
                        )
                        .checked(self.options_shown)
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_options(cx))),
                    )
                    .when(non_defaults, |d| {
                        d.child(
                            div()
                                .absolute()
                                .top(px(3.0))
                                .end_for(dir, px(3.0))
                                .size(px(6.0))
                                .rounded(px(3.0))
                                .bg(colour_to_rgba(roles.accent())),
                        )
                    }),
            )
    }

    fn replace_labels(&self, cx: &App) -> Vec<SharedString> {
        if !self.in_folder() {
            return vec![
                self.tr("search-replace", cx),
                self.tr("search-replace-all", cx),
            ];
        }
        let label = match self.files_in_results() {
            Some(files) => {
                let mut args = hikari_i18n::FluentArgs::new();
                args.set("count", files as i64);
                self.i18n.read(cx).format("search-replace-in-file-s", &args)
            }
            None => return vec![self.tr("search-replace-in-files-55c51610", cx)],
        };
        vec![label.into()]
    }

    fn replace_row_buttons(&self, cx: &mut Context<Self>) -> Div {
        let off = !self.find_enabled();
        let mut labels = self.replace_labels(cx).into_iter();
        let mut next = || labels.next().unwrap_or_default();
        let buttons = row(program_direction(cx)).justify_end().gap(px(GAP));
        if self.in_folder() {
            return buttons.child(
                Button::new("replaceInFilesButton", next())
                    .danger()
                    .disabled(off)
                    .on_click(cx.listener(|this, _, _, cx| this.replace_all(cx))),
            );
        }
        buttons
            .child(
                Button::new("replaceNextButton", next())
                    .disabled(off)
                    .on_click(cx.listener(|this, _, _, cx| this.replace(cx))),
            )
            .child(
                Button::new("replaceAllButton", next())
                    .disabled(off)
                    .on_click(cx.listener(|this, _, _, cx| this.replace_all(cx))),
            )
    }

    /// The width both button groups share in the wide layout, so both fields end together.
    fn buttons_column(&self, window: &mut Window, cx: &mut Context<Self>) -> Pixels {
        let count = self.count_text(cx);
        let labels = if self.opts.replace_shown {
            self.replace_labels(cx)
        } else {
            Vec::new()
        };
        let mut width_of = |text: &SharedString| text_width(text, FontWeight::NORMAL, window, cx);
        let find = if self.in_folder() {
            px(2.0 * TOOL_WIDTH + TOOL_GAP)
        } else {
            width_of(&count).max(px(COUNT_WIDTH)) + px(4.0 * (TOOL_WIDTH + TOOL_GAP))
        };
        let gaps = px(GAP * labels.len().saturating_sub(1) as f32);
        let replace = labels.iter().fold(gaps, |sum, label| {
            sum + width_of(label) + px(2.0 * BUTTON_PADDING)
        });
        find.max(replace)
    }

    fn text_field(
        &self,
        id: &'static str,
        state: &gpui::Entity<InputState>,
        label: SharedString,
        cx: &App,
    ) -> TextField {
        let field = TextField::new(id, state).aria_label(label);
        if self.opts.regex {
            field.font(mono_font_family(cx), UiFont::current(cx).size.into())
        } else {
            field
        }
    }

    fn rows(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let dir = program_direction(cx);
        let wide = self.wide();
        let column = wide.then(|| self.buttons_column(window, cx));
        let fields = self.fields(window, cx);
        let toggles = row(dir)
            .gap(px(TOOL_GAP))
            .child(self.toggle(
                Toggle {
                    id: "findMatchCase",
                    text: "Aa",
                    tip: "search-match-case",
                    on: self.opts.match_case,
                    set: Self::toggle_match_case,
                },
                window,
                cx,
            ))
            .child(self.toggle(
                Toggle {
                    id: "findRegex",
                    text: ".*",
                    tip: "search-regular-expression",
                    on: self.opts.regex,
                    set: Self::toggle_regex,
                },
                window,
                cx,
            ));
        let find = self
            .text_field("findText", &fields.find, self.tr("search-find", cx), cx)
            .error(!self.pattern_error.is_empty())
            .strong_border()
            .height(f32::from(UiFont::label_height(cx)) + 6.0)
            .trailing(toggles, 56.0);
        let shown = self.opts.replace_shown;
        let fold = ToolButton::new(
            "findReplaceToggle",
            if shown {
                "chevron-down"
            } else {
                "chevron-right"
            },
            self.tr("search-show-replace", cx),
        )
        .tip(self.tr(
            if shown {
                "search-hide-replace"
            } else {
                "search-show-replace"
            },
            cx,
        ))
        .side(FOLD_WIDTH)
        .height(FOLD_HEIGHT)
        .icon_size(FOLD_WIDTH - 12.0)
        .checked(shown)
        .on_click(cx.listener(|this, _, _, cx| {
            this.opts.replace_shown = !this.opts.replace_shown;
            cx.notify();
        }));
        let indented = |content: Div| {
            row(dir)
                .gap(px(GAP))
                .child(div().w(px(FOLD_WIDTH)).flex_none())
                .child(content.flex_1().min_w_0())
        };
        let field_box = |field: TextField| div().flex_1().min_w(px(120.0)).child(field);
        let buttons = self.find_row_buttons(cx);
        let mut rows = div().flex().flex_col().gap(px(GAP));
        let find_row = row(dir)
            .gap(px(GAP))
            .child(div().w(px(FOLD_WIDTH)).flex_none().child(fold))
            .child(field_box(find));
        let error = (!self.pattern_error.is_empty()).then(|| {
            indented(div().child(FieldError::new(
                "findPatternError",
                self.pattern_error.clone(),
            )))
        });
        rows = match column {
            Some(column) => rows
                .child(find_row.child(buttons.flex_none().w(column)))
                .children(error),
            None => rows
                .child(find_row)
                .children(error)
                .child(indented(buttons)),
        };
        let chips = self.non_defaults(cx);
        if !self.options_shown && !chips.is_empty() {
            rows = rows.child(indented(self.chips(chips, cx)));
        }
        if !shown {
            return rows;
        }
        let replace = self.text_field(
            "findReplaceText",
            &fields.replace,
            self.tr("search-replace-with", cx),
            cx,
        );
        let buttons = self.replace_row_buttons(cx);
        match column {
            Some(column) => rows.child(indented(
                row(dir)
                    .gap(px(GAP))
                    .child(field_box(replace))
                    .child(buttons.flex_none().w(column)),
            )),
            None => rows
                .child(indented(div().child(replace)))
                .child(indented(buttons)),
        }
    }

    fn chips(&self, names: Vec<SharedString>, cx: &App) -> Div {
        let roles = active_theme(cx).roles;
        let chips = names.into_iter().map(|name| {
            div()
                .px(px(7.0))
                .rounded_full()
                .border_1()
                .border_color(colour_to_rgba(roles.line()))
                .bg(colour_to_rgba(roles.raised()))
                .child(name)
        });
        div().child(
            div()
                .id("findOptionChips")
                .role(gpui::accesskit::Role::Group)
                .aria_label(self.tr("search-options-that-differ-from-the", cx))
                .flex()
                .flex_row_for(program_direction(cx))
                .flex_wrap()
                .gap(px(6.0))
                .children(chips),
        )
    }

    fn segments<T: Copy + PartialEq + 'static>(
        &self,
        id: &'static str,
        label: &str,
        choices: &'static [(T, &'static str)],
        current: T,
        set: fn(&mut Self, T, &mut Context<Self>),
        cx: &Context<Self>,
    ) -> AnyElement {
        let panel = cx.weak_entity();
        let segments = choices
            .iter()
            .map(|(_, key)| Segment::new(self.tr(key, cx)))
            .collect();
        row(program_direction(cx))
            .child(
                SegmentedButtons::new(id, segments, index_of(choices, &current))
                    .aria_label(self.tr(label, cx))
                    .on_activate(move |index, _, cx| {
                        let _ = panel.update(cx, |this, cx| set(this, choices[index].0, cx));
                    }),
            )
            .into_any_element()
    }

    fn option_check(
        &self,
        id: &'static str,
        label: &str,
        on: bool,
        set: fn(&mut Self, bool, &mut Context<Self>),
        cx: &Context<Self>,
    ) -> CheckBox {
        let panel = cx.weak_entity();
        CheckBox::new(id, self.tr(label, cx))
            .checked(on)
            .on_toggle(move |on, _, cx| {
                let _ = panel.update(cx, |this, cx| set(this, on, cx));
            })
    }

    fn scope_choice(&self, wide: bool, cx: &Context<Self>) -> AnyElement {
        if wide {
            return self.segments(
                "findScope",
                "search-search-in",
                &SCOPES,
                self.opts.scope,
                Self::set_scope,
                cx,
            );
        }
        let panel = cx.weak_entity();
        let names = SCOPES.iter().map(|(_, key)| self.tr(key, cx)).collect();
        ComboBox::new(
            "findScopeList",
            names,
            Some(index_of(&SCOPES, &self.opts.scope)),
        )
        .aria_label(self.tr("search-search-in", cx))
        .on_select(move |index, _, cx| {
            let _ = panel.update(cx, |this, cx| this.set_scope(SCOPES[index].0, cx));
        })
        .into_any_element()
    }

    fn recent_box(
        &self,
        id: &'static str,
        state: &gpui::Entity<InputState>,
        label: &str,
        recent: &[Vec<u8>],
        set: fn(&mut Self, &str, &mut Context<Self>),
        cx: &Context<Self>,
    ) -> EditableComboBox {
        let entries: Vec<SharedString> = recent
            .iter()
            .map(|entry| String::from_utf8_lossy(entry).into_owned().into())
            .collect();
        let panel = cx.weak_entity();
        let picked = entries.clone();
        EditableComboBox::new(id, state, entries)
            .aria_label(self.tr(label, cx))
            .on_select(move |index, _, cx| {
                let _ = panel.update(cx, |this, cx| set(this, &picked[index], cx));
            })
    }

    fn folder_options(&mut self, window: &mut Window, cx: &mut Context<Self>) -> [OptionRow; 3] {
        let fields = self.fields(window, cx);
        let recent = self.engine.recent();
        let dir = program_direction(cx);
        let folder = row(dir)
            .gap(px(5.0))
            .child(div().flex_1().min_w_0().child(self.recent_box(
                "findFolder",
                &fields.folder,
                "search-folder",
                &recent.paths,
                Self::set_folder,
                cx,
            )))
            .child(
                ToolButton::new(
                    "findChooseFolder",
                    "folder-open",
                    self.tr("search-choose-folder-0b50a2ac", cx),
                )
                .on_click(cx.listener(|this, _, _, cx| this.choose_folder(cx))),
            );
        let files = with_tooltip(
            div().id("findFiltersTip").child(self.recent_box(
                "findFilters",
                &fields.filters,
                "search-files",
                &recent.filters,
                Self::set_filters,
                cx,
            )),
            Some(self.tr("search-file-patterns-separated-by-semicolons", cx)),
        );
        let checks = row(dir)
            .gap(px(5.0))
            .child(self.option_check(
                "findSubfolders",
                "search-subfolders",
                self.opts.subfolders,
                Self::set_subfolders,
                cx,
            ))
            .child(self.option_check(
                "findHiddenFolders",
                "search-hidden-folders",
                self.opts.hidden_folders,
                Self::set_hidden_folders,
                cx,
            ));
        [
            (Some("search-folder"), folder.into_any_element()),
            (Some("search-files"), files.into_any_element()),
            (None, checks.into_any_element()),
        ]
    }

    fn styles_button(&self, wide: bool, cx: &mut Context<Self>) -> AnyElement {
        let text = if self.opts.styles.is_empty() {
            self.tr("search-all-styles", cx)
        } else {
            self.styles_text().into()
        };
        let anchor = self.styles_anchor.clone();
        div()
            .relative()
            .flex()
            .flex_col()
            .when(wide, |d| d.w(px(STYLES_WIDTH)))
            .when(wide && program_direction(cx).is_rtl(), |d| d.ml_auto())
            .child(
                Button::new("findStyles", text)
                    .aria_label(self.tr("search-styles", cx))
                    .elide()
                    .on_click(cx.listener(|this, _, window, cx| this.choose_styles(window, cx))),
            )
            .child(
                canvas(
                    move |bounds, _, _| anchor.set(Some(bounds)),
                    |_, _, _, _| {},
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            )
            .into_any_element()
    }

    fn options(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let dir = program_direction(cx);
        let wide = self.wide();
        let mut options: Vec<OptionRow> =
            vec![(Some("search-search-in"), self.scope_choice(wide, cx))];
        if self.in_folder() {
            options.extend(self.folder_options(window, cx));
        }
        options.push((
            Some("search-field"),
            self.segments(
                "findField",
                "search-field",
                &FIELDS,
                self.opts.field,
                Self::set_field,
                cx,
            ),
        ));
        if self.opts.scope == FindScope::Document {
            options.push((
                Some("search-lines"),
                self.segments(
                    "findLines",
                    "search-lines",
                    &LINES,
                    self.opts.lines,
                    Self::set_lines,
                    cx,
                ),
            ));
        }
        if !self.in_folder() {
            options.push((Some("search-styles"), self.styles_button(wide, cx)));
        }
        options.push((
            Some("search-in-text"),
            self.segments(
                "findInText",
                "search-in-text",
                &IN_TEXT,
                self.opts.in_text,
                Self::set_in_text,
                cx,
            ),
        ));
        options.push((
            Some("search-match-at"),
            self.segments(
                "findMatchAt",
                "search-match-at",
                &MATCH_AT,
                self.opts.match_at,
                Self::set_match_at,
                cx,
            ),
        ));
        options.push((
            None,
            row(dir)
                .child(self.option_check(
                    "findIncludeComments",
                    "search-include-comments",
                    self.opts.include_comments,
                    Self::set_include_comments,
                    cx,
                ))
                .into_any_element(),
        ));
        let labels: Vec<Option<SharedString>> = options
            .iter()
            .map(|(key, _)| key.map(|key| self.tr(key, cx)))
            .collect();
        let label_width = labels.iter().flatten().fold(px(0.0), |widest, label| {
            widest.max(text_width(label, FontWeight::NORMAL, window, cx))
        });
        let muted = colour_to_rgba(active_theme(cx).roles.muted());
        let rows = labels
            .into_iter()
            .zip(options)
            .map(|(label, (_, control))| {
                let name =
                    label.map(|label| div().text_align_for(dir).text_color(muted).child(label));
                if wide {
                    row(dir)
                        .gap(px(LABEL_GAP))
                        .child(div().w(label_width).flex_none().children(name))
                        .child(div().flex_1().min_w_0().child(control))
                } else {
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .children(name)
                        .child(control)
                }
            });
        let beside_results = self.results_pane_visible() && !wide;
        div()
            .relative()
            .flex()
            .flex_col()
            .ms_for(dir, px(FOLD_WIDTH + GAP))
            .pe_for(dir, px(OPTIONS_BAR_WIDTH))
            .min_h_0()
            .when(beside_results, |d| {
                d.flex_none().max_h(self.size.height * 0.45)
            })
            .when(!beside_results, |d| d.flex_1())
            .child(
                div()
                    .id("findOptions")
                    .min_h_0()
                    .overflow_scroll()
                    .track_scroll(&self.options_scroll)
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(if wide { 6.0 } else { 2.0 }))
                            .children(rows),
                    ),
            )
            .child(ScrollBar::vertical("findOptionsBar", &self.options_scroll).at_edge())
            .into_any_element()
    }

    fn follow_size(&self, cx: &Context<Self>) -> impl IntoElement {
        let panel = cx.weak_entity();
        let known = self.size;
        canvas(
            move |bounds: Bounds<Pixels>, _, cx| {
                if bounds.size != known {
                    cx.defer(move |cx| {
                        let _ = panel.update(cx, |this, cx| {
                            this.size = bounds.size;
                            cx.notify();
                        });
                    });
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
    }
}

impl Render for FindReplacePanelView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.follow_focus(window, cx);
        self.recount_while_shown(cx);
        if std::mem::take(&mut self.texts_are_old) {
            self.show_texts(window, cx);
        }
        let wide = self.wide();
        let results = self.results_pane_visible();
        let half = self.size.width * 0.5;
        let controls = div()
            .flex()
            .flex_col()
            .gap(px(GAP))
            .m(panel_padding_px())
            .child(self.rows(window, cx))
            .when(self.options_shown, |d| d.child(self.options(window, cx)))
            .map(|d| match (wide, results) {
                (true, true) => d
                    .flex_grow(1.0)
                    .flex_basis(half.min(px(460.0)))
                    .max_w(half.max(px(380.0)))
                    .min_w_0(),
                (_, false) => d.flex_1().min_h_0(),
                (false, true) => d.flex_none(),
            });
        let styles = self.styles_chooser.clone();
        div()
            .id("search-tool")
            .track_focus(&self.focus_handle)
            .capture_key_down(leave_enter_to_the_panel)
            .on_key_down(cx.listener(Self::handle_key))
            .relative()
            .flex()
            .map(|d| {
                if wide && results {
                    d.flex_row_for(program_direction(cx))
                } else {
                    d.flex_col()
                }
            })
            .size_full()
            .ui_font(cx)
            .text_color(colour_to_rgba(active_theme(cx).roles.text()))
            .child(self.follow_size(cx))
            .child(controls)
            .when(results, |d| d.child(self.results_pane(!wide, cx)))
            .children(styles)
    }
}
