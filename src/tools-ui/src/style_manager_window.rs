use gpui_component::input::{InputEvent, InputState};
use hikari_shell::controls::{
    Button, CheckBox, ComboBox, FieldAlign, TextField, ToolButton, int_input, with_tooltip,
};
use std::cell::Cell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyElement, App, AppContext as _, Bounds, ClickEvent, Context, Entity, Focusable as _,
    FontWeight, Global, IntoElement, ParentElement as _, Pixels, Render, RenderImage, SharedString,
    Styled as _, Subscription, Window, anchored, canvas, deferred, div, img, point, prelude::*, px,
    size,
};
use hikari_a11y::ControlA11yExt as _;
use hikari_editor_core::colour::PALETTE_COLOURS;
use hikari_i18n::{FluentArgs, FluentValue};
use hikari_shell::{
    ActiveDocumentChanged, CommandError, ContextMenuHost, DialogButton, DialogButtonRole,
    DialogHost, DialogSpec, Keymap, KeymapHandle, NoticeSeverity, ServiceRegistryGlobal,
    SettingsHandle, ToastHandle, ToastLevel, TypeRole, UiFont, WorkspaceHandle, active_theme,
    colour_to_rgba, document_settings_window,
};
use hikari_subtitle::{Colour as StyleColour, StyleValues};
use hikari_theme::{Colour, Roles};
use hikari_tools::style_manager::{
    StyleList, StyleMove, compare_styles, copy_style_changes, document_styles, set_document_styles,
    style_field,
};

use crate::dialog_window::{
    DialogLayout, DialogWindowSpec, open_dialog_handle, open_dialog_window,
};
use crate::qt_controls::{RADIUS, icon, role_px};
use crate::style_manager_panel::{StyleColourSlot, StyleManagerView};
use crate::style_preview::StylePreviewer;
use crate::style_row::{RowData, RowMarks, StyleRowOptions, missing_font, rgb, style_row};

pub const STYLE_MANAGER_DIALOG_ID: &str = "styleManager";
const WIDTH: f32 = 1021.0;
const HEIGHT: f32 = 630.0;
const PREVIEW_HEIGHT: f32 = 116.0;
const BORDER_CODES: [i32; 3] = [1, 3, 4];
const ALIGNMENTS: [&[u8]; 9] = [b"7", b"8", b"9", b"4", b"5", b"6", b"1", b"2", b"3"];
const ALIGNMENT_TIPS: [&str; 9] = [
    "styles-top-left",
    "styles-top",
    "styles-top-right",
    "styles-left",
    "styles-middle",
    "styles-right",
    "styles-bottom-left",
    "styles-bottom",
    "styles-bottom-right",
];
const ENCODINGS: [&str; 20] = [
    "styles-1-detect-text-direction-libass",
    "styles-0-ansi",
    "styles-1-default",
    "styles-2-symbol",
    "styles-77-mac",
    "styles-128-japanese",
    "styles-129-hangul",
    "styles-130-johab",
    "styles-134-chinese-gb2312",
    "styles-135-chinese-big5",
    "styles-161-greek",
    "styles-162-turkish",
    "styles-163-vietnamese",
    "styles-177-hebrew",
    "styles-178-arabic",
    "styles-186-baltic",
    "styles-204-russian",
    "styles-222-thai",
    "styles-238-central-european-polish",
    "styles-255-oem",
];
const COLOUR_SLOTS: [StyleColourSlot; 4] = [
    StyleColourSlot::Primary,
    StyleColourSlot::Secondary,
    StyleColourSlot::Outline,
    StyleColourSlot::Back,
];
const COLOUR_LABELS: [(&str, u32); 4] = [
    ("styles-primary", style_field::PRIMARY),
    ("styles-secondary", style_field::SECONDARY),
    ("styles-border-8b15f1bb", style_field::OUTLINE),
    ("styles-shadow-8c38fec2", style_field::SHADOW),
];
const EMPHASIS_FIELDS: u32 =
    style_field::BOLD | style_field::ITALIC | style_field::UNDERLINE | style_field::STRIKE_OUT;

pub struct StyleCatalogDir(pub PathBuf);

impl Global for StyleCatalogDir {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NumberField {
    Size,
    Outline,
    Shadow,
    ScaleX,
    ScaleY,
    Angle,
    Spacing,
    MarginLeft,
    MarginRight,
    MarginVertical,
}

const NUMBER_FIELDS: [NumberField; 10] = [
    NumberField::Size,
    NumberField::Outline,
    NumberField::Shadow,
    NumberField::ScaleX,
    NumberField::ScaleY,
    NumberField::Angle,
    NumberField::Spacing,
    NumberField::MarginLeft,
    NumberField::MarginRight,
    NumberField::MarginVertical,
];

impl NumberField {
    fn value(self, style: &mut StyleValues) -> &mut Vec<u8> {
        match self {
            Self::Size => &mut style.fontsize,
            Self::Outline => &mut style.outline_width,
            Self::Shadow => &mut style.shadow,
            Self::ScaleX => &mut style.scale_x,
            Self::ScaleY => &mut style.scale_y,
            Self::Angle => &mut style.angle,
            Self::Spacing => &mut style.spacing,
            Self::MarginLeft => &mut style.margin_left,
            Self::MarginRight => &mut style.margin_right,
            Self::MarginVertical => &mut style.margin_vertical,
        }
    }

    fn unit(self) -> &'static str {
        match self {
            Self::ScaleX | Self::ScaleY => "%",
            Self::Angle => "°",
            _ => "",
        }
    }

    fn id(self) -> &'static str {
        match self {
            Self::Size => "styleSize",
            Self::Outline => "styleOutline",
            Self::Shadow => "styleShadow",
            Self::ScaleX => "styleScaleX",
            Self::ScaleY => "styleScaleY",
            Self::Angle => "styleAngle",
            Self::Spacing => "styleSpacing",
            Self::MarginLeft => "styleMarginLeft",
            Self::MarginRight => "styleMarginRight",
            Self::MarginVertical => "styleMarginVertical",
        }
    }

    fn label_key(self) -> &'static str {
        match self {
            Self::Size => "styles-size-2c6d3760",
            Self::Outline => "styles-border-8b15f1bb",
            Self::Shadow => "styles-shadow-8c38fec2",
            Self::ScaleX => "styles-scale-x",
            Self::ScaleY => "styles-scale-y",
            Self::Angle => "styles-angle-872de9d9",
            Self::Spacing => "styles-spacing-103be71b",
            Self::MarginLeft => "styles-left-margin",
            Self::MarginRight => "styles-right-margin",
            Self::MarginVertical => "styles-vertical-margin",
        }
    }
}

fn colour_of(style: &mut StyleValues, slot: StyleColourSlot) -> &mut StyleColour {
    match slot {
        StyleColourSlot::Primary => &mut style.primary,
        StyleColourSlot::Secondary => &mut style.secondary,
        StyleColourSlot::Outline => &mut style.outline,
        StyleColourSlot::Back => &mut style.back,
    }
}

fn hex(colour: StyleColour) -> String {
    format!(
        "#{:02X}{:02X}{:02X}",
        colour.r.clamp(0, 255),
        colour.g.clamp(0, 255),
        colour.b.clamp(0, 255)
    )
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

pub(crate) struct Widgets {
    filter: Entity<InputState>,
    name: Entity<InputState>,
    sample: Entity<InputState>,
    font: Entity<hikari_shell::FontFamilyBoxView>,
    numbers: Vec<Entity<InputState>>,
    alphas: Vec<Entity<InputState>>,
}

#[derive(Default)]
pub(crate) struct WindowUi {
    widgets: Option<Widgets>,
    subs: Vec<Subscription>,
    preview: Option<Arc<RenderImage>>,
    preview_key: Option<(StyleValues, String, u32)>,
    preview_width: f32,
    previewer: Option<StylePreviewer>,
    colour_popup: Option<StyleColourSlot>,
    problem: Option<String>,
    messages: Option<Entity<DialogHost>>,
    context_menu: Option<Entity<ContextMenuHost>>,
    unsaved_step: Option<StyleStep>,
    rename_lines: bool,
    loading: bool,
    editor_scroll: gpui::ScrollHandle,
    font_catalog_bar: Option<hikari_shell::FontCatalogBarHandle>,
    font_catalog_bar_built: bool,
    list_focus: Option<[gpui::FocusHandle; 2]>,
    more_button_bounds: [Rc<Cell<Bounds<Pixels>>>; 2],
    initial_focus_given: bool,
}

/// What takes the Style manager away from the style being edited.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StyleStep {
    Choose {
        store: bool,
        row: usize,
        name_focus: bool,
    },
    New {
        store: bool,
    },
    Duplicate {
        store: bool,
        row: Option<usize>,
    },
    CopyAcross {
        to_store: bool,
        row: Option<usize>,
    },
    ChooseCatalog {
        name: String,
        tier: String,
    },
    DeleteUnused,
    FollowDocument,
}

impl StyleStep {
    fn choose(store: bool, row: usize) -> Self {
        Self::Choose {
            store,
            row,
            name_focus: false,
        }
    }
}

impl StyleManagerView {
    fn t(&self, key: &str, cx: &App) -> SharedString {
        SharedString::from(self.i18n.read(cx).get(key).into_owned())
    }

    fn tf(&self, key: &str, args: &[(&str, FluentValue<'static>)], cx: &App) -> SharedString {
        let mut fluent = FluentArgs::new();
        for (name, value) in args {
            fluent.set(*name, value.clone());
        }
        SharedString::from(self.i18n.read(cx).format(key, &fluent))
    }

    fn window_widgets(&mut self, window: &mut Window, cx: &mut Context<Self>) -> &Widgets {
        if self.ui.widgets.is_none() {
            let filter_placeholder = self.t("styles-filter-styles", cx);
            let filter = cx.new(|cx| InputState::new(window, cx).placeholder(filter_placeholder));
            let name = cx.new(|cx| InputState::new(window, cx));
            let sample =
                cx.new(|cx| InputState::new(window, cx).default_value(self.preview_text.clone()));
            let font_label = self.t("styles-font-dfe3b88c", cx);
            let font = cx.new(|cx| {
                hikari_shell::FontFamilyBoxView::new(Vec::new(), window, cx)
                    .fill()
                    .with_label(font_label)
            });
            let numbers: Vec<_> = NUMBER_FIELDS
                .iter()
                .map(|_| cx.new(|cx| InputState::new(window, cx)))
                .collect();
            let alphas: Vec<_> = COLOUR_SLOTS
                .iter()
                .map(|_| cx.new(|cx| InputState::new(window, cx)))
                .collect();
            let i18n = self.i18n.clone();
            self.ui.messages = Some(cx.new(|_| DialogHost::new(i18n.clone())));
            let keymap = cx
                .try_global::<KeymapHandle>()
                .map_or_else(Keymap::with_defaults, |k| k.0.read(cx).keymap().clone());
            self.ui.context_menu = Some(cx.new(|_| ContextMenuHost::new(i18n, keymap)));
            let workspace = self.workspace.clone();
            let mut subs = vec![
                cx.subscribe_in(
                    &workspace,
                    window,
                    |this, _, _: &ActiveDocumentChanged, window, cx| {
                        this.follow_active_document(window, cx);
                    },
                ),
                cx.subscribe_in(&filter, window, |_, _, _: &InputEvent, _, cx| cx.notify()),
                cx.subscribe_in(
                    &name,
                    window,
                    |this, field, event: &InputEvent, _window, cx| {
                        if !matches!(event, InputEvent::Change) || this.ui.loading {
                            return;
                        }
                        let value: String = field.read(cx).value().replace(',', ";");
                        this.editor.draft.name = value.into_bytes();
                        this.ui.problem = None;
                        cx.notify();
                    },
                ),
                cx.subscribe_in(
                    &sample,
                    window,
                    |this, field, event: &InputEvent, _window, cx| match event {
                        InputEvent::Change => {
                            this.preview_text = field.read(cx).value().to_string();
                            cx.notify();
                        }
                        InputEvent::PressEnter { .. } | InputEvent::Blur => {
                            this.persist_preview_text(cx);
                        }
                        InputEvent::Focus => {}
                    },
                ),
                cx.observe(&font, |this, field, cx| {
                    let family = field.read(cx).state().text().to_owned();
                    if this.ui.loading || family.as_bytes() == this.editor.draft.fontname.as_slice()
                    {
                        return;
                    }
                    this.editor.draft.fontname = family.clone().into_bytes();
                    if let Some(bar) = this.ui.font_catalog_bar.as_ref() {
                        bar.fonts.update(cx, |f, cx| f.set_font_name(family, cx));
                    }
                    cx.notify();
                }),
            ];
            for (field, entity) in NUMBER_FIELDS.iter().zip(&numbers) {
                let field = *field;
                subs.push(cx.subscribe_in(
                    entity,
                    window,
                    move |this, input, event: &InputEvent, _window, cx| {
                        if !matches!(event, InputEvent::Change) || this.ui.loading {
                            return;
                        }
                        *field.value(&mut this.editor.draft) =
                            input.read(cx).value().as_bytes().to_vec();
                        cx.notify();
                    },
                ));
            }
            for (slot, entity) in COLOUR_SLOTS.iter().zip(&alphas) {
                let slot = *slot;
                subs.push(cx.subscribe_in(
                    entity,
                    window,
                    move |this, input, event: &InputEvent, _window, cx| {
                        if !matches!(event, InputEvent::Change) || this.ui.loading {
                            return;
                        }
                        if let Ok(alpha) = input.read(cx).value().trim().parse::<i64>()
                            && (0..=255).contains(&alpha)
                        {
                            colour_of(&mut this.editor.draft, slot).a = alpha;
                            cx.notify();
                        }
                    },
                ));
            }
            self.ui.subs = subs;
            self.ui.widgets = Some(Widgets {
                filter,
                name,
                sample,
                font,
                numbers,
                alphas,
            });
            self.load_widgets(window, cx);
        }
        self.ui.widgets.as_ref().expect("built above")
    }

    fn select_with(
        &self,
        combo: ComboBox,
        pick: fn(&mut Self, usize, &mut Window, &mut Context<Self>),
        cx: &mut Context<Self>,
    ) -> ComboBox {
        let weak = cx.entity().downgrade();
        combo.on_select(move |index, window, cx| {
            let _ = weak.update(cx, |this, cx| pick(this, index, window, cx));
        })
    }

    fn border_box(&self, cx: &mut Context<Self>) -> ComboBox {
        let items = [
            "styles-outline",
            "styles-opaque-box",
            "styles-opaque-box-per-line-libass",
        ]
        .map(|k| self.t(k, cx))
        .to_vec();
        let current = BORDER_CODES
            .iter()
            .position(|c| *c == self.editor.draft.border_style)
            .unwrap_or(0);
        let combo = ComboBox::new("styleBorder", items, Some(current));
        self.select_with(
            combo,
            |this, i, _, cx| {
                this.editor.draft.border_style = BORDER_CODES[i.min(2)];
                cx.notify();
            },
            cx,
        )
    }

    fn encoding_box(&self, cx: &mut Context<Self>) -> ComboBox {
        let items: Vec<SharedString> = ENCODINGS.map(|k| self.t(k, cx)).to_vec();
        let written = text(&self.editor.draft.encoding);
        let current = items
            .iter()
            .position(|label| label.split(' ').next() == Some(written.as_str()))
            .unwrap_or(2);
        let combo = ComboBox::new("styleEncoding", items, Some(current));
        self.select_with(
            combo,
            |this, i, _, cx| {
                let label = this.t(ENCODINGS[i.min(ENCODINGS.len() - 1)], cx);
                let code = label.split(' ').next().unwrap_or("1").to_owned();
                this.editor.draft.encoding = code.into_bytes();
                cx.notify();
            },
            cx,
        )
    }

    fn font_catalog_box(&self, cx: &mut Context<Self>) -> ComboBox {
        let items = self
            .editor
            .font_catalog_choices_with(self.i18n.read(cx).runtime())
            .into_iter()
            .map(SharedString::from)
            .collect();
        let combo = ComboBox::new(
            "styleFontCatalog",
            items,
            Some(self.editor.font_catalog_index),
        );
        self.select_with(combo, |this, i, _, cx| this.choose_font_catalog(i, cx), cx)
    }

    fn catalog_box(&self, cx: &mut Context<Self>) -> ComboBox {
        let rows = self.catalog_rows();
        let current_catalog = self.catalog_name();
        let current = rows
            .iter()
            .position(|r| r.name == current_catalog)
            .unwrap_or(0);
        let items = rows.into_iter().map(|r| r.name.into()).collect();
        let combo = ComboBox::new("styleCatalog", items, Some(current));
        self.select_with(
            combo,
            |this, i, window, cx| {
                if let Some(row) = this.catalog_rows().into_iter().nth(i) {
                    let step = StyleStep::ChooseCatalog {
                        name: row.name,
                        tier: row.tier.to_string(),
                    };
                    this.leave_for(step, window, cx);
                }
            },
            cx,
        )
    }

    fn persist_preview_text(&mut self, cx: &mut Context<Self>) {
        let value = self.preview_text.clone();
        if let Some(settings) = cx.try_global::<SettingsHandle>().map(|h| h.0.clone()) {
            settings.update(cx, |s, cx| {
                let _ = s.set(hikari_settings::ids::STYLES_PREVIEW_TEXT, value, cx);
            });
        }
    }

    fn load_widgets(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(w) = self.ui.widgets.as_ref() else {
            return;
        };
        let draft = self.editor.draft.clone();
        let name = w.name.clone();
        let font = w.font.clone();
        let numbers = w.numbers.clone();
        let alphas = w.alphas.clone();
        self.ui.loading = true;
        name.update(cx, |f, cx| f.set_value(text(&draft.name), window, cx));
        font.update(cx, |f, cx| {
            f.take_typed();
            f.set_text(&text(&draft.fontname), window, cx);
        });
        if let Some(bar) = self.ui.font_catalog_bar.as_ref() {
            let family = text(&draft.fontname);
            bar.fonts.update(cx, |f, cx| f.set_font_name(family, cx));
        }
        let mut d = draft.clone();
        for (field, entity) in NUMBER_FIELDS.iter().zip(&numbers) {
            let value = text(field.value(&mut d));
            entity.update(cx, |f, cx| f.set_value(value, window, cx));
        }
        for (slot, entity) in COLOUR_SLOTS.iter().zip(&alphas) {
            let value = colour_of(&mut d, *slot).a.to_string();
            entity.update(cx, |f, cx| f.set_value(value, window, cx));
        }
        self.ui.loading = false;
        cx.notify();
    }

    fn document_rows(&self, cx: &mut App) -> Option<Vec<RowData>> {
        let session = self.active_session(cx)?;
        let (styles, counts) = {
            let session = session.read(cx).session();
            let styles = document_styles(session)?;
            let mut counts: HashMap<Vec<u8>, usize> = HashMap::new();
            for line in session.document().lines() {
                *counts.entry(line.style.clone()).or_default() += 1;
            }
            (styles, counts)
        };
        Some(
            styles
                .into_iter()
                .map(|style| RowData {
                    lines: Some(counts.get(&style.name).copied().unwrap_or(0)),
                    missing: missing_font(&style, cx),
                    style,
                })
                .collect(),
        )
    }

    fn store_rows(&self, cx: &mut App) -> Vec<RowData> {
        self.catalogs
            .styles()
            .clone()
            .into_iter()
            .map(|style| RowData {
                lines: None,
                missing: missing_font(&style, cx),
                style,
            })
            .collect()
    }

    pub(crate) fn choose(
        &mut self,
        store: bool,
        row: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ui.colour_popup = None;
        self.ui.problem = None;
        self.ui.rename_lines = true;
        if self.begin_edit(store, row, cx).is_some() {
            self.load_widgets(window, cx);
        }
    }

    fn start_new(&mut self, store: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.begin_new(store, cx);
        self.show_new_style(window, cx);
    }

    fn show_new_style(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ui.problem = None;
        self.store_selected.clear();
        self.doc_selected.clear();
        self.load_widgets(window, cx);
        self.focus_name(window, cx);
    }

    fn focus_name(&self, window: &mut Window, cx: &mut Context<Self>) {
        cx.defer_in(window, |this, window, cx| {
            let name = this.window_widgets(window, cx).name.clone();
            window.focus(&name.read(cx).focus_handle(cx), cx);
            name.update(cx, |field, cx| field.select_all(window, cx));
        });
    }

    /// Takes `step` now, or once the user has answered what happens to a changed style.
    pub fn leave_for(&mut self, step: StyleStep, window: &mut Window, cx: &mut Context<Self>) {
        if self.ui.unsaved_step.is_some() {
            return;
        }
        let keeps_edit = step == StyleStep::FollowDocument
            && self.editor.in_store
            && self.followed_catalogue(cx).is_none();
        if !self.dirty() || keeps_edit {
            self.take_step(step, window, cx);
            return;
        }
        if let Some(messages) = self.ui.messages.clone() {
            let question = self.unsaved_question(&step, window, cx);
            messages.update(cx, |messages, cx| messages.open(question, cx));
        }
        self.ui.unsaved_step = Some(step);
        cx.notify();
    }

    /// `answer` is `"apply"`, `"discard"`, or anything else to stay on the changed style.
    pub fn answer_unsaved(
        &mut self,
        answer: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(step) = self.ui.unsaved_step.take() else {
            return;
        };
        match answer {
            Some("apply") if self.apply_edit(cx) => self.take_step(step, window, cx),
            Some("apply") if step == StyleStep::FollowDocument => {
                let reason = self.name_problem(cx).unwrap_or_default();
                self.report_dropped(reason, cx);
                self.revert(window, cx);
                self.take_step(step, window, cx);
            }
            Some("discard") => {
                self.revert(window, cx);
                self.take_step(step, window, cx);
            }
            _ => {}
        }
        self.follow_active_document(window, cx);
    }

    /// Shows the active document's styles once the edit in the earlier one is settled.
    pub fn follow_active_document(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let workspace = self.workspace.read(cx);
        if self.document == workspace.active_document() || self.ui.unsaved_step.is_some() {
            return;
        }
        let closed = self
            .document
            .is_some_and(|id| workspace.session_entity(id).is_none());
        if closed && self.dirty() && !self.editor.in_store {
            let reason = self.t("styles-its-file-was-closed", cx).to_string();
            self.report_dropped(reason, cx);
            self.revert(window, cx);
        }
        self.leave_for(StyleStep::FollowDocument, window, cx);
    }

    fn take_step(&mut self, step: StyleStep, window: &mut Window, cx: &mut Context<Self>) {
        match step {
            StyleStep::Choose {
                store,
                row,
                name_focus,
            } => {
                self.choose(store, row, window, cx);
                if name_focus {
                    self.focus_name(window, cx);
                }
            }
            StyleStep::New { store } => self.start_new(store, window, cx),
            StyleStep::Duplicate { store, row } => {
                if let Some(row) = row {
                    self.choose(store, row, window, cx);
                }
                self.duplicate(store, window, cx);
            }
            StyleStep::CopyAcross { to_store, row } => {
                if let Some(row) = row {
                    self.choose(!to_store, row, window, cx);
                }
                self.copy_across(to_store, window, cx);
            }
            StyleStep::ChooseCatalog { name, tier } => {
                let _ = self.choose_catalog_in(&name, &tier, true, cx);
                self.store_selected.clear();
                if self.editor.in_store {
                    self.end_edit(cx);
                }
            }
            StyleStep::DeleteUnused => self.delete_unused(window, cx),
            StyleStep::FollowDocument => {
                self.document = self.workspace.read(cx).active_document();
                self.sync_font_catalog_project(cx);
                self.doc_selected.clear();
                let catalogue_moved = self.follow_catalogue(cx);
                if catalogue_moved {
                    self.store_selected.clear();
                }
                if self.editor.active && (!self.editor.in_store || catalogue_moved) {
                    let store = self.editor.in_store;
                    self.end_edit(cx);
                    self.choose(store, 0, window, cx);
                }
            }
        }
        cx.notify();
    }

    fn edited_name(&self) -> String {
        text(
            &self
                .editor
                .original
                .as_ref()
                .unwrap_or(&self.editor.draft)
                .name,
        )
    }

    fn report_dropped(&self, reason: String, cx: &mut Context<Self>) {
        let title = self.tf(
            "styles-changes-to-not-applied",
            &[("arg1", FluentValue::from(self.edited_name()))],
            cx,
        );
        if let Some(toasts) = cx.try_global::<ToastHandle>().map(|h| h.0.clone()) {
            toasts.update(cx, |host, cx| {
                host.push_notice(ToastLevel::Warning, title, reason, cx);
            });
        }
    }

    fn unsaved_question(
        &self,
        step: &StyleStep,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> DialogSpec {
        let message = self
            .tf(
                "styles-apply-the-changes-to",
                &[("arg1", FluentValue::from(self.edited_name()))],
                cx,
            )
            .to_string();
        let button = |id: &'static str, label: &'static str, role| DialogButton {
            id: id.into(),
            label_ftl: label.into(),
            role,
        };
        let mut buttons = vec![
            button("discard", "styles-discard", DialogButtonRole::Danger),
            button("apply", "styles-apply", DialogButtonRole::Primary),
        ];
        let follows = *step == StyleStep::FollowDocument;
        if !follows {
            buttons.push(button("cancel", "styles-cancel", DialogButtonRole::Cancel));
        }
        let view = cx.entity().downgrade();
        let host = window.window_handle();
        let mut question = DialogSpec::new("styleUnsavedEdit", "styles-edit-style-c247fa55")
            .message(message)
            .severity(NoticeSeverity::Warning)
            .buttons(buttons)
            .default_button("apply")
            .on_close(move |answer, cx| {
                let answer = answer.map(str::to_owned);
                cx.defer(move |cx| {
                    let _ = host.update(cx, |_, window, cx| {
                        view.update(cx, |this, cx| {
                            this.answer_unsaved(answer.as_deref(), window, cx);
                        })
                    });
                });
            });
        question.dismissible_with_escape = !follows;
        if follows {
            let followed = self.followed_catalogue(cx).filter(|_| self.editor.in_store);
            question = question.detail(match followed {
                Some(name) => self.tf(
                    "styles-the-file-shown-now-uses",
                    &[("arg1", FluentValue::from(text(&name)))],
                    cx,
                ),
                None => self.t("styles-you-edited-it-in-the", cx),
            });
        }
        question
    }

    fn dirty(&self) -> bool {
        self.editor.active
            && self
                .editor
                .original
                .as_ref()
                .is_none_or(|orig| *orig != self.editor.draft)
    }

    fn name_problem(&self, cx: &App) -> Option<String> {
        if !self.editor.active {
            return None;
        }
        if self.editor.draft.name.iter().all(u8::is_ascii_whitespace) {
            return Some(self.t("styles-a-style-needs-a-name", cx).to_string());
        }
        self.ui.problem.clone()
    }

    fn commit(&mut self, close: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.apply_edit(cx) && close {
            window.remove_window();
        }
    }

    fn apply_edit(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.dirty() {
            return true;
        }
        if self.name_problem(cx).is_some() {
            return false;
        }
        let selected = if self.editor.in_store {
            self.store_selected.clone()
        } else {
            self.doc_selected.clone()
        };
        let rename = self.ui.rename_lines;
        match self.commit_edit(self.editor.draft.clone(), selected, rename, cx) {
            Ok(row) => {
                self.ui.problem = None;
                if self.editor.in_store {
                    self.store_selected = vec![row];
                }
                true
            }
            Err(message) => {
                self.ui.problem = Some(message);
                cx.notify();
                false
            }
        }
    }

    fn revert(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ui.problem = None;
        match self.editor.original.clone() {
            Some(original) => {
                self.editor.draft = original;
                self.load_widgets(window, cx);
            }
            None => self.end_edit(cx),
        }
    }

    fn duplicate(&mut self, store: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(&row) = self.selected_rows(store).first() else {
            return;
        };
        if self.begin_copy(store, row, cx).is_some() {
            self.show_new_style(window, cx);
        }
    }

    pub(crate) fn selected_rows(&self, store: bool) -> &[usize] {
        if store {
            &self.store_selected
        } else {
            &self.doc_selected
        }
    }

    pub(crate) fn more_button_bounds(&self, store: bool) -> &Rc<Cell<Bounds<Pixels>>> {
        &self.ui.more_button_bounds[usize::from(store)]
    }

    pub(crate) fn change_catalogue<R>(
        &mut self,
        change: impl FnOnce(&mut StyleList) -> R,
    ) -> Option<R> {
        if self.catalogs.read_only() {
            return None;
        }
        let out = change(self.catalogs.styles_mut());
        self.catalogs.mark_changed();
        let _ = self.catalogs.save();
        Some(out)
    }

    /// The same styles stay chosen, and the edited one stays edited, at their new `rows`.
    pub(crate) fn follow_rows(&mut self, store: bool, rows: Vec<usize>, cx: &mut Context<Self>) {
        let first = rows.first().copied();
        if store {
            self.store_selected = rows;
        } else {
            self.doc_selected = rows;
        }
        if self.editor.active && self.editor.in_store == store && self.editor.original.is_some() {
            self.editor.row = first.or(self.editor.row);
        }
        cx.notify();
    }

    fn delete_selected(&mut self, store: bool, cx: &mut Context<Self>) {
        let mut rows = if store {
            self.store_selected.clone()
        } else {
            self.doc_selected.clone()
        };
        if rows.is_empty() {
            return;
        }
        rows.sort_unstable();
        if store {
            if self.catalogs.read_only() {
                return;
            }
            let styles = self.catalogs.styles_mut();
            for row in rows.iter().rev() {
                if *row < styles.len() {
                    styles.remove(*row);
                }
            }
            self.catalogs.mark_changed();
            let _ = self.catalogs.save();
            self.store_selected.clear();
        } else {
            let Some(session) = self.active_session(cx) else {
                return;
            };
            let current = document_styles(session.read(cx).session()).unwrap_or_default();
            let (kept, origin): (Vec<StyleValues>, Vec<Option<usize>>) = current
                .into_iter()
                .enumerate()
                .filter(|(i, _)| rows.binary_search(i).is_err())
                .map(|(i, s)| (s, Some(i)))
                .unzip();
            let _ = session.update(cx, |ent, cx| {
                ent.update_session(cx, |s| set_document_styles(s, &kept, &origin, None, None))
            });
            self.doc_selected.clear();
        }
        if self.editor.in_store == store {
            self.end_edit(cx);
        }
        cx.notify();
    }

    fn copy_across(&mut self, to_store: bool, window: &mut Window, cx: &mut Context<Self>) {
        let in_file = self
            .active_session(cx)
            .and_then(|session| document_styles(session.read(cx).session()))
            .unwrap_or_default();
        let in_catalogue = self.catalogs.styles();
        let (rows, from, into) = if to_store {
            (self.doc_selected.clone(), &in_file, in_catalogue)
        } else {
            (self.store_selected.clone(), in_catalogue, &in_file)
        };
        let already_there: Vec<String> = rows
            .iter()
            .filter_map(|&row| from.get(row))
            .filter(|style| into.iter().any(|other| other.name == style.name))
            .map(|style| text(&style.name))
            .collect();
        let choices = Default::default();
        let added = if to_store {
            self.add_to_store(&rows, &choices, cx)
        } else {
            self.add_to_document(&rows, &choices, cx)
        };
        self.report_not_copied(to_store, &already_there, cx);
        if let Some(&row) = added.first() {
            self.choose(to_store, row, window, cx);
        }
    }

    fn report_not_copied(&self, to_store: bool, names: &[String], cx: &mut Context<Self>) {
        if names.is_empty() {
            return;
        }
        let key = if to_store {
            "styles-the-catalogue-already-has-a"
        } else {
            "styles-this-file-already-has-a"
        };
        let reasons: Vec<String> = names
            .iter()
            .map(|name| {
                self.tf(key, &[("arg1", FluentValue::from(name.clone()))], cx)
                    .to_string()
            })
            .collect();
        if let Some(messages) = self.ui.messages.clone() {
            let notice = DialogSpec::new("styleCopyClash", "styles-copy-styles")
                .message(reasons.join("\n"))
                .buttons(vec![DialogButton {
                    id: "ok".into(),
                    label_ftl: "styles-ok".into(),
                    role: DialogButtonRole::Primary,
                }]);
            messages.update(cx, |messages, cx| messages.open(notice, cx));
        }
    }

    fn request_preview(&mut self, window: &Window, cx: &mut Context<Self>) {
        if !self.editor.active || self.ui.preview_width < 1.0 {
            return;
        }
        let width = self.ui.preview_width.floor() as u32;
        let key = (self.editor.draft.clone(), self.preview_text.clone(), width);
        if self.ui.preview_key.as_ref() == Some(&key) {
            return;
        }
        let Some(factory) = cx
            .try_global::<ServiceRegistryGlobal>()
            .map(|services| Arc::clone(services.subtitle_renderer()))
        else {
            return;
        };
        let previewer = self
            .ui
            .previewer
            .get_or_insert_with(|| StylePreviewer::new(factory))
            .clone();
        self.ui.preview_key = Some(key.clone());
        let scale = window.scale_factor();
        let (style, sample, _) = key.clone();
        cx.spawn(async move |this, cx| {
            let image = cx
                .background_executor()
                .spawn(async move {
                    previewer.render(&style, &sample, width, PREVIEW_HEIGHT as u32, scale)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.ui.preview_key.as_ref() == Some(&key) {
                    this.ui.preview = image;
                    cx.notify();
                }
            });
        })
        .detach();
    }
}

struct ToolLabel {
    text: SharedString,
    key: Option<&'static str>,
}

impl ToolLabel {
    fn keyed(text: SharedString, key: &'static str) -> Self {
        Self {
            text,
            key: Some(key),
        }
    }

    fn tooltip(&self) -> SharedString {
        match self.key {
            Some(key) => format!("{} ({key})", self.text).into(),
            None => self.text.clone(),
        }
    }
}

impl From<SharedString> for ToolLabel {
    fn from(text: SharedString) -> Self {
        Self { text, key: None }
    }
}

fn tool_button(
    id: impl Into<gpui::ElementId>,
    role: &'static str,
    label: ToolLabel,
    enabled: bool,
    checked: bool,
    roles: &Roles,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let colour = if enabled {
        roles.text()
    } else {
        roles.disabled()
    };
    let hover = colour_to_rgba(roles.hover());
    let select = colour_to_rgba(roles.select());
    let tooltip = label.tooltip();
    let button = div()
        .id(id.into())
        .a11y_button(label.text)
        .size(px(24.0))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(RADIUS))
        .when(checked && enabled, |d| d.bg(select))
        .child(icon(role, 16.0, colour))
        .when(enabled, |d| {
            d.cursor_pointer()
                .hover(move |s| s.bg(hover))
                .on_click(on_click)
        });
    with_tooltip(button, Some(tooltip)).into_any_element()
}

fn measured(bounds: &Rc<Cell<Bounds<Pixels>>>, child: AnyElement) -> gpui::Div {
    let bounds = bounds.clone();
    div()
        .child(child)
        .on_children_prepainted(move |children, _, _| {
            if let Some(first) = children.first() {
                bounds.set(*first);
            }
        })
}

fn separator(roles: &Roles) -> AnyElement {
    div()
        .w(px(1.0))
        .h(px(16.0))
        .mx(px(2.0))
        .bg(colour_to_rgba(roles.line()))
        .into_any_element()
}

impl StyleManagerView {
    fn list_tools(&self, store: bool, enabled: bool, cx: &mut Context<Self>) -> AnyElement {
        let roles = active_theme(cx).roles;
        let selected = if store {
            !self.store_selected.is_empty()
        } else {
            !self.doc_selected.is_empty()
        };
        let prefix = if store { "store" } else { "ass" };
        let id = |name: &str| SharedString::from(format!("{prefix}{name}"));
        let weak = cx.entity().downgrade();
        let act =
            |f: fn(&mut StyleManagerView, bool, &mut Window, &mut Context<StyleManagerView>)| {
                let weak = weak.clone();
                move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
                    let _ = weak.update(cx, |this, cx| f(this, store, window, cx));
                }
            };
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(2.0))
            .flex_1()
            .child(tool_button(
                id("New"),
                "add",
                self.t("styles-new-style-bf78622e", cx).into(),
                enabled,
                false,
                &roles,
                act(|this, store, window, cx| {
                    this.leave_for(StyleStep::New { store }, window, cx);
                }),
            ))
            .child(tool_button(
                id("Copy"),
                "duplicate",
                self.t("styles-duplicate", cx).into(),
                enabled && selected,
                false,
                &roles,
                act(|this, store, window, cx| {
                    this.leave_for(StyleStep::Duplicate { store, row: None }, window, cx);
                }),
            ))
            .child(tool_button(
                id("Delete"),
                "delete",
                self.t("styles-delete", cx).into(),
                enabled && selected,
                false,
                &roles,
                act(|this, store, _, cx| this.delete_selected(store, cx)),
            ))
            .child(separator(&roles))
            .child(tool_button(
                id("MoveUp"),
                "move-up",
                ToolLabel::keyed(self.t("styles-move-up", cx), "Alt+Up"),
                enabled && selected,
                false,
                &roles,
                act(|this, store, _, cx| this.move_selected(store, StyleMove::Up, cx)),
            ))
            .child(tool_button(
                id("MoveDown"),
                "move-down",
                ToolLabel::keyed(self.t("styles-move-down", cx), "Alt+Down"),
                enabled && selected,
                false,
                &roles,
                act(|this, store, _, cx| this.move_selected(store, StyleMove::Down, cx)),
            ))
            .child(separator(&roles))
            .child(tool_button(
                id("Load"),
                "import",
                self.t("styles-load-from-a-file", cx).into(),
                false,
                false,
                &roles,
                |_, _, _| {},
            ))
            .child(div().flex_1())
            .child(measured(
                self.more_button_bounds(store),
                tool_button(
                    id("More"),
                    "panel-menu",
                    self.t("styles-more-options", cx).into(),
                    enabled,
                    false,
                    &roles,
                    act(|this, store, window, cx| this.open_more_menu(store, window, cx)),
                ),
            ))
            .into_any_element()
    }

    fn list_focus(&mut self, store: bool, cx: &mut Context<Self>) -> gpui::FocusHandle {
        let handles = self
            .ui
            .list_focus
            .get_or_insert_with(|| [cx.focus_handle(), cx.focus_handle()]);
        handles[usize::from(store)].clone()
    }

    fn list_frame(
        &self,
        id: &'static str,
        focus: gpui::FocusHandle,
        rows: Vec<AnyElement>,
        empty: Option<SharedString>,
        cx: &App,
    ) -> AnyElement {
        let roles = active_theme(cx).roles;
        div()
            .relative()
            .flex_1()
            .min_h(px(80.0))
            .rounded(px(RADIUS))
            .border_1()
            .border_color(colour_to_rgba(roles.line()))
            .child(
                div()
                    .id(id)
                    .track_focus(&focus)
                    .size_full()
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .children(rows),
            )
            .children(empty.map(|text| {
                div()
                    .absolute()
                    .inset_0()
                    .px(px(12.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_center()
                    .text_color(colour_to_rgba(roles.muted()))
                    .child(text)
            }))
            .into_any_element()
    }

    fn sidebar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let roles = active_theme(cx).roles;
        let w = self.window_widgets(window, cx);
        let filter = w.filter.clone();
        let catalog = self.catalog_box(cx);
        let filter_text = filter.read(cx).value().trim().to_lowercase();
        let sample = self.preview_text.clone();
        let doc_rows = self.document_rows(cx);
        let available = doc_rows.is_some();
        let doc_rows = doc_rows.unwrap_or_default();
        let store_rows = self.store_rows(cx);
        let shown = |row: &RowData| {
            filter_text.is_empty() || text(&row.style.name).to_lowercase().contains(&filter_text)
        };
        let dirty = self.dirty();
        let editing_store = self.editor.in_store;
        let line_style = self.active_line_style(cx);
        let doc_focus = self.list_focus(false, cx);
        let store_focus = self.list_focus(true, cx);
        let doc_current = doc_focus
            .is_focused(window)
            .then(|| self.doc_selected.last().copied())
            .flatten();
        let store_current = store_focus
            .is_focused(window)
            .then(|| self.store_selected.last().copied())
            .flatten();
        let i18n = self.i18n.clone();
        let mut doc_elements = Vec::new();
        for (i, row) in doc_rows.iter().enumerate().filter(|(_, r)| shown(r)) {
            let chosen = self.doc_selected.contains(&i) && !editing_store_new(self);
            let marks = RowMarks {
                chosen,
                unapplied: dirty && !editing_store && chosen,
                marked: line_style.as_ref() == Some(&row.style.name),
                focused: doc_current == Some(i),
            };
            let on_click = cx.listener(move |this, _, window, cx| {
                let focus = this.list_focus(false, cx);
                window.focus(&focus, cx);
                this.leave_for(StyleStep::choose(false, i), window, cx);
            });
            doc_elements.push(style_row(
                StyleRowOptions {
                    id: SharedString::from(format!("assRow{i}")),
                    row,
                    marks,
                    sample: &sample,
                    trailing_count: true,
                    i18n: &i18n,
                },
                on_click,
                window,
                cx,
            ));
        }
        let mut store_elements = Vec::new();
        for (i, row) in store_rows.iter().enumerate().filter(|(_, r)| shown(r)) {
            let chosen = self.store_selected.contains(&i);
            let marks = RowMarks {
                chosen,
                unapplied: dirty && editing_store && chosen,
                marked: false,
                focused: store_current == Some(i),
            };
            let on_click = cx.listener(move |this, _, window, cx| {
                let focus = this.list_focus(true, cx);
                window.focus(&focus, cx);
                this.leave_for(StyleStep::choose(true, i), window, cx);
            });
            store_elements.push(style_row(
                StyleRowOptions {
                    id: SharedString::from(format!("storeRow{i}")),
                    row,
                    marks,
                    sample: &sample,
                    trailing_count: true,
                    i18n: &i18n,
                },
                on_click,
                window,
                cx,
            ));
        }
        let doc_empty = if !available {
            Some(self.t("styles-this-document-has-no-ass", cx))
        } else if doc_rows.is_empty() {
            Some(self.t("styles-no-styles-in-this-file", cx))
        } else {
            None
        };
        let heading = |label: SharedString| {
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .mr(px(8.0))
                .whitespace_nowrap()
                .child(label)
        };
        let weak = cx.entity().downgrade();
        let copy_button = |id: &'static str,
                           role: &'static str,
                           label: SharedString,
                           enabled: bool,
                           to_store: bool| {
            let weak = weak.clone();
            Button::new(id, label)
                .flat()
                .icon(role)
                .disabled(!enabled)
                .on_click(move |_, window, cx| {
                    let step = StyleStep::CopyAcross {
                        to_store,
                        row: None,
                    };
                    let _ = weak.update(cx, |this, cx| this.leave_for(step, window, cx));
                })
        };
        let read_only = self.catalogs.read_only();
        let doc_selected = !self.doc_selected.is_empty();
        let store_selected = !self.store_selected.is_empty();
        let search_colour = roles.muted();
        div()
            .flex_none()
            .w(px(340.0))
            .h_full()
            .p(px(12.0))
            .flex()
            .flex_col()
            .gap(px(6.0))
            .bg(colour_to_rgba(roles.background()))
            .child(
                TextField::new("styleManagerFilter", &filter)
                    .aria_label(self.t("styles-filter-styles", cx))
                    .leading(icon("search", 16.0, search_colour), 7.0, 28.0),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(4.0))
                    .child(heading(self.t("styles-this-file-9b623a01", cx)))
                    .child(self.list_tools(false, available, cx)),
            )
            .child(self.list_frame("assStyles", doc_focus, doc_elements, doc_empty, cx))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(4.0))
                    .text_size(role_px(TypeRole::SMALL, cx))
                    .child(copy_button(
                        "addToStore",
                        "move-down",
                        self.t("styles-copy-to-catalogue", cx),
                        doc_selected && !read_only,
                        true,
                    ))
                    .child(copy_button(
                        "addToAss",
                        "move-up",
                        self.t("styles-copy-to-this-file", cx),
                        store_selected && available,
                        false,
                    ))
                    .child(div().flex_1())
                    .child(tool_button(
                        "addToAllAss",
                        "copy-to-all-ass",
                        self.t("styles-add-to-all-open-files", cx).into(),
                        false,
                        false,
                        &roles,
                        |_, _, _| {},
                    )),
            )
            .child(
                div()
                    .mt(px(8.0))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(4.0))
                    .child(heading(self.t("styles-catalogue", cx)))
                    .child(div().flex_1().min_w(px(0.0)).child(catalog))
                    .child(tool_button(
                        "newCatalog",
                        "add",
                        self.t("styles-new-catalogue", cx).into(),
                        false,
                        false,
                        &roles,
                        |_, _, _| {},
                    ))
                    .child(tool_button(
                        "deleteCatalog",
                        "delete",
                        self.t("styles-delete-catalogue", cx).into(),
                        false,
                        false,
                        &roles,
                        |_, _, _| {},
                    )),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .child(self.list_tools(true, !read_only, cx)),
            )
            .child(self.list_frame("storeStyles", store_focus, store_elements, None, cx))
            .into_any_element()
    }

    fn field_label(&self, key: &str, fields: u32, cx: &mut Context<Self>) -> AnyElement {
        let label = self.t(key, cx);
        let changed = self
            .editor
            .original
            .as_ref()
            .is_some_and(|original| compare_styles(original, &self.editor.draft) & fields != 0);
        let reset = changed.then(|| {
            let name = self.tf(
                "styles-reset",
                &[("arg1", FluentValue::from(label.to_string()))],
                cx,
            );
            ToolButton::new(("styleReset", fields), "undo", name)
                .icon_size(14.0)
                .side(16.0)
                .tip(self.t("styles-put-back-the-value-it", cx))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.reset_fields(fields, window, cx);
                }))
        });
        div()
            .flex_1()
            .mt(px(4.0))
            .h(px(16.0))
            .flex()
            .flex_row()
            .gap(px(2.0))
            .text_size(role_px(TypeRole::SMALL, cx))
            .text_color(colour_to_rgba(active_theme(cx).roles.muted()))
            .whitespace_nowrap()
            .child(div().flex_1().child(label))
            .children(reset)
            .into_any_element()
    }

    fn reset_fields(&mut self, fields: u32, window: &mut Window, cx: &mut Context<Self>) {
        let Some(original) = self.editor.original.as_ref() else {
            return;
        };
        self.editor.draft = copy_style_changes(self.editor.draft.clone(), original, fields);
        self.load_widgets(window, cx);
    }

    fn section(&self, key: &str, cx: &App) -> AnyElement {
        div()
            .mt(px(12.0))
            .line_height(UiFont::label_height(cx))
            .font_weight(FontWeight::SEMIBOLD)
            .child(self.t(key, cx))
            .into_any_element()
    }

    fn number_field(&self, field: NumberField, cx: &App) -> AnyElement {
        let index = NUMBER_FIELDS.iter().position(|f| *f == field).unwrap_or(0);
        let entity = self.ui.widgets.as_ref().expect("widgets").numbers[index].clone();
        let roles = active_theme(cx).roles;
        let unit = field.unit();
        let mut input =
            TextField::new(field.id(), &entity).aria_label(self.t(field.label_key(), cx));
        if !unit.is_empty() {
            input = input.trailing(
                div()
                    .pr(px(6.0))
                    .text_color(colour_to_rgba(roles.muted()))
                    .child(unit),
                24.0,
            );
        }
        div()
            .flex_1()
            .min_w(px(48.0))
            .child(input)
            .into_any_element()
    }

    fn colour_field(&self, index: usize, cx: &mut Context<Self>) -> AnyElement {
        let roles = active_theme(cx).roles;
        let slot = COLOUR_SLOTS[index];
        let colour = self.editor.colour_of(slot);
        let colour = StyleColour {
            r: colour.r,
            g: colour.g,
            b: colour.b,
            a: colour.a,
        };
        let alpha = self.ui.widgets.as_ref().expect("widgets").alphas[index].clone();
        let open = self.ui.colour_popup == Some(slot);
        let mut swatch = div()
            .id(SharedString::from(format!("styleColour{}", index + 1)))
            .relative()
            .flex_1()
            .h(px(26.0))
            .rounded(px(2.0))
            .border_1()
            .border_color(colour_to_rgba(roles.control()))
            .bg(rgb(colour))
            .cursor_pointer()
            .flex()
            .items_center()
            .justify_end()
            .pr(px(4.0))
            .child(
                div()
                    .px(px(3.0))
                    .rounded(px(2.0))
                    .border_1()
                    .border_color(colour_to_rgba(roles.line()))
                    .bg(colour_to_rgba(roles.field()))
                    .text_color(colour_to_rgba(roles.text()))
                    .font_family(crate::qt_controls::mono_font_family(cx))
                    .text_size(px(10.0))
                    .line_height(px(13.0))
                    .child(hex(colour)),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.ui.colour_popup = if this.ui.colour_popup == Some(slot) {
                    None
                } else {
                    Some(slot)
                };
                cx.notify();
            }));
        if open {
            swatch = swatch.child(self.palette_popup(slot, cx));
        }
        div()
            .flex_1()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(4.0))
            .child(swatch)
            .child(
                div().w(px(46.0)).flex_none().child(
                    TextField::new(
                        SharedString::from(format!("styleAlpha{}", index + 1)),
                        &alpha,
                    )
                    .aria_label(self.t(COLOUR_LABELS[index].0, cx))
                    .align(FieldAlign::Right)
                    .filter(|t| int_input(t, 0, 255)),
                ),
            )
            .into_any_element()
    }

    fn palette_popup(&self, slot: StyleColourSlot, cx: &mut Context<Self>) -> AnyElement {
        let roles = active_theme(cx).roles;
        let cells = PALETTE_COLOURS.iter().enumerate().map(|(i, c)| {
            let c = *c;
            div()
                .id(("paletteColour", i))
                .size(px(20.0))
                .rounded(px(2.0))
                .border_1()
                .border_color(colour_to_rgba(roles.control()))
                .bg(gpui::Rgba {
                    r: f32::from(c.r) / 255.0,
                    g: f32::from(c.g) / 255.0,
                    b: f32::from(c.b) / 255.0,
                    a: 1.0,
                })
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| {
                    let target = colour_of(&mut this.editor.draft, slot);
                    target.r = i64::from(c.r);
                    target.g = i64::from(c.g);
                    target.b = i64::from(c.b);
                    this.ui.colour_popup = None;
                    cx.notify();
                }))
        });
        deferred(
            anchored()
                .position(point(px(0.0), px(28.0)))
                .snap_to_window_with_margin(px(8.0))
                .child(
                    div()
                        .p(px(8.0))
                        .rounded(px(crate::qt_controls::POPUP_RADIUS))
                        .border_1()
                        .border_color(colour_to_rgba(roles.line()))
                        .bg(colour_to_rgba(roles.panel()))
                        .shadow_md()
                        .grid()
                        .grid_cols(8)
                        .gap(px(4.0))
                        .children(cells)
                        .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                            this.ui.colour_popup = None;
                            cx.notify();
                        })),
                ),
        )
        .with_priority(1)
        .into_any_element()
    }

    fn emphasis(&self, cx: &mut Context<Self>) -> AnyElement {
        let roles = active_theme(cx).roles;
        let d = &self.editor.draft;
        let toggles: [(&str, &'static str, &str, bool); 4] = [
            ("styleBold", "tag-bold", "styles-bold", d.bold),
            ("styleItalic", "tag-italic", "styles-italic", d.italic),
            (
                "styleUnderline",
                "tag-underline",
                "styles-underline",
                d.underline,
            ),
            (
                "styleStrikeout",
                "tag-strikeout",
                "styles-strikethrough",
                d.strike_out,
            ),
        ];
        let weak = cx.entity().downgrade();
        let buttons = toggles
            .into_iter()
            .enumerate()
            .map(|(i, (id, role, key, on))| {
                let weak = weak.clone();
                tool_button(
                    id,
                    role,
                    self.t(key, cx).into(),
                    true,
                    on,
                    &roles,
                    move |_, _, cx| {
                        let _ = weak.update(cx, |this, cx| {
                            let d = &mut this.editor.draft;
                            let flag = match i {
                                0 => &mut d.bold,
                                1 => &mut d.italic,
                                2 => &mut d.underline,
                                _ => &mut d.strike_out,
                            };
                            *flag = !*flag;
                            cx.notify();
                        });
                    },
                )
            });
        div()
            .flex_1()
            .child(
                div()
                    .rounded(px(2.0))
                    .border_1()
                    .border_color(colour_to_rgba(roles.control()))
                    .flex()
                    .flex_row()
                    .w(px(24.0 * 4.0 + 2.0))
                    .children(buttons),
            )
            .into_any_element()
    }

    fn alignment_grid(&self, cx: &mut Context<Self>) -> AnyElement {
        let roles = active_theme(cx).roles;
        let current = self.editor.draft.alignment.clone();
        let hover = colour_to_rgba(roles.raised());
        let cells = ALIGNMENTS.iter().enumerate().map(|(i, code)| {
            let checked = current.as_slice() == *code;
            let tip = self.t(ALIGNMENT_TIPS[i], cx);
            div()
                .id(("styleAlignment", i))
                .a11y_button(tip)
                .size(px(22.0))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .hover(move |s| s.bg(hover))
                .child(
                    div()
                        .size(px(if checked { 12.0 } else { 3.0 }))
                        .bg(colour_to_rgba(if checked {
                            roles.accent()
                        } else {
                            roles.text()
                        }))
                        .when(checked, |d| {
                            d.border_1().border_color(colour_to_rgba(roles.text()))
                        }),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.editor.draft.alignment = ALIGNMENTS[i].to_vec();
                    cx.notify();
                }))
        });
        div()
            .flex_1()
            .child(
                div()
                    .w(px(22.0 * 3.0 + 2.0))
                    .rounded(px(2.0))
                    .border_1()
                    .border_color(colour_to_rgba(roles.control()))
                    .bg(colour_to_rgba(roles.field()))
                    .grid()
                    .grid_cols(3)
                    .children(cells),
            )
            .into_any_element()
    }

    fn editor_form(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let roles = active_theme(cx).roles;
        let w = self.window_widgets(window, cx);
        let (name, sample, font) = (w.name.clone(), w.sample.clone(), w.font.clone());
        let (border, encoding, font_catalog) = (
            self.border_box(cx),
            self.encoding_box(cx),
            self.font_catalog_box(cx),
        );
        let grid_total = f32::from(self.ui.editor_scroll.bounds().size.width) - 48.0;
        let grid = GridCells::new(grid_total);
        let row4 = |cells: Vec<AnyElement>| grid.row(cells.into_iter().map(|c| (1, c)).collect());
        let lbl = |this: &Self, key: &str, fields: u32, cx: &mut Context<Self>| {
            this.field_label(key, fields, cx)
        };
        let danger = roles.danger();
        let warning = roles.warning();
        let problem = self.name_problem(cx);
        let name_changed = self
            .editor
            .original
            .as_ref()
            .is_some_and(|o| o.name != self.editor.draft.name);
        let edited_lines = self.edited_lines(cx);
        let rename_row = (!self.editor.in_store
            && self.editor.original.is_some()
            && name_changed
            && problem.is_none()
            && edited_lines > 0)
            .then(|| {
                let label = if edited_lines == 1 {
                    self.t("styles-rename-it-in-the-line", cx)
                } else {
                    self.tf(
                        "styles-rename-it-in-the-lines",
                        &[("count", FluentValue::from(edited_lines as i64))],
                        cx,
                    )
                };
                let weak = cx.entity().downgrade();
                CheckBox::new("styleRenameLines", label)
                    .checked(self.ui.rename_lines)
                    .on_toggle(move |on, _, cx| {
                        let _ = weak.update(cx, |this, cx| {
                            this.ui.rename_lines = on;
                            cx.notify();
                        });
                    })
            });
        let missing = missing_font(&self.editor.draft, cx).map(|shown| {
            self.tf(
                "styles-font-not-installed-shown-in",
                &[("arg1", FluentValue::from(shown))],
                cx,
            )
        });
        let small = role_px(TypeRole::SMALL, cx);
        let problem_row = move |text: SharedString, colour: Colour| {
            div()
                .flex()
                .flex_row()
                .gap(px(4.0))
                .text_size(small)
                .text_color(colour_to_rgba(colour))
                .child(icon("notice-warning", 14.0, colour))
                .child(text)
        };
        let mut form = div()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .px(px(24.0))
            .pb(px(24.0))
            .child(
                grid.row(vec![
                    (3, lbl(self, "styles-name", 0, cx)),
                    (1, lbl(self, "styles-text-sample", 0, cx)),
                ])
                .mt(px(8.0)),
            )
            .child(grid.row(vec![
                (
                    3,
                    TextField::new("styleName", &name)
                        .aria_label(self.t("styles-name", cx))
                        .error(problem.is_some())
                        .into_any_element(),
                ),
                (
                    1,
                    TextField::new("styleSample", &sample)
                        .aria_label(self.t("styles-text-sample", cx))
                        .into_any_element(),
                ),
            ]));
        if let Some(problem) = problem {
            form = form.child(problem_row(problem.into(), danger));
        }
        if let Some(rename) = rename_row {
            form = form.child(rename);
        }
        form = form
            .child(self.section("styles-font-dfe3b88c", cx))
            .child(grid.row(vec![
                (2, lbl(self, "styles-family", style_field::FONT_NAME, cx)),
                (
                    1,
                    lbl(self, "styles-size-2c6d3760", style_field::FONT_SIZE, cx),
                ),
                (1, lbl(self, "styles-emphasis", EMPHASIS_FIELDS, cx)),
            ]))
            .child(
                grid.row(vec![
                    (2, font.into_any_element()),
                    (1, self.number_field(NumberField::Size, cx)),
                    (1, self.emphasis(cx)),
                ])
                .items_center(),
            );
        if let Some(missing) = missing {
            form = form.child(problem_row(missing, warning));
        }
        form = form
            .child(self.section("styles-colours-and-transparency", cx))
            .child(row4(
                COLOUR_LABELS
                    .iter()
                    .map(|(k, fields)| lbl(self, k, *fields, cx))
                    .collect(),
            ))
            .child(row4((0..4).map(|i| self.colour_field(i, cx)).collect()))
            .child(self.section("styles-shape-and-position", cx))
            .child(row4(vec![
                lbl(
                    self,
                    "styles-border-8b15f1bb",
                    style_field::OUTLINE_WIDTH,
                    cx,
                ),
                lbl(
                    self,
                    "styles-shadow-8c38fec2",
                    style_field::SHADOW_WIDTH,
                    cx,
                ),
                lbl(self, "styles-scale-x", style_field::SCALE_X, cx),
                lbl(self, "styles-scale-y", style_field::SCALE_Y, cx),
            ]))
            .child(row4(vec![
                self.number_field(NumberField::Outline, cx),
                self.number_field(NumberField::Shadow, cx),
                self.number_field(NumberField::ScaleX, cx),
                self.number_field(NumberField::ScaleY, cx),
            ]))
            .child(row4(vec![
                lbl(self, "styles-angle-872de9d9", style_field::ANGLE, cx),
                lbl(self, "styles-spacing-103be71b", style_field::SPACING, cx),
                lbl(self, "styles-border-type", style_field::BORDER_STYLE, cx),
                lbl(
                    self,
                    "styles-alignment-bf989589",
                    style_field::ALIGNMENT,
                    cx,
                ),
            ]))
            .child(grid.row(vec![
                (
                    3,
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(4.0))
                        .child(row4(vec![
                            self.number_field(NumberField::Angle, cx),
                            self.number_field(NumberField::Spacing, cx),
                            border.into_any_element(),
                        ]))
                        .child(row4(vec![
                            lbl(self, "styles-left-margin", style_field::MARGIN_LEFT, cx),
                            lbl(self, "styles-right-margin", style_field::MARGIN_RIGHT, cx),
                            lbl(self, "styles-vertical-margin", style_field::MARGIN_VERTICAL, cx),
                        ]))
                        .child(row4(vec![
                            self.number_field(NumberField::MarginLeft, cx),
                            self.number_field(NumberField::MarginRight, cx),
                            self.number_field(NumberField::MarginVertical, cx),
                        ]))
                        .into_any_element(),
                ),
                (1, self.alignment_grid(cx)),
            ]))
            .child(
                grid.row(vec![
                    (
                        1,
                        lbl(self, "styles-text-encoding", style_field::ENCODING, cx),
                    ),
                    (3, lbl(self, "styles-font-catalogue", 0, cx)),
                ])
                .mt(px(12.0)),
            )
            .child(grid.row(vec![
                (1, encoding.into_any_element()),
                (
                    3,
                    match self.ui.font_catalog_bar.as_ref() {
                        Some(bar) => bar.view.clone().into_any_element(),
                        None => font_catalog.into_any_element(),
                    },
                ),
            ]));
        div()
            .flex_1()
            .min_h(px(120.0))
            .flex()
            .flex_row()
            .child(
                div()
                    .id("styleEditorScroll")
                    .flex_1()
                    .min_w(px(0.0))
                    .overflow_y_scroll()
                    .track_scroll(&self.ui.editor_scroll)
                    .child(form)
                    .child(grid.watch(&self.ui.editor_scroll)),
            )
            .child(hikari_shell::controls::ScrollBar::vertical(
                "styleEditorScrollBar",
                &self.ui.editor_scroll,
            ))
            .into_any_element()
    }

    fn build_font_catalog_bar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.ui.font_catalog_bar_built || self.ui.widgets.is_none() {
            return;
        }
        self.ui.font_catalog_bar_built = true;
        let Some(bar) = hikari_shell::build_font_catalog_bar(window, cx) else {
            return;
        };
        let family = text(&self.editor.draft.fontname);
        bar.fonts.update(cx, |f, cx| f.set_font_name(family, cx));
        let font = self.window_widgets(window, cx).font.clone();
        let families = bar.fonts.read(cx).fonts().to_vec();
        font.update(cx, |f, cx| f.set_families(families, cx));
        self.ui.subs.push(cx.subscribe(
            &bar.fonts,
            move |_, fonts, _: &hikari_shell::FontCatalogBarFontsChanged, cx| {
                let families = fonts.read(cx).fonts().to_vec();
                font.update(cx, |f, cx| f.set_families(families, cx));
            },
        ));
        self.ui.font_catalog_bar = Some(bar);
        self.sync_font_catalog_project(cx);
    }

    fn sync_font_catalog_project(&self, cx: &mut Context<Self>) {
        let window = self.document.map(|id| document_settings_window(id, cx));
        if let Some(bar) = self.ui.font_catalog_bar.as_ref() {
            bar.fonts
                .update(cx, |f, cx| f.set_project_window(window, cx));
        }
    }

    fn active_line_style(&self, cx: &App) -> Option<Vec<u8>> {
        let session = self.active_session(cx)?;
        let session = session.read(cx).session();
        let active = session.selection().active?;
        session
            .document()
            .lines()
            .find(|line| line.id == active)
            .map(|line| line.style.clone())
    }

    fn active_line_style_row(&self, cx: &App) -> Option<usize> {
        let name = self.active_line_style(cx)?;
        let session = self.active_session(cx)?;
        document_styles(session.read(cx).session())?
            .iter()
            .position(|style| style.name == name)
    }

    fn edited_lines(&self, cx: &App) -> usize {
        if self.editor.in_store {
            return 0;
        }
        let Some(original) = self.editor.original.as_ref() else {
            return 0;
        };
        self.active_session(cx).map_or(0, |session| {
            session
                .read(cx)
                .session()
                .document()
                .lines()
                .filter(|line| line.style == original.name)
                .count()
        })
    }

    fn editor_column(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let roles = active_theme(cx).roles;
        let muted = colour_to_rgba(roles.muted());
        if !self.editor.active {
            let available = self.active_session(cx).is_some();
            let weak = cx.entity().downgrade();
            return div()
                .flex_1()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(8.0))
                .child(icon("styles", 32.0, roles.muted()))
                .child(
                    div()
                        .text_color(muted)
                        .child(self.t("styles-no-style-chosen", cx)),
                )
                .child(
                    div()
                        .mt(px(4.0))
                        .flex()
                        .flex_row()
                        .gap(px(8.0))
                        .child(
                            Button::new("styleNoneNew", self.t("styles-new-style-bf78622e", cx))
                                .on_click({
                                    let weak = weak.clone();
                                    move |_, window, cx| {
                                        let _ = weak.update(cx, |this, cx| {
                                            let step = StyleStep::New { store: !available };
                                            this.leave_for(step, window, cx);
                                        });
                                    }
                                }),
                        )
                        .child(
                            Button::new(
                                "styleNoneFromCatalog",
                                self.t("styles-from-the-catalogue", cx),
                            )
                            .flat()
                            .disabled(true),
                        ),
                )
                .into_any_element();
        }
        self.request_preview(window, cx);
        let title: SharedString =
            if self.editor.original.is_none() && self.editor.draft.name.is_empty() {
                self.t("styles-new-style-bf78622e", cx)
            } else {
                text(&self.editor.draft.name).into()
            };
        let lines = (!self.editor.in_store && self.editor.original.is_some()).then(|| {
            self.tf(
                "styles-line-s-use-it",
                &[("count", FluentValue::from(self.edited_lines(cx) as i64))],
                cx,
            )
        });
        let small = role_px(TypeRole::SMALL, cx);
        let entity = cx.entity();
        let preview = self.ui.preview.clone();
        let header = div()
            .px(px(24.0))
            .pt(px(12.0))
            .pb(px(12.0))
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .whitespace_nowrap()
                            .overflow_hidden()
                            .text_ellipsis()
                            .child(title),
                    )
                    .children(lines.map(|l| div().text_size(small).text_color(muted).child(l)))
                    .child(div().flex_1())
                    .child(
                        Button::new("styleEditorRevert", self.t("styles-revert-style", cx))
                            .flat()
                            .icon("undo")
                            .disabled(!(self.dirty() && self.editor.original.is_some()))
                            .on_click(cx.listener(|this, _, window, cx| this.revert(window, cx))),
                    ),
            )
            .child(
                div()
                    .relative()
                    .w_full()
                    .h(px(PREVIEW_HEIGHT))
                    .child(
                        canvas(
                            move |bounds, _, cx| {
                                let width = f32::from(bounds.size.width);
                                entity.update(cx, |this, cx| {
                                    if (this.ui.preview_width - width).abs() > 0.5 {
                                        this.ui.preview_width = width;
                                        cx.notify();
                                    }
                                });
                            },
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .inset_0(),
                    )
                    .children(preview.map(|image| img(image).absolute().inset_0().size_full()))
                    .child(
                        div()
                            .absolute()
                            .inset_0()
                            .rounded(px(crate::qt_controls::POPUP_RADIUS))
                            .border_1()
                            .border_color(colour_to_rgba(roles.line())),
                    ),
            );
        div()
            .flex_1()
            .min_w(px(420.0))
            .flex()
            .flex_col()
            .child(header)
            .child(div().h(px(1.0)).w_full().bg(colour_to_rgba(roles.line())))
            .child(self.editor_form(window, cx))
            .into_any_element()
    }
}

/// qt-final's editor grid: four `uniformCellWidths` columns, 12 px apart.
struct GridCells {
    total: f32,
    cells: Option<Vec<(f32, f32)>>,
}

impl GridCells {
    fn new(total: f32) -> Self {
        let cells = (total > 0.0).then(|| hikari_shell::controls::qt_uniform_cells(total, 4, 12.0));
        Self { total, cells }
    }

    fn row(&self, spans: Vec<(usize, AnyElement)>) -> gpui::Div {
        let mut row = div().flex().flex_row().items_start();
        let Some(cells) = self.cells.as_ref() else {
            return row
                .gap(px(12.0))
                .children(spans.into_iter().map(|(span, child)| {
                    let span = span as f32;
                    div()
                        .flex_grow(span)
                        .flex_shrink(span)
                        .flex_basis(px((span - 1.0) * 12.0))
                        .min_w(px(0.0))
                        .child(child)
                }));
        };
        let (mut column, mut end) = (0, 0.0);
        for (span, child) in spans {
            let last = (column + span).min(cells.len()) - 1;
            let x = cells[column.min(last)].0;
            let right = cells[last].0 + cells[last].1;
            row = row.child(
                div()
                    .flex_none()
                    .ml(px(x - end))
                    .w(px(right - x))
                    .child(child),
            );
            end = right;
            column = last + 1;
        }
        row
    }

    fn watch(&self, scroll: &gpui::ScrollHandle) -> AnyElement {
        let (scroll, used) = (scroll.clone(), self.total);
        canvas(
            |_, _, _| {},
            move |_, _, window, _| {
                let total = f32::from(scroll.bounds().size.width) - 48.0;
                if (total - used).abs() > 0.01 {
                    window.on_next_frame(|window, _| window.refresh());
                }
            },
        )
        .absolute()
        .size_0()
        .into_any_element()
    }
}

fn editing_store_new(view: &StyleManagerView) -> bool {
    view.editor.active && view.editor.original.is_none()
}

impl Render for StyleManagerView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let roles = active_theme(cx).roles;
        self.build_font_catalog_bar(window, cx);
        if !self.ui.initial_focus_given {
            self.ui.initial_focus_given = true;
            let list = self.list_focus(false, cx);
            hikari_shell::controls::focus_as_tab(&list, window, cx);
        }
        let sidebar = self.sidebar(window, cx);
        let editor = self.editor_column(window, cx);
        let problem = self.name_problem(cx).is_some();
        let dirty = self.dirty();
        let ok = Button::new("styleEditorOk", self.t("styles-ok", cx))
            .primary()
            .disabled(problem)
            .on_click(cx.listener(|this, _, window, cx| this.commit(true, window, cx)));
        let cancel = Button::new("styleEditorCancel", self.t("styles-cancel", cx))
            .on_click(cx.listener(|_, _, window, _| window.remove_window()));
        let apply = Button::new("styleEditorApply", self.t("styles-apply", cx))
            .disabled(!(dirty && !problem))
            .on_click(cx.listener(|this, _, window, cx| this.commit(false, window, cx)));
        let body = div()
            .flex_1()
            .min_h(px(0.0))
            .flex()
            .flex_row()
            .child(sidebar)
            .child(div().w(px(1.0)).h_full().bg(colour_to_rgba(roles.line())))
            .child(editor)
            .child(div().absolute().children(self.ui.messages.clone()))
            .children(self.ui.context_menu.clone());
        DialogLayout::new(WIDTH)
            .flush()
            .fill()
            .footer_rule()
            .child(body)
            .button(ok)
            .button(cancel)
            .button(apply)
            .render(
                self.t("styles-style-manager", cx),
                window,
                cx,
                |_, window, _| window.remove_window(),
                |this, window, cx| this.commit(true, window, cx),
            )
    }
}

/// What a caller asks the Style manager window to show, like qt-final `StyleManager.qml`'s
/// `showFor`, `showAt`, `newDocumentStyle`, `editStyleAt`, `duplicateDocumentStyle` and
/// `copyStyleToCatalog`. Rows are indexes into the active document's styles.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StyleManagerRequest {
    ShowActiveLineStyle,
    ShowAt(Option<usize>),
    NewDocumentStyle,
    EditStyleAt(usize),
    DuplicateDocumentStyle(usize),
    CopyStyleToCatalog(usize),
}

/// Whether the open Style manager has a style in its editor.
pub(crate) struct StyleManagerEditing(bool);

impl Global for StyleManagerEditing {}

pub(crate) fn style_manager_is_editing(cx: &App) -> bool {
    cx.try_global::<StyleManagerEditing>()
        .is_some_and(|editing| editing.0)
}

fn publish_editing(editing: bool, cx: &mut App) {
    if style_manager_is_editing(cx) != editing {
        cx.set_global(StyleManagerEditing(editing));
    }
}

impl StyleManagerView {
    fn handle_request(
        &mut self,
        request: StyleManagerRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let rows = self
            .active_session(cx)
            .and_then(|s| document_styles(s.read(cx).session()))
            .map_or(0, |styles| styles.len());
        let on_row = |row: usize| (row < rows).then_some(row);
        match request {
            StyleManagerRequest::ShowActiveLineStyle => {
                let row = self.active_line_style_row(cx).unwrap_or(0);
                self.leave_for(StyleStep::choose(rows == 0, row), window, cx);
            }
            StyleManagerRequest::ShowAt(row) => {
                if !self.editor.active
                    && let Some(row) = row.and_then(on_row).or(on_row(0))
                {
                    self.choose(false, row, window, cx);
                }
            }
            StyleManagerRequest::NewDocumentStyle => {
                self.leave_for(StyleStep::New { store: false }, window, cx);
            }
            StyleManagerRequest::EditStyleAt(row) => {
                if let Some(row) = on_row(row) {
                    let step = StyleStep::Choose {
                        store: false,
                        row,
                        name_focus: true,
                    };
                    self.leave_for(step, window, cx);
                }
            }
            StyleManagerRequest::DuplicateDocumentStyle(row) => {
                let row = on_row(row);
                if row.is_some() {
                    self.leave_for(StyleStep::Duplicate { store: false, row }, window, cx);
                }
            }
            StyleManagerRequest::CopyStyleToCatalog(row) => {
                let row = on_row(row);
                if row.is_some() {
                    let step = StyleStep::CopyAcross {
                        to_store: true,
                        row,
                    };
                    self.leave_for(step, window, cx);
                }
            }
        }
        cx.notify();
    }
}

/// Opens the Style manager window, or brings the open one forward, and shows `request` in it.
pub fn request_style_manager(
    request: StyleManagerRequest,
    opener: Option<&mut Window>,
    cx: &mut App,
) -> Result<(), CommandError> {
    if let Some(handle) = open_dialog_handle(STYLE_MANAGER_DIALOG_ID, cx)
        .and_then(|h| h.downcast::<StyleManagerView>())
        && handle
            .update(cx, |view, window, cx| {
                window.activate_window();
                view.handle_request(request, window, cx);
            })
            .is_ok()
    {
        return Ok(());
    }
    open_style_manager_with(request, opener, cx)
}

pub fn open_style_manager_window(
    opener: Option<&mut Window>,
    cx: &mut App,
) -> Result<(), CommandError> {
    request_style_manager(StyleManagerRequest::ShowActiveLineStyle, opener, cx)
}

fn open_style_manager_with(
    request: StyleManagerRequest,
    opener: Option<&mut Window>,
    cx: &mut App,
) -> Result<(), CommandError> {
    let workspace = cx
        .try_global::<WorkspaceHandle>()
        .map(|h| h.0.clone())
        .ok_or_else(|| CommandError::Execution("workspace unavailable".into()))?;
    let settings = cx
        .try_global::<SettingsHandle>()
        .map(|h| h.0.clone())
        .ok_or_else(|| CommandError::Execution("settings unavailable".into()))?;
    let i18n = cx
        .try_global::<hikari_shell::I18nHandle>()
        .map(|h| h.0.clone())
        .ok_or_else(|| CommandError::Execution("i18n unavailable".into()))?;
    let dir = cx
        .try_global::<StyleCatalogDir>()
        .map(|d| d.0.clone())
        .ok_or_else(|| CommandError::Execution("style catalogues unavailable".into()))?;
    let title = crate::with_app_i18n(cx, |i| i.get("styles-style-manager").into_owned());
    let spec = DialogWindowSpec {
        id: STYLE_MANAGER_DIALOG_ID,
        title: title.into(),
        size: size(px(WIDTH), px(HEIGHT)),
        modal: false,
        resizable: true,
        plain_initial_focus: false,
    };
    open_dialog_window(spec, opener, cx, move |window, cx| {
        let mut view = StyleManagerView::new(dir, workspace, settings, i18n, cx);
        view.set_visible(true, cx);
        cx.observe_self(|view, cx| publish_editing(view.editor.active, cx))
            .detach();
        cx.on_release(|_, cx| publish_editing(false, cx)).detach();
        view.follow_catalogue(cx);
        view.handle_request(request, window, cx);
        view
    });
    Ok(())
}
