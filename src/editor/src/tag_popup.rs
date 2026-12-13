use gpui::{Context, EventEmitter, MouseButton, Render, SharedString, Window, div, prelude::*, px};
use hikari_a11y::ControlA11yExt as _;
use hikari_editor_core::{ActiveHover, TAG_LIST_MAX_VISIBLE, TagListOptions, TagListRow};
use hikari_i18n::FluentArgs;
use hikari_shell::{I18nEntity, active_theme, colour_to_rgba};

/// Events emitted by [`TagListPopup`] when the user picks or dismisses a completion item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TagListPopupEvent {
    Accept(usize),
    Dismiss,
    ToggleOption(TagListOptions),
}

/// Returns the localized description for a built-in ASS override tag.
pub fn tag_description(i18n: &I18nEntity, tag: &str) -> String {
    match tag {
        "1a" => i18n
            .get("tag-list-transparency-of-primary-colour")
            .into_owned(),
        "2a" => i18n
            .get("tag-list-transparency-of-secondary-colour")
            .into_owned(),
        "3a" => i18n
            .get("tag-list-transparency-of-border-colour")
            .into_owned(),
        "4a" => i18n
            .get("tag-list-transparency-of-shadow-colour")
            .into_owned(),
        "1c" => i18n.get("tag-list-primary-colour").into_owned(),
        "2c" => i18n.get("tag-list-secondary-colour").into_owned(),
        "3c" => i18n.get("tag-list-border-colour").into_owned(),
        "4c" => i18n.get("tag-list-shadow-colour").into_owned(),
        "1img" => i18n.get("tag-list-png-mask-of-primary-colour").into_owned(),
        "2img" => i18n
            .get("tag-list-png-mask-of-secondary-colour")
            .into_owned(),
        "3img" => i18n.get("tag-list-png-mask-of-border-colour").into_owned(),
        "4img" => i18n.get("tag-list-png-mask-of-shadow-colour").into_owned(),
        "1va" => i18n
            .get("tag-list-transparency-gradient-of-primary-colour")
            .into_owned(),
        "2va" => i18n
            .get("tag-list-transparency-gradient-of-secondary-colou")
            .into_owned(),
        "3va" => i18n
            .get("tag-list-transparency-gradient-of-border-colour")
            .into_owned(),
        "4va" => i18n
            .get("tag-list-transparency-gradient-of-shadow-colour")
            .into_owned(),
        "1vc" => i18n.get("tag-list-gradient-of-primary-colour").into_owned(),
        "2vc" => i18n
            .get("tag-list-gradient-of-secondary-colour")
            .into_owned(),
        "3vc" => i18n.get("tag-list-gradient-of-border-colour").into_owned(),
        "4vc" => i18n.get("tag-list-gradient-of-shadow-colour").into_owned(),
        "a" => i18n.get("tag-list-text-alignment-ssa").into_owned(),
        "alpha" => i18n.get("tag-list-transparency").into_owned(),
        "an" => i18n.get("tag-list-text-position").into_owned(),
        "b" => i18n.get("tag-list-bold-text").into_owned(),
        "be" => i18n.get("tag-list-edge-blur").into_owned(),
        "blur" => i18n.get("tag-list-blur-of-border-shadow-or").into_owned(),
        "bord" => i18n.get("tag-list-thickness-of-border").into_owned(),
        "clip" => i18n.get("tag-list-vector-clip-rectangle-clip").into_owned(),
        "distort" => i18n.get("tag-list-font-distortion").into_owned(),
        "fad" => i18n
            .get("tag-list-fading-in-fading-out-of-14c49c1d")
            .into_owned(),
        "fade" => i18n
            .get("tag-list-fading-in-fading-out-of-5136f3b9")
            .into_owned(),
        "fax" => i18n.get("tag-list-skew-on-x-axis").into_owned(),
        "fay" => i18n.get("tag-list-skew-on-y-axis").into_owned(),
        "fe" => i18n.get("tag-list-text-encoding").into_owned(),
        "fn" => i18n.get("tag-list-font-name").into_owned(),
        "fr" | "frz" => i18n.get("tag-list-rotation-on-z-axis").into_owned(),
        "frs" => i18n.get("tag-list-text-rounding").into_owned(),
        "frx" => i18n.get("tag-list-rotation-on-x-axis").into_owned(),
        "fry" => i18n.get("tag-list-rotation-on-y-axis").into_owned(),
        "fs" => i18n.get("tag-list-font-size").into_owned(),
        "fsc" => i18n.get("tag-list-scale-on-x-and-y").into_owned(),
        "fscx" => i18n.get("tag-list-scale-on-x-axis").into_owned(),
        "fscy" => i18n.get("tag-list-scale-on-y-axis").into_owned(),
        "fsp" => i18n.get("tag-list-font-spacing").into_owned(),
        "fsvp" => i18n.get("tag-list-vertical-font-spacing").into_owned(),
        "i" => i18n.get("tag-list-italic-text").into_owned(),
        "iclip" => i18n
            .get("tag-list-reverse-vector-clip-or-rectangle")
            .into_owned(),
        "jitter" => i18n.get("tag-list-text-jitter").into_owned(),
        "k" => i18n.get("tag-list-karaoke-timing").into_owned(),
        "kf" => i18n
            .get("tag-list-karaoke-timing-smooth-transition")
            .into_owned(),
        "ko" => i18n.get("tag-list-karaoke-timing-border").into_owned(),
        "kt" => i18n
            .get("tag-list-karaoke-timing-not-supported")
            .into_owned(),
        "move" => i18n.get("tag-list-text-movement").into_owned(),
        "mover" => i18n
            .get("tag-list-text-movement-along-a-circle")
            .into_owned(),
        "moves3" => i18n
            .get("tag-list-text-movement-along-a-curve-e2c1e667")
            .into_owned(),
        "moves4" => i18n
            .get("tag-list-text-movement-along-a-curve-ad5a09d3")
            .into_owned(),
        "movevc" => i18n.get("tag-list-vector-drawing-movement").into_owned(),
        "org" => i18n.get("tag-list-anchor-for-rotation").into_owned(),
        "p" => i18n.get("tag-list-drawing-and-its-scale").into_owned(),
        "pbo" => i18n.get("tag-list-offset-of-y-vector-points").into_owned(),
        "pos" => i18n.get("tag-list-text-position").into_owned(),
        "q" => i18n.get("tag-list-text-wrap-method").into_owned(),
        "r" => i18n.get("tag-list-reset-tags").into_owned(),
        "rnd" => i18n.get("tag-list-font-point-randomness").into_owned(),
        "rnds" => i18n.get("tag-list-font-point-randomness-seed").into_owned(),
        "rndx" => i18n.get("tag-list-font-point-randomness-on-x").into_owned(),
        "rndy" => i18n.get("tag-list-font-point-randomness-on-y").into_owned(),
        "rndz" => i18n.get("tag-list-font-point-randomness-on-z").into_owned(),
        "s" => i18n.get("tag-list-text-strikethrough").into_owned(),
        "shad" => i18n.get("tag-list-text-shadow").into_owned(),
        "t" => i18n.get("tag-list-text-animation").into_owned(),
        "u" => i18n.get("tag-list-text-underline").into_owned(),
        "xbord" => i18n.get("tag-list-border-on-x-axis").into_owned(),
        "ybord" => i18n.get("tag-list-border-on-y-axis").into_owned(),
        "xshad" => i18n.get("tag-list-shadow-on-x-axis").into_owned(),
        "yshad" => i18n.get("tag-list-shadow-on-y-axis").into_owned(),
        "z" => i18n.get("tag-list-z-coordinate-for-tags-frx").into_owned(),
        _ => String::new(),
    }
}

/// Formats one tag completion row for display (with optional localized description).
pub fn format_tag_row(i18n: &I18nEntity, row: &TagListRow, show_description: bool) -> String {
    match row {
        TagListRow::CoreTag { tag, .. } => {
            if show_description {
                let desc = tag_description(i18n, tag);
                if desc.is_empty() {
                    (*tag).to_owned()
                } else {
                    format!("{tag} - {desc}")
                }
            } else {
                (*tag).to_owned()
            }
        }
        TagListRow::Provider { label, .. } => label.clone(),
    }
}

/// Formats the screen-reader announcement for the selected tag row (e.g. `\be, Edge blur, 2 of 20`).
pub fn format_selected_announcement(
    i18n: &I18nEntity,
    rows: &[TagListRow],
    selected: usize,
) -> String {
    let Some(row) = rows.get(selected) else {
        return String::new();
    };
    let (name, desc) = match row {
        TagListRow::CoreTag { tag, .. } => (format!("\\{tag}"), tag_description(i18n, tag)),
        TagListRow::Provider { label, detail, .. } => (label.clone(), detail.clone()),
    };
    let mut args = FluentArgs::new();
    args.set("arg1", name);
    args.set("arg2", desc);
    args.set("arg3", (selected + 1) as i64);
    args.set("arg4", rows.len() as i64);
    i18n.format("tag-list-of", &args)
}

/// Inline completion and hover popup anchored to the edit box caret via [`hikari_shell::InlineOverlayHost`].
pub struct TagListPopup {
    rows: Vec<TagListRow>,
    selected: usize,
    hover: Option<ActiveHover>,
    options: TagListOptions,
    options_open: bool,
}

impl EventEmitter<TagListPopupEvent> for TagListPopup {}

impl Default for TagListPopup {
    fn default() -> Self {
        Self::new()
    }
}

impl TagListPopup {
    pub fn new() -> Self {
        Self {
            rows: Vec::new(),
            selected: 0,
            hover: None,
            options: TagListOptions::NONE,
            options_open: false,
        }
    }

    pub fn set_rows(&mut self, rows: Vec<TagListRow>, selected: usize, cx: &mut Context<Self>) {
        self.rows = rows;
        self.selected = selected.min(self.rows.len().saturating_sub(1));
        cx.notify();
    }

    pub fn set_options(&mut self, options: TagListOptions, cx: &mut Context<Self>) {
        self.options = options;
        cx.notify();
    }

    pub fn options(&self) -> TagListOptions {
        self.options
    }

    pub fn options_open(&self) -> bool {
        self.options_open
    }

    pub fn set_options_open(&mut self, open: bool, cx: &mut Context<Self>) {
        self.options_open = open;
        cx.notify();
    }

    pub fn set_hover(&mut self, hover: Option<ActiveHover>, cx: &mut Context<Self>) {
        if self.hover != hover {
            self.hover = hover;
            cx.notify();
        }
    }

    pub fn rows(&self) -> &[TagListRow] {
        &self.rows
    }

    pub fn display_rows(&self, i18n: &I18nEntity) -> Vec<String> {
        let show_desc = self.options.contains(TagListOptions::SHOW_DESCRIPTION);
        self.rows
            .iter()
            .map(|r| format_tag_row(i18n, r, show_desc))
            .collect()
    }

    pub fn selected(&self) -> usize {
        self.selected
    }

    pub fn selected_announcement(&self, i18n: &I18nEntity) -> String {
        format_selected_announcement(i18n, &self.rows, self.selected)
    }

    pub fn hover(&self) -> Option<&ActiveHover> {
        self.hover.as_ref()
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty() && self.hover.is_none()
    }

    pub fn shown_rows(&self) -> usize {
        self.rows.len().min(TAG_LIST_MAX_VISIBLE)
    }

    pub fn more_options_label(i18n: &I18nEntity) -> String {
        i18n.get("workspace-more-options").into_owned()
    }
}

fn row_label_and_detail(row: &TagListRow) -> (SharedString, SharedString) {
    match row {
        TagListRow::CoreTag { tag, .. } => (SharedString::from(*tag), SharedString::default()),
        TagListRow::Provider { label, detail, .. } => (
            SharedString::from(label.clone()),
            SharedString::from(detail.clone()),
        ),
    }
}

impl Render for TagListPopup {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = active_theme(cx);
        let roles = theme.roles;

        let mut body = div()
            .id("tag-list-popup")
            .flex()
            .flex_col()
            .p_1()
            .gap(px(2.0));

        for (idx, row) in self.rows.iter().take(TAG_LIST_MAX_VISIBLE).enumerate() {
            let is_selected = idx == self.selected;
            let (label, detail) = row_label_and_detail(row);
            body = body.child(
                div()
                    .id(("tag-list-row", idx))
                    .flex()
                    .justify_between()
                    .gap_2()
                    .px_2()
                    .py(px(3.0))
                    .rounded(px(3.0))
                    .bg(colour_to_rgba(if is_selected {
                        roles.select()
                    } else {
                        roles.raised()
                    }))
                    .a11y_button(label.clone())
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            this.selected = idx;
                            cx.emit(TagListPopupEvent::Accept(idx));
                            cx.notify();
                        }),
                    )
                    .child(div().text_xs().child(label))
                    .when(!detail.is_empty(), |el| {
                        el.child(
                            div()
                                .text_xs()
                                .text_color(colour_to_rgba(roles.muted()))
                                .child(detail),
                        )
                    }),
            );
        }

        if let Some(hover) = &self.hover {
            body = body.child(
                div()
                    .id("tag-list-hover")
                    .px_2()
                    .py_1()
                    .border_t_1()
                    .border_color(colour_to_rgba(roles.line()))
                    .text_xs()
                    .text_color(colour_to_rgba(roles.muted()))
                    .child(SharedString::from(hover.text.clone())),
            );
        }

        body
    }
}
