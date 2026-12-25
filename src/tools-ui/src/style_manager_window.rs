use gpui_component::input::{InputEvent, InputState};
use hikari_shell::controls::{
    Button, CheckBox, ComboBox, ControlColours, FieldAlign, TextField, TierTransfer, ToolButton,
    drawn_button, int_input, with_tooltip,
};
use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;

use gpui::{
    AnyElement, App, AppContext as _, Bounds, ClickEvent, Context, Entity, Focusable as _,
    FontWeight, Global, IntoElement, KeyDownEvent, ParentElement as _, PathBuilder, Pixels, Render,
    SharedString, Styled as _, Subscription, Window, canvas, div, point, prelude::*, px, relative,
    size,
};
use hikari_a11y::ControlA11yExt as _;
use hikari_accounts::cloud_styles::{extra_font_names, extract_font_names};
use hikari_hss_session::HssBinding;
use hikari_i18n::{FluentArgs, FluentValue};
use hikari_settings::{WindowId, ids};
use hikari_shell::font_scan::{FontScan, FontScanHandle};
use hikari_shell::style_preview::{
    PreviewChip, StyleSample, style_preview, style_preview_on_video,
};
use hikari_shell::{
    ActiveDocumentChanged, ColourPickerOptions, ColourPopover, ColourPopoverEvent, CommandError,
    ContextMenuHost, DialogButton, DialogButtonRole, DialogHost, DialogSpec, Keymap, KeymapHandle,
    LayoutDirection, LocaleChanged, LocaleDirectionExt as _, NoticeSeverity, SettingsHandle,
    TagColour, ToastHandle, ToastLevel, TypeRole, UiFont, WorkspaceHandle, active_theme,
    colour_to_rgba, document_settings_window, program_direction, set_window_title,
};
use hikari_subtitle::{Colour as StyleColour, StyleValues};
use hikari_theme::{Colour, Roles};
use hikari_tools::style_manager::{
    ClashChoice, StyleList, StyleMove, Tier, compare_styles, copy_style_changes, document_styles,
    set_document_styles, style_field,
};

use crate::dialog_window::{DialogLayout, DialogWindowSpec, open_dialog_of, open_dialog_window};
use crate::qt_controls::{RADIUS, icon, role_px, text_width_at};
pub use crate::style_catalogue_actions::CopyTarget;
use crate::style_catalogue_actions::{CatalogueUi, ListsKey};
use crate::style_choice::ListCursor;
use crate::style_following::SeenBesideStyles;
use crate::style_included::{AfterIncludedEdit, PendingIncludedEdit};
use crate::style_manager_panel::{StyleColourSlot, StyleManagerView};
use crate::style_row::{
    RowData, RowMarks, StyleRowOptions, included_file_label, missing_extra_font, missing_font,
    missing_font_text, rgb, style_row,
};
use crate::style_rows::StyleRows;
use crate::style_use::StyleUse;

pub const STYLE_MANAGER_DIALOG_ID: &str = "styleManager";
const WIDTH: f32 = 1021.0;
const HEIGHT: f32 = 630.0;
const SIDEBAR_WIDTH: f32 = 340.0;
const SIDEBAR_MARGIN: f32 = 12.0;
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

    fn style_field(self) -> u32 {
        match self {
            Self::Size => style_field::FONT_SIZE,
            Self::Outline => style_field::OUTLINE_WIDTH,
            Self::Shadow => style_field::SHADOW_WIDTH,
            Self::ScaleX => style_field::SCALE_X,
            Self::ScaleY => style_field::SCALE_Y,
            Self::Angle => style_field::ANGLE,
            Self::Spacing => style_field::SPACING,
            Self::MarginLeft => style_field::MARGIN_LEFT,
            Self::MarginRight => style_field::MARGIN_RIGHT,
            Self::MarginVertical => style_field::MARGIN_VERTICAL,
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

fn colour_field_of(slot: StyleColourSlot) -> u32 {
    match slot {
        StyleColourSlot::Primary => style_field::PRIMARY,
        StyleColourSlot::Secondary => style_field::SECONDARY,
        StyleColourSlot::Outline => style_field::OUTLINE,
        StyleColourSlot::Back => style_field::SHADOW,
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

fn tag_colour(colour: StyleColour) -> TagColour {
    let channel = |value: i64| value.clamp(0, 255) as u8;
    TagColour {
        r: channel(colour.r),
        g: channel(colour.g),
        b: channel(colour.b),
        a: channel(colour.a),
    }
}

fn style_colour(colour: TagColour) -> StyleColour {
    StyleColour {
        r: i64::from(colour.r),
        g: i64::from(colour.g),
        b: i64::from(colour.b),
        a: i64::from(colour.a),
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

pub(crate) fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

pub(crate) struct Widgets {
    pub(crate) filter: Entity<InputState>,
    pub(crate) name: Entity<InputState>,
    sample: Entity<InputState>,
    pub(crate) font: Entity<hikari_shell::FontFamilyBoxView>,
    numbers: Vec<Entity<InputState>>,
    alphas: Vec<Entity<InputState>>,
    colour_picker: Entity<ColourPopover>,
}

struct DrawnRow {
    listed_at: Option<usize>,
    data: RowData,
    marks: RowMarks,
}

#[derive(Default)]
pub(crate) struct WindowUi {
    widgets: Option<Widgets>,
    subs: Vec<Subscription>,
    pub(crate) document_sub: Option<Subscription>,
    pub(crate) seen_styles: StyleList,
    pub(crate) seen_beside_styles: SeenBesideStyles,
    pub(crate) style_use: StyleUse,
    pub(crate) still: crate::style_still::PreviewStill,
    picks_mixed_colour: bool,
    swatch_bounds: [Rc<Cell<Bounds<Pixels>>>; 4],
    pub(crate) problem: Option<String>,
    pub(crate) messages: Option<Entity<DialogHost>>,
    context_menu: Option<Entity<ContextMenuHost>>,
    unsaved_step: Option<(StyleStep, ListsKey)>,
    pub(crate) pending_included: Option<PendingIncludedEdit>,
    pub(crate) rename_lines: bool,
    loading: bool,
    editor_scroll: gpui::ScrollHandle,
    font_catalog_bar: Option<hikari_shell::FontCatalogBarHandle>,
    font_catalog_bar_built: bool,
    list_focus: Option<[gpui::FocusHandle; 2]>,
    more_button_bounds: [Rc<Cell<Bounds<Pixels>>>; 2],
    pub(crate) catalogue: CatalogueUi,
    initial_focus_given: bool,
    sidebar_width: Pixels,
    pub(crate) cursors: [ListCursor; 2],
    pub(crate) style_rows: [StyleRows; 2],
}

/// What takes the Style manager away from the style being edited.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StyleStep {
    Choose {
        store: bool,
        rows: Vec<usize>,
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
        to: CopyTarget,
        row: Option<usize>,
    },
    CopyFromCatalogue(Vec<usize>),
    EditNamed(String),
    LoadFromFile {
        store: bool,
    },
    NewCatalogue {
        name: String,
        tier: Tier,
    },
    SendCatalogue {
        transfer: TierTransfer,
        choice: ClashChoice,
    },
    ChooseCatalog {
        name: String,
        tier: String,
    },
    ChooseCloud,
    SaveToCloud {
        from_store: bool,
        row: Option<usize>,
    },
    CopyPluginCatalogue,
    DeleteUnused,
    FollowDocument,
}

impl StyleStep {
    fn choose(store: bool, row: usize) -> Self {
        Self::Choose {
            store,
            rows: vec![row],
            name_focus: false,
        }
    }
}

impl StyleManagerView {
    pub(crate) fn t(&self, key: &str, cx: &App) -> SharedString {
        SharedString::from(self.i18n.read(cx).get(key).into_owned())
    }

    pub(crate) fn tf(
        &self,
        key: &str,
        args: &[(&str, FluentValue<'static>)],
        cx: &App,
    ) -> SharedString {
        let mut fluent = FluentArgs::new();
        for (name, value) in args {
            fluent.set(*name, value.clone());
        }
        SharedString::from(self.i18n.read(cx).format(key, &fluent))
    }

    pub(crate) fn window_widgets(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> &Widgets {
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
            let settings = self.settings.clone();
            let colour_picker = cx.new({
                let i18n = i18n.clone();
                |cx| ColourPopover::installed(i18n, settings, WindowId(0), cx)
            });
            self.ui.messages = Some(cx.new(|_| DialogHost::new(i18n.clone())));
            let keymap = cx
                .try_global::<KeymapHandle>()
                .map_or_else(Keymap::with_defaults, |k| k.0.read(cx).keymap().clone());
            self.ui.context_menu = Some(cx.new(|_| ContextMenuHost::new(i18n, keymap)));
            let workspace = self.workspace.clone();
            let i18n = self.i18n.clone();
            let mut subs = vec![
                cx.subscribe_in(&colour_picker, window, Self::colour_picked),
                cx.subscribe_in(&i18n, window, |this, _, _: &LocaleChanged, window, cx| {
                    set_window_title(this.t("styles-style-manager", cx), window, cx);
                    let placeholder = this.t("styles-filter-styles", cx);
                    let font_label = this.t("styles-font-dfe3b88c", cx);
                    if let Some(w) = &this.ui.widgets {
                        w.filter.update(cx, |field, cx| {
                            field.set_placeholder(placeholder, window, cx)
                        });
                        w.font.update(cx, |font, cx| font.set_label(font_label, cx));
                    }
                    cx.notify();
                }),
                cx.subscribe_in(
                    &workspace,
                    window,
                    |this, _, _: &ActiveDocumentChanged, window, cx| {
                        this.follow_active_document(window, cx);
                    },
                ),
                cx.subscribe_in(&filter, window, |this, _, event: &InputEvent, _, cx| {
                    if matches!(event, InputEvent::Change) {
                        this.drop_hidden(cx);
                    }
                }),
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
                    let mixed = this.is_mixed(style_field::FONT_NAME);
                    if this.ui.loading
                        || mixed && family.is_empty()
                        || !mixed && family.as_bytes() == this.editor.draft.fontname.as_slice()
                    {
                        return;
                    }
                    this.editor.draft.fontname = family.clone().into_bytes();
                    this.edited(style_field::FONT_NAME, cx);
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
                    move |this, input, event: &InputEvent, window, cx| {
                        if !matches!(event, InputEvent::Change) || this.ui.loading {
                            return;
                        }
                        input.update(cx, |input, cx| input.set_placeholder("", window, cx));
                        *field.value(&mut this.editor.draft) =
                            input.read(cx).value().as_bytes().to_vec();
                        this.edited(field.style_field(), cx);
                    },
                ));
            }
            for (slot, entity) in COLOUR_SLOTS.iter().zip(&alphas) {
                let slot = *slot;
                subs.push(cx.subscribe_in(
                    entity,
                    window,
                    move |this, input, event: &InputEvent, window, cx| {
                        if !matches!(event, InputEvent::Change) || this.ui.loading {
                            return;
                        }
                        input.update(cx, |input, cx| input.set_placeholder("", window, cx));
                        if let Ok(alpha) = input.read(cx).value().trim().parse::<i64>()
                            && (0..=255).contains(&alpha)
                        {
                            colour_of(&mut this.editor.draft, slot).a = alpha;
                            this.edited(colour_field_of(slot), cx);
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
                colour_picker,
            });
            self.watch_document(window, cx);
            self.watch_video(cx);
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
        let current = (!self.is_mixed(style_field::BORDER_STYLE)).then_some(current);
        let combo = ComboBox::new("styleBorder", items, current);
        self.select_with(
            combo,
            |this, i, _, cx| {
                this.editor.draft.border_style = BORDER_CODES[i.min(2)];
                this.edited(style_field::BORDER_STYLE, cx);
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
        let current = (!self.is_mixed(style_field::ENCODING)).then_some(current);
        let combo = ComboBox::new("styleEncoding", items, current);
        self.select_with(
            combo,
            |this, i, _, cx| {
                let label = this.t(ENCODINGS[i.min(ENCODINGS.len() - 1)], cx);
                let code = label.split(' ').next().unwrap_or("1").to_owned();
                this.editor.draft.encoding = code.into_bytes();
                this.edited(style_field::ENCODING, cx);
            },
            cx,
        )
    }

    fn persist_preview_text(&mut self, cx: &mut Context<Self>) {
        let value = self.preview_text.clone();
        if let Some(settings) = cx.try_global::<SettingsHandle>().map(|h| h.0.clone()) {
            settings.update(cx, |s, cx| {
                let _ = s.set(ids::STYLES_PREVIEW_TEXT, value, cx);
            });
        }
    }

    pub(crate) fn load_widgets(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(w) = self.ui.widgets.as_ref() else {
            return;
        };
        let draft = self.editor.draft.clone();
        let name = w.name.clone();
        let font = w.font.clone();
        let numbers = w.numbers.clone();
        let alphas = w.alphas.clone();
        let several = self.t("styles-multiple-values-7270da83", cx);
        let several_names = self.edits_several();
        let mixed = self.editor.mixed;
        let shown = |value: String, hidden: bool, placeholder: &SharedString| {
            if hidden {
                (String::new(), placeholder.clone())
            } else {
                (value, SharedString::default())
            }
        };
        let fill = |field: &Entity<InputState>,
                    (value, placeholder): (String, SharedString),
                    window: &mut Window,
                    cx: &mut Context<Self>| {
            field.update(cx, |f, cx| {
                f.set_value(value, window, cx);
                f.set_placeholder(placeholder, window, cx);
            });
        };
        self.ui.loading = true;
        fill(
            &name,
            shown(text(&draft.name), several_names, &several),
            window,
            cx,
        );
        let (family, placeholder) = shown(
            text(&draft.fontname),
            mixed & style_field::FONT_NAME != 0,
            &several,
        );
        font.update(cx, |f, cx| {
            f.take_typed();
            f.set_text(&family, window, cx);
            f.set_placeholder(&placeholder, window, cx);
        });
        if let Some(bar) = self.ui.font_catalog_bar.as_ref() {
            let family = text(&draft.fontname);
            bar.fonts.update(cx, |f, cx| f.set_font_name(family, cx));
        }
        let mut d = draft.clone();
        for (field, entity) in NUMBER_FIELDS.iter().zip(&numbers) {
            let hidden = mixed & field.style_field() != 0;
            let value = text(field.value(&mut d));
            fill(entity, shown(value, hidden, &several), window, cx);
        }
        for (slot, entity) in COLOUR_SLOTS.iter().zip(&alphas) {
            let hidden = mixed & colour_field_of(*slot) != 0;
            let value = colour_of(&mut d, *slot).a.to_string();
            fill(entity, shown(value, hidden, &"–".into()), window, cx);
        }
        self.ui.loading = false;
        cx.notify();
    }

    pub(crate) fn document_rows(&self, cx: &mut App) -> Option<Vec<RowData>> {
        let session = self.active_session(cx)?;
        let (styles, included_files) = {
            let session = session.read(cx).session();
            let styles = document_styles(session)?;
            let mut included_files = std::collections::HashMap::new();
            if let Some(binding) = HssBinding::of(session.document()) {
                for style in &styles {
                    if let Some(file) = binding.included_style_file(session.document(), &style.name)
                    {
                        included_files.insert(style.name.clone(), included_file_label(file));
                    }
                }
            }
            (styles, included_files)
        };
        Some(
            styles
                .into_iter()
                .map(|style| RowData {
                    lines: Some(self.ui.style_use.lines(&style.name)),
                    missing: missing_font(&style, cx),
                    missing_extra_font: None,
                    cloud_fonts: Vec::new(),
                    included_from: included_files.get(&style.name).cloned(),
                    style,
                })
                .collect(),
        )
    }

    fn store_rows(&self, cx: &mut App) -> Vec<RowData> {
        if self.catalogs.in_cloud() {
            return self
                .catalogs
                .cloud_slots()
                .iter()
                .map(|slot| RowData {
                    lines: None,
                    missing: missing_font(&slot.style, cx),
                    missing_extra_font: missing_extra_font(&slot.style, &slot.fonts, cx),
                    cloud_fonts: slot.fonts.clone(),
                    included_from: None,
                    style: slot.style.clone(),
                })
                .collect();
        }
        self.catalogs
            .styles()
            .clone()
            .into_iter()
            .map(|style| RowData {
                lines: None,
                missing: missing_font(&style, cx),
                missing_extra_font: None,
                cloud_fonts: Vec::new(),
                included_from: None,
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
        self.choose_rows(store, vec![row], window, cx);
    }

    pub(crate) fn forget_edit_state(&mut self) {
        self.forget_problem();
        self.ui.rename_lines = true;
    }

    pub(crate) fn forget_problem(&mut self) {
        self.ui.problem = None;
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

    pub(crate) fn focus_name(&self, window: &mut Window, cx: &mut Context<Self>) {
        cx.defer_in(window, |this, window, cx| {
            let name = this.window_widgets(window, cx).name.clone();
            window.focus(&name.read(cx).focus_handle(cx), cx);
            name.update(cx, |field, cx| field.select_all(window, cx));
        });
    }

    /// Takes `step` now, or once the user has answered what happens to a changed style.
    pub fn leave_for(&mut self, step: StyleStep, window: &mut Window, cx: &mut Context<Self>) {
        if self.ui.unsaved_step.is_some() || self.ui.pending_included.is_some() {
            return;
        }
        self.finish_colour_pick(window, cx);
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
        self.ui.unsaved_step = Some((step, self.lists_key(cx)));
        cx.notify();
    }

    /// `answer` is `"apply"`, `"discard"`, or anything else to stay on the changed style.
    pub fn answer_unsaved(
        &mut self,
        answer: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((step, since)) = self.ui.unsaved_step.take() else {
            return;
        };
        let names_old_rows = step != StyleStep::FollowDocument && self.lists_key(cx) != since;
        match answer {
            _ if names_old_rows => {}
            Some("apply")
                if self.ask_if_included(
                    AfterIncludedEdit::Step(step.clone(), since.clone()),
                    window,
                    cx,
                ) =>
            {
                return;
            }
            Some("apply") if self.apply_edit(window, cx) => self.take_step(step, window, cx),
            Some("apply") if step == StyleStep::FollowDocument => {
                let reason = self.name_problem(cx).unwrap_or_default();
                if !self.apply_without_renaming(&reason, window, cx) {
                    self.report_dropped(reason, cx);
                }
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
        if self.document == workspace.active_document()
            || self.ui.unsaved_step.is_some()
            || self.ui.pending_included.is_some()
        {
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

    pub(crate) fn take_step(
        &mut self,
        step: StyleStep,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match step {
            StyleStep::Choose {
                store,
                rows,
                name_focus,
            } => {
                self.choose_rows(store, rows, window, cx);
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
            StyleStep::CopyAcross { to, row } => {
                let from_catalogue = !matches!(to, CopyTarget::Catalogue | CopyTarget::Cloud);
                if let Some(row) = row {
                    self.choose(from_catalogue, row, window, cx);
                }
                let rows = self.selected_rows(from_catalogue).to_vec();
                self.copy_rows(to, rows, window, cx);
            }
            StyleStep::CopyFromCatalogue(rows) => {
                self.copy_rows(CopyTarget::File, rows, window, cx);
            }
            StyleStep::EditNamed(name) => self.edit_named(name, window, cx),
            StyleStep::LoadFromFile { store } => self.pick_style_file(store, window, cx),
            StyleStep::NewCatalogue { name, tier } => {
                self.make_catalogue(&name, tier, window, cx);
            }
            StyleStep::SendCatalogue { transfer, choice } => {
                self.send_catalogue(transfer, &choice, window, cx);
            }
            StyleStep::ChooseCatalog { name, tier } => {
                self.show_catalogue(&name, &tier, window, cx);
            }
            StyleStep::ChooseCloud => self.show_cloud_tier(window, cx),
            StyleStep::SaveToCloud { from_store, row } => {
                if let Some(row) = row {
                    self.choose(from_store, row, window, cx);
                }
                let rows = self.selected_rows(from_store).to_vec();
                self.copy_rows_to_cloud(from_store, rows, window, cx);
            }
            StyleStep::CopyPluginCatalogue => self.copy_plugin_catalogue(window, cx),
            StyleStep::DeleteUnused => self.delete_unused(window, cx),
            StyleStep::FollowDocument => {
                self.document = self.workspace.read(cx).active_document();
                self.watch_document(window, cx);
                self.watch_video(cx);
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

    pub(crate) fn report_dropped(&self, reason: String, cx: &mut Context<Self>) {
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
        let message = if self.edits_several() {
            let count = FluentValue::from(self.selected_rows(self.editor.in_store).len() as i64);
            self.tf("styles-apply-the-changes-to-the", &[("count", count)], cx)
        } else {
            let name = FluentValue::from(self.edited_name());
            self.tf("styles-apply-the-changes-to", &[("arg1", name)], cx)
        }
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

    pub(crate) fn dirty(&self) -> bool {
        self.editor.active
            && self
                .editor
                .original
                .as_ref()
                .is_none_or(|orig| *orig != self.editor.draft || self.changed_fields() != 0)
            || self.editor.active && self.editor.direction.is_some()
    }

    /// The `style_field` bits that Apply writes to the edited styles.
    pub(crate) fn changed_fields(&self) -> u32 {
        let editor = &self.editor;
        editor.original.as_ref().map_or(0, |original| {
            compare_styles(original, &editor.draft) | editor.opened_mixed & !editor.mixed
        })
    }

    fn is_mixed(&self, field: u32) -> bool {
        self.editor.mixed & field != 0
    }

    pub(crate) fn edited(&mut self, field: u32, cx: &mut Context<Self>) {
        self.editor.mixed &= !field;
        self.ui.problem = None;
        cx.notify();
    }

    pub(crate) fn name_problem(&self, cx: &App) -> Option<String> {
        if !self.editor.active {
            return None;
        }
        if self.editor.draft.name.iter().all(u8::is_ascii_whitespace) {
            return Some(self.t("styles-a-style-needs-a-name", cx).to_string());
        }
        self.name_clash(cx).or_else(|| self.ui.problem.clone())
    }

    fn name_clash(&self, cx: &App) -> Option<String> {
        let editor = &self.editor;
        let name = &editor.draft.name;
        if self.edits_several() || editor.original.as_ref().is_some_and(|o| o.name == *name) {
            return None;
        }
        let (styles, text_key) = if editor.in_store {
            (self.catalogs.styles(), "styles-the-catalogue-already-has-a")
        } else {
            (&self.ui.seen_styles, "styles-this-file-already-has-a")
        };
        (styles.iter().enumerate())
            .any(|(row, style)| editor.row != Some(row) && style.name == *name)
            .then(|| {
                let args = [("arg1", FluentValue::from(text(name)))];
                self.tf(text_key, &args, cx).to_string()
            })
    }

    pub(crate) fn commit(&mut self, close: bool, window: &mut Window, cx: &mut Context<Self>) {
        let after = if close {
            AfterIncludedEdit::Close
        } else {
            AfterIncludedEdit::Stay
        };
        if self.ask_if_included(after, window, cx) {
            return;
        }
        if self.apply_edit(window, cx) && close {
            window.remove_window();
        }
    }

    pub(crate) fn apply_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.dirty() {
            return true;
        }
        if self.name_problem(cx).is_some() {
            return false;
        }
        let store = self.editor.in_store;
        let selected = if self.edits_several() {
            self.selected_rows(store).to_vec()
        } else {
            Vec::new()
        };
        let rename = self.ui.rename_lines;
        match self.commit_edit(self.editor.draft.clone(), selected.clone(), rename, cx) {
            Ok(row) => {
                let rows = if selected.is_empty() {
                    vec![row]
                } else {
                    selected
                };
                self.choose_rows(store, rows, window, cx);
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
        self.editor.direction = None;
        match self.editor.original.clone() {
            Some(original) => {
                self.editor.draft = original;
                self.editor.mixed = self.editor.opened_mixed;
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
        cx: &mut Context<Self>,
    ) -> Option<R> {
        if self.catalogs.in_cloud() || self.catalogs.read_only() {
            return None;
        }
        let out = change(self.catalogs.styles_mut());
        self.catalogs.mark_changed();
        self.store_catalogue(cx);
        Some(out)
    }

    pub fn delete_selected(&mut self, store: bool, window: &mut Window, cx: &mut Context<Self>) {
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
            if self.catalogs.in_cloud() {
                if self.catalogs.read_only() {
                    return;
                }
                let ids: Vec<String> = rows
                    .iter()
                    .filter_map(|&row| self.catalogs.cloud_slot(row).map(|s| s.id.clone()))
                    .collect();
                if let Some(cloud) = self.cloud_controller(cx) {
                    if let Err(err) = cloud.update(cx, |c, cx| c.delete_styles(&ids, cx)) {
                        let title = self.t("styles-cloud-delete-failed", cx).to_string();
                        let detail = self.format_cloud_error(err, cx);
                        if let Some(toasts) = cx.try_global::<ToastHandle>().map(|h| h.0.clone()) {
                            toasts.update(cx, |host, cx| {
                                host.push_notice(ToastLevel::Warning, title, detail, cx);
                            });
                        }
                        return;
                    }
                    self.sync_cloud_catalog(cloud, cx);
                }
            } else {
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
                self.store_catalogue(cx);
            }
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
            self.see_document(cx);
        }
        self.set_selected_rows(store, Vec::new());
        let left = self.shown_of(store, &[0], cx);
        if self.editor.active && self.editor.in_store == store {
            self.choose_rows(store, left, window, cx);
        } else {
            self.set_selected_rows(store, left);
        }
        cx.notify();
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

fn several_values_mark(roles: &Roles) -> gpui::Div {
    div()
        .absolute()
        .left(px(8.0))
        .bottom(px(3.0))
        .w(px(8.0))
        .h(px(2.0))
        .rounded(px(1.0))
        .bg(colour_to_rgba(roles.muted()))
}

fn several_colours_hatch(paper: Colour, ink: Colour) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, (), window, _| {
            window.paint_quad(gpui::fill(bounds, colour_to_rgba(paper)));
            let mask = gpui::ContentMask { bounds };
            window.with_content_mask(Some(mask), |window| {
                let (width, height) = (bounds.size.width, bounds.size.height);
                let mut lines = PathBuilder::stroke(px(1.0));
                let mut x = -height;
                while x < width {
                    lines.move_to(bounds.bottom_left() + point(x, px(0.0)));
                    lines.line_to(bounds.origin + point(x + height, px(0.0)));
                    x += px(6.0);
                }
                if let Ok(lines) = lines.build() {
                    window.paint_path(lines, colour_to_rgba(ink));
                }
            });
        },
    )
    .absolute()
    .inset_0()
}

pub(crate) fn measured(bounds: &Rc<Cell<Bounds<Pixels>>>, child: AnyElement) -> gpui::Div {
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
        let dir = program_direction(cx);
        let roles = active_theme(cx).roles;
        let selected = if store {
            !self.store_selected.is_empty()
        } else {
            !self.doc_selected.is_empty()
        };
        let in_cloud = store && self.catalogs.in_cloud();
        let cloud_at_limit = in_cloud && self.catalogs.cloud_at_limit();
        let can_add = enabled && !cloud_at_limit;
        let limit_tip = cloud_at_limit.then(|| {
            self.tf(
                "styles-cloud-limit-reached",
                &[
                    (
                        "count",
                        FluentValue::from(self.catalogs.cloud_count() as i64),
                    ),
                    (
                        "limit",
                        FluentValue::from(self.catalogs.cloud_limit() as i64),
                    ),
                ],
                cx,
            )
        });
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
            .flex_row_for(dir)
            .items_center()
            .gap(px(2.0))
            .flex_1()
            .child(tool_button(
                id("New"),
                "add",
                limit_tip
                    .clone()
                    .unwrap_or_else(|| self.t("styles-new-style-bf78622e", cx))
                    .into(),
                can_add,
                false,
                &roles,
                act(|this, store, window, cx| {
                    this.leave_for(StyleStep::New { store }, window, cx);
                }),
            ))
            .child(tool_button(
                id("Copy"),
                "duplicate",
                limit_tip
                    .clone()
                    .unwrap_or_else(|| self.t("styles-duplicate", cx))
                    .into(),
                can_add && selected,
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
                act(|this, store, window, cx| this.delete_selected(store, window, cx)),
            ))
            .child(separator(&roles))
            .child(tool_button(
                id("MoveUp"),
                "move-up",
                ToolLabel::keyed(self.t("styles-move-up", cx), "Alt+Up"),
                enabled && selected && !in_cloud,
                false,
                &roles,
                act(|this, store, window, cx| {
                    this.move_selected(store, StyleMove::Up, window, cx);
                }),
            ))
            .child(tool_button(
                id("MoveDown"),
                "move-down",
                ToolLabel::keyed(self.t("styles-move-down", cx), "Alt+Down"),
                enabled && selected && !in_cloud,
                false,
                &roles,
                act(|this, store, window, cx| {
                    this.move_selected(store, StyleMove::Down, window, cx);
                }),
            ))
            .child(separator(&roles))
            .child(measured(
                &self.ui.catalogue.load_buttons[usize::from(store)],
                tool_button(
                    id("Load"),
                    "import",
                    limit_tip
                        .unwrap_or_else(|| self.t("styles-load-from-a-file", cx))
                        .into(),
                    can_add,
                    false,
                    &roles,
                    act(|this, store, window, cx| {
                        this.leave_for(StyleStep::LoadFromFile { store }, window, cx);
                    }),
                ),
            ))
            .child(div().flex_1())
            .child(measured(
                self.more_button_bounds(store),
                tool_button(
                    id("More"),
                    "panel-menu",
                    self.t("styles-more-options", cx).into(),
                    enabled || in_cloud,
                    false,
                    &roles,
                    act(|this, store, window, cx| this.open_more_menu(store, window, cx)),
                ),
            ))
            .into_any_element()
    }

    pub(crate) fn edited_list_focus(&self) -> Option<gpui::FocusHandle> {
        let lists = self.ui.list_focus.as_ref()?;
        Some(lists[usize::from(self.editor.in_store)].clone())
    }

    pub(crate) fn list_focus(&mut self, store: bool, cx: &mut Context<Self>) -> gpui::FocusHandle {
        let handles = self
            .ui
            .list_focus
            .get_or_insert_with(|| [cx.focus_handle(), cx.focus_handle()]);
        handles[usize::from(store)].clone()
    }

    fn list_frame(
        &self,
        store: bool,
        focus: gpui::FocusHandle,
        rows: Option<AnyElement>,
        empty: Option<SharedString>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (id, bar, label) = if store {
            ("storeStyles", "storeStylesBar", "styles-catalogue-styles")
        } else {
            ("assStyles", "assStylesBar", "styles-styles-in-this-file")
        };
        let list = self.ui.style_rows[usize::from(store)].list();
        let roles = active_theme(cx).roles;
        let empty = empty.filter(|_| rows.is_none());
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
                    .role(gpui::accesskit::Role::List)
                    .aria_label(self.t(label, cx))
                    .track_focus(&focus)
                    .on_key_down(cx.listener(move |this, event, window, cx| {
                        this.list_key(store, event, window, cx);
                    }))
                    .size_full()
                    .children(rows),
            )
            .child(hikari_shell::controls::ScrollBar::vertical(bar, list).at_edge())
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
                    .child(div().w_full().child(text))
            }))
            .into_any_element()
    }

    pub(crate) fn filter_text(&self, cx: &App) -> String {
        self.ui
            .widgets
            .as_ref()
            .map_or_else(String::new, |widgets| {
                widgets.filter.read(cx).value().trim().to_lowercase()
            })
    }

    fn list_rows(
        &mut self,
        store: bool,
        rows: Vec<RowData>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let names = rows.iter().map(|row| row.style.name.as_slice());
        let shown = self.visible_rows(store, names, cx);
        let edits_here = self.editor.active && self.editor.in_store == store;
        let unapplied = edits_here && self.dirty();
        let line_style = self.active_line_style(cx).filter(|_| !store);
        let current = (self.list_focus(store, cx).is_focused(window))
            .then_some(self.ui.cursors[usize::from(store)].row)
            .flatten();
        let selected = self.selected_rows(store);
        let mut rows: Vec<Option<RowData>> = rows.into_iter().map(Some).collect();
        let mut drawn: Vec<DrawnRow> = shown
            .into_iter()
            .filter_map(|row| {
                let data = rows.get_mut(row)?.take()?;
                let chosen = selected.contains(&row);
                let marks = RowMarks {
                    chosen,
                    unapplied: unapplied && chosen,
                    marked: line_style.as_ref() == Some(&data.style.name),
                    focused: current == Some(row),
                };
                Some(DrawnRow {
                    listed_at: Some(row),
                    data,
                    marks,
                })
            })
            .collect();
        if edits_here && self.editor.original.is_none() {
            let style = self.editor.draft.clone();
            drawn.push(DrawnRow {
                listed_at: None,
                data: RowData {
                    lines: (!store).then_some(0),
                    missing: missing_font(&style, cx),
                    missing_extra_font: None,
                    cloud_fonts: Vec::new(),
                    included_from: None,
                    style,
                },
                marks: RowMarks {
                    chosen: true,
                    unapplied: true,
                    marked: false,
                    focused: false,
                },
            });
        }
        if drawn.is_empty() {
            return None;
        }
        let names = drawn.iter().map(|row| row.data.style.name.clone());
        let names = names.collect();
        let render_row = cx.processor(move |this, at: usize, window, cx| {
            this.list_row(store, &drawn[at], window, cx)
        });
        let list = self.ui.style_rows[usize::from(store)].draw(names, window, render_row);
        Some(list.into_any_element())
    }

    fn list_row(
        &self,
        store: bool,
        drawn: &DrawnRow,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let prefix = if store { "storeRow" } else { "assRow" };
        let row = drawn.listed_at;
        let id = row.map_or_else(
            || format!("{prefix}Pending"),
            |row| format!("{prefix}{row}"),
        );
        let on_click = cx.listener(move |this, event: &ClickEvent, window, cx| {
            if let Some(row) = row {
                this.click_row(store, row, event, window, cx);
            }
        });
        style_row(
            StyleRowOptions {
                id: SharedString::from(id),
                row: &drawn.data,
                marks: drawn.marks,
                sample: &self.preview_text,
                trailing_count: true,
                i18n: &self.i18n,
            },
            on_click,
            window,
            cx,
        )
    }

    /// Makes room for the catalogue row beside its tier chip, and the window wider by as much.
    fn widen_sidebar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Pixels {
        let shown = self.ui.sidebar_width.max(px(SIDEBAR_WIDTH));
        let row = self.catalogue_row_width(window, cx);
        let width = (row + px(2.0 * SIDEBAR_MARGIN)).max(px(SIDEBAR_WIDTH));
        if width > shown {
            window.on_next_frame(move |window, cx| {
                let size = window.viewport_size();
                let wanted = gpui::size(size.width + width - shown, size.height);
                hikari_dock::resize_on_screen(window, wanted, cx);
            });
        }
        self.ui.sidebar_width = width.max(shown);
        width
    }

    fn sidebar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let dir = program_direction(cx);
        let roles = active_theme(cx).roles;
        let w = self.window_widgets(window, cx);
        let filter = w.filter.clone();
        let doc_rows = self.document_rows(cx);
        let available = doc_rows.is_some();
        let doc_rows = doc_rows.unwrap_or_default();
        let store_rows = self.store_rows(cx);
        let doc_focus = self.list_focus(false, cx);
        let store_focus = self.list_focus(true, cx);
        let doc_empty = if !available {
            Some(self.t("styles-this-document-has-no-ass", cx))
        } else if doc_rows.is_empty() {
            Some(self.t("styles-no-styles-in-this-file", cx))
        } else {
            None
        };
        let doc_list = self.list_rows(false, doc_rows, window, cx);
        let store_list = self.list_rows(true, store_rows, window, cx);
        let heading = |label: SharedString| {
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .ms_for(dir.flipped(), px(8.0))
                .whitespace_nowrap()
                .child(label)
        };
        let weak = cx.entity().downgrade();
        let copy_button = |id: &'static str,
                           role: &'static str,
                           label: SharedString,
                           tip: SharedString,
                           enabled: bool,
                           to: CopyTarget| {
            let weak = weak.clone();
            Button::new(id, label)
                .flat()
                .icon(role)
                .elide()
                .tooltip(tip)
                .disabled(!enabled)
                .on_click(move |_, window, cx| {
                    let step = StyleStep::CopyAcross { to, row: None };
                    let _ = weak.update(cx, |this, cx| this.leave_for(step, window, cx));
                })
        };
        let read_only = self.catalogs.read_only();
        let in_cloud = self.catalogs.in_cloud();
        let cloud_at_limit = in_cloud && self.catalogs.cloud_at_limit();
        let doc_selected = !self.doc_selected.is_empty();
        let store_selected = !self.store_selected.is_empty();
        let (to_store_label, to_store_tip, to_store_enabled) = if in_cloud {
            let tip = if cloud_at_limit {
                self.tf(
                    "styles-cloud-limit-reached",
                    &[
                        (
                            "count",
                            FluentValue::from(self.catalogs.cloud_count() as i64),
                        ),
                        (
                            "limit",
                            FluentValue::from(self.catalogs.cloud_limit() as i64),
                        ),
                    ],
                    cx,
                )
            } else {
                self.t("styles-cloud-save-selected-to-cloud", cx)
            };
            (
                self.t("styles-cloud-save-to-cloud", cx),
                tip,
                doc_selected && !read_only && !cloud_at_limit,
            )
        } else {
            (
                self.t("styles-copy-to-catalogue", cx),
                self.t("styles-copy-the-selected-file-styles", cx),
                doc_selected && !read_only,
            )
        };
        let store_empty = (in_cloud && self.catalogs.styles().is_empty())
            .then(|| self.t("styles-cloud-empty", cx));
        let save_to_cloud_btn = (!in_cloud && self.catalogs.cloud_enabled()).then(|| {
            let from_store = !doc_selected && store_selected;
            let has_selection = doc_selected || store_selected;
            let limit_reached = self.catalogs.cloud_at_limit();
            let can_save = has_selection && !self.catalogs.cloud_offline() && !limit_reached;
            let tip = if limit_reached {
                self.tf(
                    "styles-cloud-limit-reached",
                    &[
                        (
                            "count",
                            FluentValue::from(self.catalogs.cloud_count() as i64),
                        ),
                        (
                            "limit",
                            FluentValue::from(self.catalogs.cloud_limit() as i64),
                        ),
                    ],
                    cx,
                )
            } else if from_store {
                self.t("styles-cloud-save-catalogue-to-cloud", cx)
            } else {
                self.t("styles-cloud-save-selected-to-cloud", cx)
            };
            ToolButton::new(
                "saveToCloudQuick",
                "sync",
                self.t("styles-cloud-save-to-cloud", cx),
            )
            .tip(tip)
            .disabled(!can_save)
            .on_click(cx.listener(move |this, _, window, cx| {
                this.leave_for(
                    StyleStep::SaveToCloud {
                        from_store,
                        row: None,
                    },
                    window,
                    cx,
                );
            }))
        });
        let copy_cloud_to_local_btn = in_cloud.then(|| {
            ToolButton::new(
                "copyCloudToLocal",
                "styles",
                self.t("styles-cloud-copy-to-catalogue", cx),
            )
            .tip(self.t("styles-cloud-copy-to-catalogue-tip", cx))
            .disabled(!store_selected || self.local_catalogue_read_only())
            .on_click(cx.listener(|this, _, window, cx| {
                this.leave_for(
                    StyleStep::CopyAcross {
                        to: CopyTarget::LocalCatalogue,
                        row: None,
                    },
                    window,
                    cx,
                );
            }))
        });
        let search_colour = roles.muted();
        div()
            .flex_none()
            .w(self.widen_sidebar(window, cx))
            .h_full()
            .p(px(SIDEBAR_MARGIN))
            .flex()
            .flex_col()
            .gap(px(6.0))
            .bg(colour_to_rgba(roles.background()))
            .child(
                div().capture_key_down(cx.listener(Self::filter_key)).child(
                    TextField::new("styleManagerFilter", &filter)
                        .aria_label(self.t("styles-filter-styles", cx))
                        .leading(icon("search", 16.0, search_colour), 7.0, 28.0),
                ),
            )
            .child(
                div()
                    .flex()
                    .flex_row_for(dir)
                    .items_center()
                    .gap(px(4.0))
                    .child(heading(self.t("styles-this-file-9b623a01", cx)))
                    .child(self.list_tools(false, available, cx)),
            )
            .child(self.list_frame(false, doc_focus, doc_list, doc_empty, cx))
            .child(
                div()
                    .flex()
                    .flex_row_for(dir)
                    .items_center()
                    .gap(px(4.0))
                    .text_size(role_px(TypeRole::SMALL, cx))
                    .child(copy_button(
                        "addToStore",
                        "move-down",
                        to_store_label,
                        to_store_tip,
                        to_store_enabled,
                        CopyTarget::Catalogue,
                    ))
                    .child(copy_button(
                        "addToAss",
                        "move-up",
                        self.t("styles-copy-to-this-file", cx),
                        self.t("styles-copy-the-selected-catalogue-styles-c65f49f9", cx),
                        store_selected && available,
                        CopyTarget::File,
                    ))
                    .child(div().flex_1())
                    .children(save_to_cloud_btn)
                    .children(copy_cloud_to_local_btn)
                    .child(
                        ToolButton::new(
                            "addToAllAss",
                            "copy-to-all-ass",
                            self.t("styles-add-to-all-open-files", cx),
                        )
                        .tip(self.t("styles-copy-the-selected-catalogue-styles-08383949", cx))
                        .disabled(!store_selected)
                        .on_click(cx.listener(|this, _, window, cx| {
                            let step = StyleStep::CopyAcross {
                                to: CopyTarget::EveryFile,
                                row: None,
                            };
                            this.leave_for(step, window, cx);
                        })),
                    ),
            )
            .child(self.catalogue_row(
                heading(self.t("styles-catalogue", cx)).into_any_element(),
                window,
                cx,
            ))
            .children(self.catalogue_note(cx))
            .child(
                div()
                    .flex()
                    .flex_row_for(dir)
                    .child(self.list_tools(true, !read_only, cx)),
            )
            .child(self.list_frame(true, store_focus, store_list, store_empty, cx))
            .into_any_element()
    }

    fn field_label(&self, key: &str, fields: u32, cx: &mut Context<Self>) -> AnyElement {
        let dir = program_direction(cx);
        let label = self.t(key, cx);
        let changed = self.changed_fields() & fields != 0;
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
            .flex_row_for(dir)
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
        self.editor.mixed |= self.editor.opened_mixed & fields;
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
        let mut input = TextField::new(field.id(), &entity)
            .aria_label(self.t(field.label_key(), cx))
            .italic(self.is_mixed(field.style_field()));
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

    fn colour_field(
        &self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let dir = program_direction(cx);
        let roles = active_theme(cx).roles;
        let slot = COLOUR_SLOTS[index];
        let colour = self.editor.colour_of(slot);
        let alpha = self.ui.widgets.as_ref().expect("widgets").alphas[index].clone();
        let mixed = self.is_mixed(colour_field_of(slot));
        let name = self.t(COLOUR_LABELS[index].0, cx);
        let controls = ControlColours::active(cx);
        let (swatch, focused) = drawn_button(
            SharedString::from(format!("styleColour{}", index + 1)),
            name.clone(),
            cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.pick_colour(index, false, window, cx);
            }),
            window,
            cx,
        );
        let bounds = self.ui.swatch_bounds[index].clone();
        let swatch = swatch
            .aria_description(if mixed {
                self.t("styles-multiple-values-7270da83", cx)
            } else {
                hex(colour).into()
            })
            .on_aux_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                if event.is_right_click() {
                    this.pick_colour(index, true, window, cx);
                }
            }))
            .relative()
            .flex_1()
            .h(px(26.0))
            .rounded(px(2.0))
            .map(|d| if focused { d.border_2() } else { d.border_1() })
            .border_color(colour_to_rgba(if focused {
                controls.focus
            } else {
                controls.control
            }))
            .bg(rgb(colour))
            .flex()
            .flex_row_for(dir)
            .items_center()
            .justify_end_for(dir)
            .pe_for(dir, px(if focused { 10.0 } else { 11.0 }))
            .child(
                canvas(move |at, _, _| bounds.set(at), |_, _, _, _| {})
                    .absolute()
                    .inset_0(),
            )
            .when(mixed, |d| {
                d.child(several_colours_hatch(roles.field(), roles.muted()))
            })
            .children((!mixed).then(|| {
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
                    .child(hex(colour))
            }));
        let transparency = self.tf(
            "styles-transparency",
            &[("arg1", FluentValue::from(name.to_string()))],
            cx,
        );
        let alpha = div()
            .id(("styleAlphaTip", index))
            .w(px(46.0))
            .flex_none()
            .capture_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                let step = match event.keystroke.key.as_str() {
                    "up" => 1,
                    "down" => -1,
                    _ => return,
                };
                if !event.keystroke.modifiers.modified() {
                    let mut colour = this.editor.colour_of(slot);
                    colour.a = (colour.a + step).clamp(0, 255);
                    this.set_colour(index, colour, window, cx);
                    cx.stop_propagation();
                }
            }))
            .child(
                TextField::new(
                    SharedString::from(format!("styleAlpha{}", index + 1)),
                    &alpha,
                )
                .aria_label(transparency)
                .align(FieldAlign::Right)
                .filter(|t| int_input(t, 0, 255)),
            );
        div()
            .flex_1()
            .flex()
            .flex_row_for(dir)
            .items_center()
            .gap(px(4.0))
            .child(with_tooltip(swatch, Some(name)))
            .child(with_tooltip(
                alpha,
                Some(self.t("styles-transparency-0-opaque-to-255", cx)),
            ))
            .into_any_element()
    }

    fn pick_colour(
        &mut self,
        index: usize,
        right_click: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.finish_colour_pick(window, cx);
        let Some(picker) = self.ui.widgets.as_ref().map(|w| w.colour_picker.clone()) else {
            return;
        };
        let switched = self
            .settings
            .read(cx)
            .boolean(ids::COLOUR_PICKER_SWITCH_CLICKS, WindowId(0));
        let slot = COLOUR_SLOTS[index];
        self.ui.picks_mixed_colour = self.is_mixed(colour_field_of(slot));
        let options = ColourPickerOptions {
            slot: index as i32,
            title: self.t(COLOUR_LABELS[index].0, cx),
            start_dropper: right_click != switched,
            anchor: Some(self.ui.swatch_bounds[index].get()),
            ..ColourPickerOptions::default()
        };
        let before = tag_colour(self.editor.colour_of(slot));
        picker.update(cx, |picker, cx| picker.open_with(before, options, cx));
    }

    fn finish_colour_pick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(picker) = self.ui.widgets.as_ref().map(|w| w.colour_picker.clone()) else {
            return;
        };
        let index = picker.read(cx).slot() as usize;
        if let Some(last) = picker.update(cx, |picker, cx| picker.accept_for_reopen(cx)) {
            self.set_colour(index, style_colour(last), window, cx);
        }
    }

    pub(crate) fn drop_colour_pick(&self, cx: &mut Context<Self>) {
        if let Some(widgets) = &self.ui.widgets {
            let picker = widgets.colour_picker.clone();
            picker.update(cx, |picker, cx| picker.accept_for_reopen(cx));
        }
    }

    fn colour_picked(
        &mut self,
        picker: &Entity<ColourPopover>,
        event: &ColourPopoverEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let index = picker.read(cx).slot() as usize;
        match event {
            ColourPopoverEvent::Preview(colour) => {
                self.set_colour(index, style_colour(*colour), window, cx);
            }
            ColourPopoverEvent::Cancel => {
                let before = style_colour(picker.read(cx).original_colour());
                self.set_colour(index, before, window, cx);
                if self.ui.picks_mixed_colour {
                    self.editor.mixed |= colour_field_of(COLOUR_SLOTS[index]);
                    self.load_widgets(window, cx);
                }
            }
            ColourPopoverEvent::Accept(_)
            | ColourPopoverEvent::Clear
            | ColourPopoverEvent::StartScreenSample => {}
        }
    }

    fn set_colour(
        &mut self,
        index: usize,
        colour: StyleColour,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let slot = COLOUR_SLOTS[index];
        if let Some(widgets) = &self.ui.widgets {
            widgets.alphas[index].update(cx, |field, cx| {
                field.set_value(colour.a.to_string(), window, cx);
                field.set_placeholder("", window, cx);
            });
        }
        self.editor.set_colour(slot, colour);
        self.edited(colour_field_of(slot), cx);
    }

    fn emphasis(&self, cx: &mut Context<Self>) -> AnyElement {
        let dir = program_direction(cx);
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
        let fields = [
            style_field::BOLD,
            style_field::ITALIC,
            style_field::UNDERLINE,
            style_field::STRIKE_OUT,
        ];
        let buttons = toggles
            .into_iter()
            .enumerate()
            .map(|(i, (id, role, key, on))| {
                let weak = weak.clone();
                let mixed = self.is_mixed(fields[i]);
                let label = self.t(key, cx);
                let label = if mixed {
                    let name = FluentValue::from(label.to_string());
                    self.tf("styles-multiple-values-1293a248", &[("arg1", name)], cx)
                } else {
                    label
                };
                let button = tool_button(
                    id,
                    role,
                    label.into(),
                    true,
                    on && !mixed,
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
                            *flag = mixed || !*flag;
                            this.edited(fields[i], cx);
                        });
                    },
                );
                div()
                    .relative()
                    .child(button)
                    .when(mixed, |d| d.child(several_values_mark(&roles)))
            });
        div()
            .flex_1()
            .flex()
            .flex_row_for(dir)
            .child(
                div()
                    .rounded(px(2.0))
                    .border_1()
                    .border_color(colour_to_rgba(roles.control()))
                    .flex_none()
                    .flex()
                    .flex_row_for(dir)
                    .w(px(24.0 * 4.0 + 2.0))
                    .children(buttons),
            )
            .into_any_element()
    }

    fn alignment_grid(&self, cx: &mut Context<Self>) -> AnyElement {
        let dir = program_direction(cx);
        let roles = active_theme(cx).roles;
        let current = self.editor.draft.alignment.clone();
        let mixed = self.is_mixed(style_field::ALIGNMENT);
        let hover = colour_to_rgba(roles.raised());
        let columns = match dir {
            LayoutDirection::Ltr => [0, 1, 2],
            LayoutDirection::Rtl => [2, 1, 0],
        };
        let places = (0..3).flat_map(|row| columns.map(|column| row * 3 + column));
        let cells = places.map(|i| {
            let code = ALIGNMENTS[i];
            let checked = !mixed && current.as_slice() == code;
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
                    this.edited(style_field::ALIGNMENT, cx);
                }))
        });
        div()
            .flex_1()
            .flex()
            .flex_row_for(dir)
            .child(
                div()
                    .flex_none()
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
        let dir = program_direction(cx);
        let roles = active_theme(cx).roles;
        let w = self.window_widgets(window, cx);
        let (name, sample, font) = (w.name.clone(), w.sample.clone(), w.font.clone());
        let (border, encoding) = (self.border_box(cx), self.encoding_box(cx));
        let grid_total = f32::from(self.ui.editor_scroll.bounds().size.width) - 48.0;
        let grid = GridCells::new(grid_total, dir);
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
        let edited_lines = self.edited_lines();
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
        let missing = missing_font(&self.editor.draft, cx)
            .map(|shown| missing_font_text(&shown, self.i18n.read(cx)));
        let cloud_font_info = (self.editor.in_store && self.catalogs.in_cloud()).then(|| {
            let slot = self
                .editor
                .cloud_id
                .as_deref()
                .and_then(|id| self.catalogs.cloud_slots().iter().find(|s| s.id == id))
                .or_else(|| {
                    self.editor
                        .row
                        .and_then(|row| self.catalogs.cloud_slot(row))
                });
            let extra = slot
                .map(|slot| extra_font_names(&slot.style, &slot.fonts))
                .unwrap_or_default();
            let fonts = extract_font_names(&self.editor.draft, &extra);
            let missing_extra = missing_extra_font(&self.editor.draft, &fonts, cx).map(|font| {
                self.tf(
                    "styles-cloud-missing-extra-font",
                    &[("font", FluentValue::from(font))],
                    cx,
                )
            });
            (fonts, missing_extra)
        });
        let small = role_px(TypeRole::SMALL, cx);
        let problem_row = move |text: SharedString, colour: Colour| {
            div()
                .flex()
                .flex_row_for(dir)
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
                        .disabled(self.edits_several())
                        .italic(self.edits_several())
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
        if let Some((fonts, missing_extra)) = cloud_font_info {
            if !fonts.is_empty() {
                let fonts_label = self.tf(
                    "styles-cloud-referenced-fonts",
                    &[("fonts", FluentValue::from(fonts.join(", ")))],
                    cx,
                );
                let hint = self.t("styles-cloud-fonts-hint", cx);
                form = form.child(with_tooltip(
                    div()
                        .id("cloudStyleFonts")
                        .text_size(small)
                        .text_color(colour_to_rgba(roles.muted()))
                        .child(fonts_label),
                    Some(hint),
                ));
            }
            if let Some(missing_extra) = missing_extra {
                form = form.child(problem_row(missing_extra, warning));
            }
        }
        form = form
            .child(self.section("styles-colours-and-transparency", cx))
            .child(row4(
                COLOUR_LABELS
                    .iter()
                    .map(|(k, fields)| lbl(self, k, *fields, cx))
                    .collect(),
            ))
            .child(row4(
                (0..4).map(|i| self.colour_field(i, window, cx)).collect(),
            ))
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
                        None => div().into_any_element(),
                    },
                ),
            ]));
        if let Some(shown) = self.shown_direction(cx) {
            form = form
                .child(
                    grid.row(vec![(4, lbl(self, "styles-text-direction", 0, cx))])
                        .mt(px(12.0)),
                )
                .child(
                    grid.row(vec![
                        (2, self.direction_box(shown, cx).into_any_element()),
                        (2, self.vertical_box(cx).into_any_element()),
                    ])
                    .items_center(),
                );
        }
        div()
            .flex_1()
            .min_h(px(120.0))
            .flex()
            .flex_row_for(dir)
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
            .child(
                hikari_shell::controls::ScrollBar::vertical(
                    "styleEditorScrollBar",
                    &self.ui.editor_scroll,
                )
                .always_on(),
            )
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
        Some(session.document().line(active)?.style.to_vec())
    }

    fn active_line_style_row(&self, cx: &App) -> Option<usize> {
        let name = self.active_line_style(cx)?;
        let session = self.active_session(cx)?;
        document_styles(session.read(cx).session())?
            .iter()
            .position(|style| style.name == name)
    }

    fn edited_lines(&self) -> usize {
        let original = self.editor.original.as_ref();
        original
            .filter(|_| !self.editor.in_store)
            .map_or(0, |original| self.ui.style_use.lines(&original.name))
    }

    fn finding_fonts(&self, scan: FontScan, cx: &App) -> SharedString {
        let Some(percent) = scan.percent else {
            return self.t("styles-finding-fonts", cx);
        };
        let args = [
            ("count", FluentValue::from(scan.files as i64)),
            ("arg1", FluentValue::from(i64::from(percent))),
        ];
        self.tf("styles-finding-fonts-reading-font-file", &args, cx)
    }

    fn editor_column(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let dir = program_direction(cx);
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
                        .flex_row_for(dir)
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
                        .child(self.choose_from_catalogue_button(cx)),
                )
                .into_any_element();
        }
        let several = (self.edits_several())
            .then(|| FluentValue::from(self.selected_rows(self.editor.in_store).len() as i64));
        let title: SharedString = if let Some(count) = several.clone() {
            self.tf("styles-styles-60dea47b", &[("count", count)], cx)
        } else if self.editor.original.is_none() && self.editor.draft.name.is_empty() {
            self.t("styles-new-style-bf78622e", cx)
        } else {
            text(&self.editor.draft.name).into()
        };
        let preview_note = several.clone().map(|count| {
            let name = FluentValue::from(self.edited_name());
            let args = [("count", count), ("arg1", name)];
            self.tf("styles-styles-the-preview-shows", &args, cx)
        });
        let counts_lines =
            !self.editor.in_store && self.editor.original.is_some() && several.is_none();
        let lines = counts_lines.then(|| {
            self.tf(
                "styles-line-s-use-it",
                &[("count", FluentValue::from(self.edited_lines() as i64))],
                cx,
            )
        });
        let small = role_px(TypeRole::SMALL, cx);
        let sample = StyleSample {
            style: self.editor.draft.clone(),
            text: self.preview_text.clone(),
            fit_margin: None,
        };
        let preview = match self.backdrop(cx) {
            Some((backdrop, label)) => {
                let caption = role_px(TypeRole::CAPTION, cx);
                let width = text_width_at(&label, FontWeight::NORMAL, caption, window, cx).ceil();
                let height = UiFont::current(cx).role_line_height(TypeRole::CAPTION);
                let chip = PreviewChip {
                    size: gpui::size(width + px(12.0), height + px(4.0)),
                    label: preview_label(label, cx),
                };
                style_preview_on_video("styleEditorPreview", sample, backdrop, chip, window, cx)
            }
            None => style_preview("styleEditorPreview", sample, window, cx),
        };
        let font_scan = cx.try_global::<FontScanHandle>();
        let font_scan = font_scan.and_then(|scan| *scan.0.read(cx));
        let header = div()
            .px(px(24.0))
            .pt(px(12.0))
            .pb(px(12.0))
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_row_for(dir)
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
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_align_for(dir.flipped())
                            .text_size(small)
                            .text_color(muted)
                            .children(font_scan.map(|scan| self.finding_fonts(scan, cx))),
                    )
                    .children(font_scan.map(|scan| finding_fonts_line(scan, cx)))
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
                    .child(preview)
                    .child(
                        div()
                            .absolute()
                            .inset_0()
                            .rounded(px(crate::qt_controls::POPUP_RADIUS))
                            .border_1()
                            .border_color(colour_to_rgba(roles.line())),
                    )
                    .children(preview_note.map(|note| {
                        preview_label(note, cx)
                            .absolute()
                            .end_for(dir.flipped(), px(6.0))
                            .bottom(px(6.0))
                    })),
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

fn preview_label(text: SharedString, cx: &App) -> gpui::Div {
    div()
        .px(px(6.0))
        .py(px(2.0))
        .rounded(px(RADIUS))
        .bg(gpui::rgba(0x0000_00B0))
        .text_color(gpui::white())
        .text_size(role_px(TypeRole::CAPTION, cx))
        .line_height(UiFont::current(cx).role_line_height(TypeRole::CAPTION))
        .whitespace_nowrap()
        .child(text)
}

fn finding_fonts_line(scan: FontScan, cx: &App) -> impl IntoElement + use<> {
    let theme = active_theme(cx);
    let roles = &theme.roles;
    let track = if theme.theme_type.is_high_contrast() {
        roles.line()
    } else {
        roles.raised()
    };
    div()
        .absolute()
        .left_0()
        .right_0()
        .bottom(px(-5.0))
        .h(px(2.0))
        .bg(colour_to_rgba(track))
        .children(scan.percent.map(|percent| {
            div()
                .h_full()
                .w(relative(f32::from(percent) / 100.0))
                .bg(colour_to_rgba(roles.accent()))
        }))
}

/// qt-final's editor grid: four `uniformCellWidths` columns, 12 px apart.
struct GridCells {
    total: f32,
    cells: Option<Vec<(f32, f32)>>,
    dir: LayoutDirection,
}

impl GridCells {
    fn new(total: f32, dir: LayoutDirection) -> Self {
        let cells = (total > 0.0).then(|| hikari_shell::controls::qt_uniform_cells(total, 4, 12.0));
        Self { total, cells, dir }
    }

    fn row(&self, spans: Vec<(usize, AnyElement)>) -> gpui::Div {
        let mut row = div().flex().flex_row_for(self.dir).items_start();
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
                    .ms_for(self.dir, px(x - end))
                    .flex_none()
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
                    window.redraw_before_present();
                }
            },
        )
        .absolute()
        .size_0()
        .into_any_element()
    }
}

impl Render for StyleManagerView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let dir = program_direction(cx);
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
            .flex_row_for(dir)
            .child(sidebar)
            .child(div().w(px(1.0)).h_full().bg(colour_to_rgba(roles.line())))
            .child(editor)
            .child(div().absolute().children(self.ui.messages.clone()))
            .children(self.catalogue_popovers(cx))
            .children(self.ui.widgets.as_ref().map(|w| w.colour_picker.clone()))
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
            .on_key_down(cx.listener(Self::window_key))
    }
}

/// What a caller asks the Style manager window to show, like qt-final `StyleManager.qml`'s
/// `showFor`, `showAt`, `newDocumentStyle`, `editStyleAt`, `duplicateDocumentStyle` and
/// `copyStyleToCatalog`. Rows are indexes into the active document's styles.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StyleManagerRequest {
    ShowActiveLineStyle,
    ShowAt(Option<usize>),
    NewDocumentStyle,
    EditStyleAt(usize),
    /// The style of this name; one the file doesn't have is offered to be made.
    EditStyleNamed(String),
    DuplicateDocumentStyle(usize),
    CopyStyleToCatalog(usize),
    /// Focuses the Cloud tier in the Style manager when signed in.
    ShowCloudTier,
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
    /// Passively highlights and scrolls to an existing file style without stealing focus,
    /// opening confirmation/create dialogs, or discarding unsaved edits.
    pub(crate) fn highlight_style_named(
        &mut self,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.ui.unsaved_step.is_some()
            || self.ui.pending_included.is_some()
            || self.dirty()
            || name.is_empty()
        {
            return false;
        }
        let styles = self.file_styles(cx);
        let Some(row) = styles.iter().position(|style| text(&style.name) == name) else {
            return false;
        };
        if self.doc_selected.as_slice() == [row]
            && self.store_selected.is_empty()
            && self.ui.cursors[0].row == Some(row)
        {
            return false;
        }
        self.choose_rows(false, vec![row], window, cx);
        true
    }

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
                        rows: vec![row],
                        name_focus: true,
                    };
                    self.leave_for(step, window, cx);
                }
            }
            StyleManagerRequest::EditStyleNamed(name) => {
                self.leave_for(StyleStep::EditNamed(name), window, cx);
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
                        to: CopyTarget::Catalogue,
                        row,
                    };
                    self.leave_for(step, window, cx);
                }
            }
            StyleManagerRequest::ShowCloudTier => {
                self.sync_cloud_from_handle(cx);
                if self.catalogs.cloud_enabled() {
                    self.leave_for(StyleStep::ChooseCloud, window, cx);
                } else {
                    if let Some(toasts) = cx.try_global::<ToastHandle>().map(|h| h.0.clone()) {
                        let title = self.t("styles-cloud", cx).to_string();
                        let detail = self.t("styles-cloud-sign-in-hint", cx).to_string();
                        toasts.update(cx, |host, cx| {
                            host.push_notice(ToastLevel::Info, title, detail, cx);
                        });
                    }
                    let row = self.active_line_style_row(cx).unwrap_or(0);
                    self.leave_for(StyleStep::choose(rows == 0, row), window, cx);
                }
            }
        }
        cx.notify();
    }
}

/// Passively highlights `style_name` in the Style manager when its window is already open,
/// without stealing focus, opening modal prompts, or disturbing unsaved edits.
pub fn focus_open_style_manager(style_name: &str, cx: &mut App) -> bool {
    if let Some(handle) = open_dialog_of::<StyleManagerView>(STYLE_MANAGER_DIALOG_ID, cx) {
        return handle
            .update(cx, |view, window, cx| {
                view.highlight_style_named(style_name, window, cx)
            })
            .unwrap_or(false);
    }
    false
}

/// Opens the Style manager window, or brings the open one forward, and shows `request` in it.
pub fn request_style_manager(
    request: StyleManagerRequest,
    opener: Option<&mut Window>,
    cx: &mut App,
) -> Result<(), CommandError> {
    if let Some(handle) = open_dialog_of::<StyleManagerView>(STYLE_MANAGER_DIALOG_ID, cx)
        && handle
            .update(cx, |view, window, cx| {
                window.activate_window();
                view.handle_request(request.clone(), window, cx);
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
        flush: true,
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
