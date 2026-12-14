use hikari_shell::controls::{Button, CheckBox, ComboBox, with_tooltip};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use gpui::{
    AnyElement, App, AppContext as _, ClickEvent, Context, Entity, FontWeight, Global, IntoElement,
    ParentElement as _, Render, RenderImage, SharedString, Styled as _, Subscription, Window,
    anchored, canvas, deferred, div, img, point, prelude::*, px, size,
};
use hikari_a11y::ControlA11yExt as _;
use hikari_editor_core::colour::PALETTE_COLOURS;
use hikari_i18n::{FluentArgs, FluentValue};
use hikari_shell::{
    CommandError, ServiceRegistryGlobal, SettingsHandle, WorkspaceHandle, active_theme,
    colour_to_rgba,
};
use hikari_subtitle::{Colour as StyleColour, StyleValues};
use hikari_theme::Roles;
use hikari_tools::style_manager::{
    StyleMove, document_styles, free_style_name, move_styles, set_document_styles,
};

use crate::dialog_window::{DialogLayout, DialogWindowSpec, open_dialog_window};
use crate::qt_controls::{
    FONT_PX, RADIUS, TextField, TextFieldEvent, icon, resolve_font_family, substitute_family,
    text_width_at,
};
use crate::style_manager_panel::{StyleColourSlot, StyleManagerView};
use crate::style_preview::StylePreviewer;

pub const STYLE_MANAGER_DIALOG_ID: &str = "styleManager";
const WIDTH: f32 = 1021.0;
const HEIGHT: f32 = 630.0;
const PREVIEW_HEIGHT: f32 = 116.0;
const SAMPLE_WIDTH: f32 = 64.0;
const SAMPLE_HEIGHT: f32 = 34.0;
const SMALL_PX: f32 = FONT_PX * 12.0 / 13.0;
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
}

fn colour_of(style: &mut StyleValues, slot: StyleColourSlot) -> &mut StyleColour {
    match slot {
        StyleColourSlot::Primary => &mut style.primary,
        StyleColourSlot::Secondary => &mut style.secondary,
        StyleColourSlot::Outline => &mut style.outline,
        StyleColourSlot::Back => &mut style.back,
    }
}

fn rgb(colour: StyleColour) -> gpui::Rgba {
    gpui::Rgba {
        r: colour.r.clamp(0, 255) as f32 / 255.0,
        g: colour.g.clamp(0, 255) as f32 / 255.0,
        b: colour.b.clamp(0, 255) as f32 / 255.0,
        a: 1.0,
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

// MUST KILL: the main window stands in for the Style manager's shell window until W29's document_settings_window lands
fn style_manager_settings_window() -> hikari_settings::WindowId {
    hikari_settings::WindowId(0)
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

pub(crate) struct Widgets {
    filter: Entity<TextField>,
    name: Entity<TextField>,
    sample: Entity<TextField>,
    font: Entity<hikari_shell::FontFamilyBoxState>,
    font_view: Entity<hikari_shell::FontFamilyBoxView>,
    numbers: Vec<Entity<TextField>>,
    alphas: Vec<Entity<TextField>>,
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
    rename_lines: bool,
    loading: bool,
    editor_scroll: gpui::ScrollHandle,
    font_catalog_bar: Option<hikari_shell::FontCatalogBarHandle>,
    font_catalog_bar_built: bool,
    list_focus: Option<[gpui::FocusHandle; 2]>,
    initial_focus_given: bool,
}

#[derive(Clone, Copy)]
struct RowMarks {
    chosen: bool,
    unapplied: bool,
    marked: bool,
    focused: bool,
}

struct RowData {
    style: StyleValues,
    lines: Option<usize>,
    missing: Option<String>,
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

    fn window_widgets(&mut self, cx: &mut Context<Self>) -> &Widgets {
        if self.ui.widgets.is_none() {
            let field = |cx: &mut Context<Self>| cx.new(TextField::new);
            let filter = cx.new(|cx| {
                TextField::new(cx)
                    .left_padding(28.0)
                    .placeholder(self.t("styles-filter-styles", cx))
            });
            let name = field(cx);
            let sample = cx.new(|cx| TextField::new(cx).with_text(self.preview_text.clone()));
            let i18n = self.i18n.clone();
            let font = cx.new(|_| hikari_shell::FontFamilyBoxState::new(Vec::new(), Some(i18n)));
            let font_view =
                cx.new(|cx| hikari_shell::FontFamilyBoxView::new(font.clone(), cx).fill());
            let numbers: Vec<_> = NUMBER_FIELDS.iter().map(|_| field(cx)).collect();
            let alphas: Vec<_> = COLOUR_SLOTS
                .iter()
                .map(|_| cx.new(|cx| TextField::new(cx).right_aligned()))
                .collect();
            let mut subs = vec![
                cx.subscribe(&filter, |_, _, _: &TextFieldEvent, cx| cx.notify()),
                cx.subscribe(&name, |this, field, event: &TextFieldEvent, cx| {
                    if *event != TextFieldEvent::Edited || this.ui.loading {
                        return;
                    }
                    let value: String = field.read(cx).text().replace(',', ";");
                    this.editor.draft.name = value.into_bytes();
                    this.ui.problem = None;
                    cx.notify();
                }),
                cx.subscribe(&sample, |this, field, event: &TextFieldEvent, cx| {
                    let value = field.read(cx).text().to_owned();
                    if *event == TextFieldEvent::Edited {
                        this.preview_text = value;
                        cx.notify();
                    } else {
                        this.persist_preview_text(cx);
                    }
                }),
                cx.observe(&font, |this, field, cx| {
                    let family = field.read(cx).text().to_owned();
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
                subs.push(
                    cx.subscribe(entity, move |this, input, event: &TextFieldEvent, cx| {
                        if *event != TextFieldEvent::Edited || this.ui.loading {
                            return;
                        }
                        *field.value(&mut this.editor.draft) =
                            input.read(cx).text().as_bytes().to_vec();
                        cx.notify();
                    }),
                );
            }
            for (slot, entity) in COLOUR_SLOTS.iter().zip(&alphas) {
                let slot = *slot;
                subs.push(
                    cx.subscribe(entity, move |this, input, event: &TextFieldEvent, cx| {
                        if *event != TextFieldEvent::Edited || this.ui.loading {
                            return;
                        }
                        if let Ok(alpha) = input.read(cx).text().trim().parse::<i64>()
                            && (0..=255).contains(&alpha)
                        {
                            colour_of(&mut this.editor.draft, slot).a = alpha;
                            cx.notify();
                        }
                    }),
                );
            }
            self.ui.subs = subs;
            self.ui.widgets = Some(Widgets {
                filter,
                name,
                sample,
                font,
                font_view,
                numbers,
                alphas,
            });
            self.load_widgets(cx);
        }
        self.ui.widgets.as_ref().expect("built above")
    }

    fn select_with(
        &self,
        combo: ComboBox,
        pick: fn(&mut Self, usize, &mut Context<Self>),
        cx: &mut Context<Self>,
    ) -> ComboBox {
        let weak = cx.entity().downgrade();
        combo.on_select(move |index, _, cx| {
            let _ = weak.update(cx, |this, cx| pick(this, index, cx));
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
            |this, i, cx| {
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
            |this, i, cx| {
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
        self.select_with(combo, Self::choose_font_catalog, cx)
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
            |this, i, cx| {
                let rows = this.catalog_rows();
                if let Some(row) = rows.get(i) {
                    let _ = this.choose_catalog_in(&row.name, &row.tier, true, cx);
                    this.store_selected.clear();
                    if this.editor.in_store {
                        this.end_edit(cx);
                    }
                }
                cx.notify();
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

    fn load_widgets(&mut self, cx: &mut Context<Self>) {
        let Some(w) = self.ui.widgets.as_ref() else {
            return;
        };
        let draft = self.editor.draft.clone();
        let name = w.name.clone();
        let font = w.font.clone();
        let numbers = w.numbers.clone();
        let alphas = w.alphas.clone();
        self.ui.loading = true;
        name.update(cx, |f, cx| f.set_text(text(&draft.name), cx));
        font.update(cx, |f, cx| f.set_text(text(&draft.fontname), cx));
        if let Some(bar) = self.ui.font_catalog_bar.as_ref() {
            let family = text(&draft.fontname);
            bar.fonts.update(cx, |f, cx| f.set_font_name(family, cx));
        }
        let mut d = draft.clone();
        for (field, entity) in NUMBER_FIELDS.iter().zip(&numbers) {
            let value = text(field.value(&mut d));
            entity.update(cx, |f, cx| f.set_text(value, cx));
        }
        for (slot, entity) in COLOUR_SLOTS.iter().zip(&alphas) {
            let value = colour_of(&mut d, *slot).a.to_string();
            entity.update(cx, |f, cx| f.set_text(value, cx));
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

    fn choose(&mut self, store: bool, row: usize, cx: &mut Context<Self>) {
        self.ui.colour_popup = None;
        self.ui.problem = None;
        self.ui.rename_lines = true;
        if self.begin_edit(store, row, cx).is_some() {
            self.load_widgets(cx);
        }
    }

    fn start_new(&mut self, store: bool, cx: &mut Context<Self>) {
        self.ui.problem = None;
        self.begin_new(store, cx);
        if store {
            self.store_selected.clear();
        } else {
            self.doc_selected.clear();
        }
        self.load_widgets(cx);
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
        if self.dirty() {
            if self.name_problem(cx).is_some() {
                return;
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
                }
                Err(message) => {
                    self.ui.problem = Some(message);
                    cx.notify();
                    return;
                }
            }
        }
        if close {
            window.remove_window();
        }
    }

    fn revert(&mut self, cx: &mut Context<Self>) {
        if let Some(orig) = self.editor.original.clone() {
            self.editor.draft = orig;
            self.ui.problem = None;
            self.load_widgets(cx);
        }
    }

    fn duplicate(&mut self, store: bool, cx: &mut Context<Self>) {
        let rows = if store {
            self.store_selected.clone()
        } else {
            self.doc_selected.clone()
        };
        let Some(&row) = rows.first() else {
            return;
        };
        let styles = if store {
            self.catalogs.styles().clone()
        } else {
            let Some(session) = self.active_session(cx) else {
                return;
            };
            document_styles(session.read(cx).session()).unwrap_or_default()
        };
        let Some(source) = styles.get(row) else {
            return;
        };
        let copy_name = self.tf(
            "styles-copy-of",
            &[("arg1", FluentValue::from(text(&source.name)))],
            cx,
        );
        let mut copy = source.clone();
        copy.name = free_style_name(&styles, copy_name.as_bytes());
        self.begin_new(store, cx);
        self.editor.draft = copy.clone();
        match self.commit_edit(copy, rows, false, cx) {
            Ok(new_row) => self.choose(store, new_row, cx),
            Err(message) => self.ui.problem = Some(message),
        }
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

    fn move_selected(&mut self, store: bool, dir: StyleMove, cx: &mut Context<Self>) {
        let rows = if store {
            self.store_selected.clone()
        } else {
            self.doc_selected.clone()
        };
        if rows.is_empty() {
            return;
        }
        let next = if store {
            if self.catalogs.read_only() {
                return;
            }
            let next = move_styles(self.catalogs.styles_mut(), rows, dir);
            self.catalogs.mark_changed();
            let _ = self.catalogs.save();
            self.store_selected = next.clone();
            next
        } else {
            self.move_document_styles(&rows, dir, cx)
        };
        if self.editor.active
            && self.editor.in_store == store
            && let Some(&row) = next.first()
        {
            self.editor.row = Some(row);
        }
        cx.notify();
    }

    fn copy_across(&mut self, to_store: bool, cx: &mut Context<Self>) {
        let choices = Default::default();
        if to_store {
            let rows = self.doc_selected.clone();
            let added = self.add_to_store(&rows, &choices, cx);
            if !added.is_empty() {
                self.store_selected = added;
            }
        } else {
            let rows = self.store_selected.clone();
            let added = self.add_to_document(&rows, &choices, cx);
            if !added.is_empty() {
                self.doc_selected = added;
            }
        }
        cx.notify();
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

fn missing_font(style: &StyleValues, cx: &mut App) -> Option<String> {
    substitute_family(&text(&style.fontname), cx).map(|shown| shown.to_string())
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
    let colour = colour_to_rgba(if enabled {
        roles.text()
    } else {
        roles.disabled()
    });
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

fn separator(roles: &Roles) -> AnyElement {
    div()
        .w(px(1.0))
        .h(px(16.0))
        .mx(px(2.0))
        .bg(colour_to_rgba(roles.line()))
        .into_any_element()
}

fn sample_thumbnail(row: &RowData, sample: &str, window: &mut Window, cx: &mut App) -> AnyElement {
    let family = resolve_font_family(&text(&row.style.fontname), cx);
    let weight = if row.style.bold {
        FontWeight::BOLD
    } else {
        FontWeight::NORMAL
    };
    let shown: SharedString = sample.to_owned().into();
    let natural = text_width_at(&shown, weight, px(19.0), window, cx);
    let fit = if natural > px(SAMPLE_WIDTH - 6.0) {
        (19.0 * (SAMPLE_WIDTH - 6.0) / f32::from(natural)).max(9.0)
    } else {
        19.0
    };
    let layer = |colour: gpui::Rgba, dx: f32, dy: f32| {
        let shown = shown.clone();
        let family = family.clone();
        div()
            .absolute()
            .inset_0()
            .left(px(dx))
            .top(px(dy))
            .flex()
            .items_center()
            .justify_center()
            .overflow_hidden()
            .child(
                div()
                    .whitespace_nowrap()
                    .font_family(family)
                    .font_weight(weight)
                    .when(row.style.italic, |d| d.italic())
                    .text_size(px(fit))
                    .text_color(colour)
                    .child(shown),
            )
    };
    let cells = (0..32).map(|i| {
        let col = i % 8;
        let line = i / 8;
        div()
            .absolute()
            .left(px(col as f32 * 8.0))
            .top(px(line as f32 * 8.5))
            .w(px(8.0))
            .h(px(8.5))
            .bg(if (i + line) % 2 == 0 {
                gpui::rgb(0x6b6b6b)
            } else {
                gpui::rgb(0x8a8a8a)
            })
    });
    let outline = rgb(row.style.outline);
    let mut thumb = div()
        .relative()
        .flex_none()
        .w(px(SAMPLE_WIDTH))
        .h(px(SAMPLE_HEIGHT))
        .rounded(px(RADIUS))
        .overflow_hidden()
        .bg(gpui::rgb(0x6b6b6b))
        .children(cells);
    for (dx, dy) in [(-1.0, 0.0), (1.0, 0.0), (0.0, -1.0), (0.0, 1.0)] {
        thumb = thumb.child(layer(outline, dx, dy));
    }
    thumb
        .child(layer(rgb(row.style.primary), 0.0, 0.0))
        .into_any_element()
}

impl StyleManagerView {
    #[allow(clippy::too_many_arguments)]
    fn style_row(
        &self,
        store: bool,
        index: usize,
        row: &RowData,
        marks: RowMarks,
        sample: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let RowMarks {
            chosen,
            unapplied,
            marked,
            focused,
        } = marks;
        let roles = active_theme(cx).roles;
        let muted = colour_to_rgba(roles.muted());
        let name = text(&row.style.name);
        let details = format!(
            "{} · {}",
            text(&row.style.fontname),
            text(&row.style.fontsize)
        );
        let missing = row.missing.as_ref().map(|shown| {
            self.tf(
                "styles-font-not-installed-shown-in",
                &[("arg1", FluentValue::from(shown.clone()))],
                cx,
            )
        });
        let thumb = sample_thumbnail(row, sample, window, cx);
        let warning = colour_to_rgba(roles.warning());
        let mut column = div()
            .flex_1()
            .min_w(px(0.0))
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(4.0))
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .whitespace_nowrap()
                            .overflow_hidden()
                            .text_ellipsis()
                            .child(name.clone()),
                    )
                    .when(marked, |d| {
                        d.child(
                            div()
                                .size(px(6.0))
                                .rounded(px(3.0))
                                .bg(colour_to_rgba(roles.accent())),
                        )
                    }),
            )
            .child(
                div()
                    .text_size(px(SMALL_PX))
                    .text_color(muted)
                    .whitespace_nowrap()
                    .overflow_hidden()
                    .text_ellipsis()
                    .child(details),
            );
        if let Some(missing) = missing {
            column = column.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(4.0))
                    .text_size(px(SMALL_PX))
                    .text_color(warning)
                    .child(icon("notice-warning", 12.0, warning))
                    .child(
                        div()
                            .whitespace_nowrap()
                            .overflow_hidden()
                            .text_ellipsis()
                            .child(missing),
                    ),
            );
        }
        let unapplied_dot = unapplied.then(|| {
            div()
                .flex_none()
                .size(px(6.0))
                .rounded(px(3.0))
                .bg(colour_to_rgba(roles.accent()))
        });
        let count = row.lines.map(|lines| {
            div()
                .flex_none()
                .text_size(px(SMALL_PX))
                .text_color(colour_to_rgba(if lines > 0 {
                    roles.muted()
                } else {
                    roles.disabled()
                }))
                .child(lines.to_string())
        });
        let hover = colour_to_rgba(roles.hover());
        div()
            .id(SharedString::from(format!(
                "{}Row{index}",
                if store { "store" } else { "ass" }
            )))
            .relative()
            .w_full()
            .min_h(px(SAMPLE_HEIGHT + 12.0))
            .py(px(6.0))
            .pl(px(8.0))
            .pr(px(12.0))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .border_b_1()
            .border_color(colour_to_rgba(roles.line()))
            .when(chosen, |d| d.bg(colour_to_rgba(roles.select())))
            .when(!chosen, |d| d.hover(move |s| s.bg(hover)))
            .when(chosen, |d| {
                d.child(
                    div()
                        .absolute()
                        .left_0()
                        .top_0()
                        .bottom_0()
                        .w(px(3.0))
                        .bg(colour_to_rgba(roles.accent())),
                )
            })
            .child(thumb)
            .child(column)
            .children(unapplied_dot)
            .children(count)
            .when(focused, |d| {
                d.child(hikari_shell::controls::row_focus_frame(
                    &hikari_shell::controls::ControlColours::active(cx),
                ))
            })
            .on_click(cx.listener(move |this, _, window, cx| {
                let focus = this.list_focus(store, cx);
                window.focus(&focus, cx);
                this.choose(store, index, cx);
            }))
            .into_any_element()
    }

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
        let act = |f: fn(&mut StyleManagerView, bool, &mut Context<StyleManagerView>)| {
            let weak = weak.clone();
            move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                let _ = weak.update(cx, |this, cx| f(this, store, cx));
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
                act(Self::start_new),
            ))
            .child(tool_button(
                id("Copy"),
                "duplicate",
                self.t("styles-duplicate", cx).into(),
                enabled && selected,
                false,
                &roles,
                act(Self::duplicate),
            ))
            .child(tool_button(
                id("Delete"),
                "delete",
                self.t("styles-delete", cx).into(),
                enabled && selected,
                false,
                &roles,
                act(Self::delete_selected),
            ))
            .child(separator(&roles))
            .child(tool_button(
                id("MoveUp"),
                "move-up",
                ToolLabel::keyed(self.t("styles-move-up", cx), "Alt+Up"),
                enabled && selected,
                false,
                &roles,
                act(|this, store, cx| this.move_selected(store, StyleMove::Up, cx)),
            ))
            .child(tool_button(
                id("MoveDown"),
                "move-down",
                ToolLabel::keyed(self.t("styles-move-down", cx), "Alt+Down"),
                enabled && selected,
                false,
                &roles,
                act(|this, store, cx| this.move_selected(store, StyleMove::Down, cx)),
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
            .child(tool_button(
                id("More"),
                "panel-menu",
                self.t("styles-more-options", cx).into(),
                false,
                false,
                &roles,
                |_, _, _| {},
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
            .p(px(1.0))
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
        let w = self.window_widgets(cx);
        let filter = w.filter.clone();
        let catalog = self.catalog_box(cx);
        let filter_text = filter.read(cx).text().trim().to_lowercase();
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
        let mut doc_elements = Vec::new();
        for (i, row) in doc_rows.iter().enumerate().filter(|(_, r)| shown(r)) {
            let chosen = self.doc_selected.contains(&i) && !editing_store_new(self);
            let marks = RowMarks {
                chosen,
                unapplied: dirty && !editing_store && chosen,
                marked: line_style.as_ref() == Some(&row.style.name),
                focused: doc_current == Some(i),
            };
            doc_elements.push(self.style_row(false, i, row, marks, &sample, window, cx));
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
            store_elements.push(self.style_row(true, i, row, marks, &sample, window, cx));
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
                .on_click(move |_, _, cx| {
                    let _ = weak.update(cx, |this, cx| this.copy_across(to_store, cx));
                })
        };
        let read_only = self.catalogs.read_only();
        let doc_selected = !self.doc_selected.is_empty();
        let store_selected = !self.store_selected.is_empty();
        let search_colour = colour_to_rgba(roles.muted());
        let can_delete_catalog = self.delete_catalog_enabled();
        div()
            .flex_none()
            .w(px(340.0))
            .h_full()
            .p(px(12.0))
            .flex()
            .flex_col()
            .gap(px(6.0))
            .bg(colour_to_rgba(roles.background()))
            .child(div().relative().child(filter).child(
                div().absolute().left(px(7.0)).top(px(4.0)).child(icon(
                    "search",
                    16.0,
                    search_colour,
                )),
            ))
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
                    .text_size(px(SMALL_PX))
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
                        can_delete_catalog,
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

    fn field_label(&self, label: SharedString, cx: &App) -> AnyElement {
        let roles = active_theme(cx).roles;
        div()
            .flex_1()
            .mt(px(4.0))
            .h(px(16.0))
            .text_size(px(SMALL_PX))
            .text_color(colour_to_rgba(roles.muted()))
            .whitespace_nowrap()
            .child(label)
            .into_any_element()
    }

    fn section(&self, key: &str, cx: &App) -> AnyElement {
        div()
            .mt(px(12.0))
            .line_height(px(15.0))
            .font_weight(FontWeight::SEMIBOLD)
            .child(self.t(key, cx))
            .into_any_element()
    }

    fn number_field(&self, field: NumberField, cx: &App) -> AnyElement {
        let index = NUMBER_FIELDS.iter().position(|f| *f == field).unwrap_or(0);
        let entity = self.ui.widgets.as_ref().expect("widgets").numbers[index].clone();
        let roles = active_theme(cx).roles;
        let unit = field.unit();
        div()
            .relative()
            .flex_1()
            .min_w(px(48.0))
            .child(entity)
            .when(!unit.is_empty(), |d| {
                d.child(
                    div()
                        .absolute()
                        .right(px(8.0))
                        .top(px(4.0))
                        .text_color(colour_to_rgba(roles.muted()))
                        .child(unit),
                )
            })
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
            .child(div().w(px(46.0)).flex_none().child(alpha))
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

    fn editor_form(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let roles = active_theme(cx).roles;
        let w = self.window_widgets(cx);
        let (name, sample, font) = (w.name.clone(), w.sample.clone(), w.font_view.clone());
        let (border, encoding, font_catalog) = (
            self.border_box(cx),
            self.encoding_box(cx),
            self.font_catalog_box(cx),
        );
        let grid_total = f32::from(self.ui.editor_scroll.bounds().size.width) - 48.0;
        let grid = GridCells::new(grid_total);
        let row4 = |cells: Vec<AnyElement>| grid.row(cells.into_iter().map(|c| (1, c)).collect());
        let lbl = |this: &Self, key: &str, cx: &App| this.field_label(this.t(key, cx), cx);
        let danger = colour_to_rgba(roles.danger());
        let warning = colour_to_rgba(roles.warning());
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
        let problem_row = |text: SharedString, colour: gpui::Rgba| {
            div()
                .flex()
                .flex_row()
                .gap(px(4.0))
                .text_size(px(SMALL_PX))
                .text_color(colour)
                .child(icon("notice-warning", 14.0, colour))
                .child(text)
        };
        let colour_labels = [
            "styles-primary",
            "styles-secondary",
            "styles-border-8b15f1bb",
            "styles-shadow-8c38fec2",
        ];
        let mut form = div()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .px(px(24.0))
            .pb(px(24.0))
            .child(
                grid.row(vec![
                    (3, lbl(self, "styles-name", cx)),
                    (1, lbl(self, "styles-text-sample", cx)),
                ])
                .mt(px(8.0)),
            )
            .child(grid.row(vec![
                (
                    3,
                    div()
                        .rounded(px(RADIUS))
                        .when(problem.is_some(), |d| d.border_1().border_color(danger))
                        .child(name)
                        .into_any_element(),
                ),
                (1, sample.into_any_element()),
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
                (2, lbl(self, "styles-family", cx)),
                (1, lbl(self, "styles-size-2c6d3760", cx)),
                (1, lbl(self, "styles-emphasis", cx)),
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
                colour_labels.iter().map(|k| lbl(self, k, cx)).collect(),
            ))
            .child(row4((0..4).map(|i| self.colour_field(i, cx)).collect()))
            .child(self.section("styles-shape-and-position", cx))
            .child(row4(vec![
                lbl(self, "styles-border-8b15f1bb", cx),
                lbl(self, "styles-shadow-8c38fec2", cx),
                lbl(self, "styles-scale-x", cx),
                lbl(self, "styles-scale-y", cx),
            ]))
            .child(row4(vec![
                self.number_field(NumberField::Outline, cx),
                self.number_field(NumberField::Shadow, cx),
                self.number_field(NumberField::ScaleX, cx),
                self.number_field(NumberField::ScaleY, cx),
            ]))
            .child(row4(vec![
                lbl(self, "styles-angle-872de9d9", cx),
                lbl(self, "styles-spacing-103be71b", cx),
                lbl(self, "styles-border-type", cx),
                lbl(self, "styles-alignment-bf989589", cx),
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
                            lbl(self, "styles-left-margin", cx),
                            lbl(self, "styles-right-margin", cx),
                            lbl(self, "styles-vertical-margin", cx),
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
                    (1, lbl(self, "styles-text-encoding", cx)),
                    (3, lbl(self, "styles-font-catalogue", cx)),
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
        bar.fonts.update(cx, |f, cx| {
            f.set_font_name(family, cx);
            f.set_project_window(Some(style_manager_settings_window()), cx);
        });
        let font = self.window_widgets(cx).font.clone();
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
                .child(icon("styles", 32.0, muted))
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
                                    move |_, _, cx| {
                                        let _ = weak
                                            .update(cx, |this, cx| this.start_new(!available, cx));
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
                    .children(
                        lines.map(|l| div().text_size(px(SMALL_PX)).text_color(muted).child(l)),
                    )
                    .child(div().flex_1())
                    .child(
                        Button::new("styleEditorRevert", self.t("styles-revert-style", cx))
                            .flat()
                            .icon("undo")
                            .disabled(!(self.dirty() && self.editor.original.is_some()))
                            .on_click(cx.listener(|this, _, _, cx| this.revert(cx))),
                    ),
            )
            .child(
                div()
                    .relative()
                    .w_full()
                    .h(px(PREVIEW_HEIGHT))
                    .rounded(px(crate::qt_controls::POPUP_RADIUS))
                    .overflow_hidden()
                    .border_1()
                    .border_color(colour_to_rgba(roles.line()))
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
                    .children(preview.map(|image| img(image).absolute().inset_0().size_full())),
            );
        div()
            .flex_1()
            .min_w(px(420.0))
            .flex()
            .flex_col()
            .child(header)
            .child(div().h(px(1.0)).w_full().bg(colour_to_rgba(roles.line())))
            .child(self.editor_form(cx))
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
            .child(editor);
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

pub fn open_style_manager_window(
    opener: Option<&mut Window>,
    cx: &mut App,
) -> Result<bool, CommandError> {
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
    };
    Ok(open_dialog_window(spec, opener, cx, move |_, cx| {
        let mut view = StyleManagerView::new(dir, workspace, settings, i18n, cx);
        view.set_visible(true, cx);
        if let Some(styles) = view
            .active_session(cx)
            .and_then(|s| document_styles(s.read(cx).session()))
            && !styles.is_empty()
        {
            let _ = view.begin_edit(false, 0, cx);
        }
        view
    }))
}
