use gpui::{
    AnyElement, App, Div, ElementId, FontWeight, Hsla, IntoElement, Keystroke, ParentElement as _,
    Pixels, Rgba, SharedString, Stateful, Styled as _, Window, div, prelude::*, px,
};
use hikari_shell::{active_theme, program_direction};
use hikari_theme::ui_font::{TypeRole, UiFont, UiFontStyled as _};
use hikari_theme::{Colour, IconBridge, PortKind, ResolvedTheme};

/// A border of any pixel width on every edge.
pub trait BorderPx: gpui::Styled + Sized {
    fn border_px(mut self, width: Pixels) -> Self {
        let edges = &mut self.style().border_widths;
        edges.top = Some(width.into());
        edges.right = Some(width.into());
        edges.bottom = Some(width.into());
        edges.left = Some(width.into());
        self
    }
}

impl<T: gpui::Styled> BorderPx for T {}
pub const CONTROL_HEIGHT: f32 = 24.0;
pub const RADIUS: f32 = 4.0;
pub const POPUP_RADIUS: f32 = 6.0;
const KEYCAP: TypeRole = TypeRole::pixel_factor(0.8, FontWeight::BOLD);

/// The theme colours the node views paint with.
#[derive(Clone, Copy)]
pub struct Pal {
    pub theme: ResolvedTheme,
    pub background: Rgba,
    pub panel: Rgba,
    pub raised: Rgba,
    pub field: Rgba,
    pub text: Rgba,
    pub muted: Rgba,
    pub line: Rgba,
    pub control: Rgba,
    pub disabled: Rgba,
    pub accent: Rgba,
    pub on_accent: Rgba,
    pub select: Rgba,
    pub hover: Rgba,
    pub pressed: Rgba,
    pub focus: Rgba,
    pub danger: Rgba,
    pub warning: Rgba,
    pub success: Rgba,
    pub high_contrast: bool,
}

impl Pal {
    pub fn of(cx: &App) -> Self {
        let theme = active_theme(cx);
        let r = theme.roles;
        Self {
            theme,
            background: r.background().to_gpui_rgba(),
            panel: r.panel().to_gpui_rgba(),
            raised: r.raised().to_gpui_rgba(),
            field: r.field().to_gpui_rgba(),
            text: r.text().to_gpui_rgba(),
            muted: r.muted().to_gpui_rgba(),
            line: r.line().to_gpui_rgba(),
            control: r.control().to_gpui_rgba(),
            disabled: r.disabled().to_gpui_rgba(),
            accent: r.accent().to_gpui_rgba(),
            on_accent: r.on_accent().to_gpui_rgba(),
            select: r.select().to_gpui_rgba(),
            hover: r.hover().to_gpui_rgba(),
            pressed: r.pressed().to_gpui_rgba(),
            focus: r.focus().to_gpui_rgba(),
            danger: r.danger().to_gpui_rgba(),
            warning: r.warning().to_gpui_rgba(),
            success: r.success().to_gpui_rgba(),
            high_contrast: theme.theme_type.is_high_contrast(),
        }
    }

    /// The colour of a port of `port_type` (`Theme.ports` in Qt), muted for unknown types.
    pub fn port(&self, port_type: &str) -> Rgba {
        let kind = match port_type {
            "Units" => PortKind::Units,
            "Tags" => PortKind::Tags,
            "Number" => PortKind::Number,
            "Text" => PortKind::Text,
            "Colour" => PortKind::Colour,
            "Point" => PortKind::Point,
            "Bool" => PortKind::Bool,
            "Drawing" => PortKind::Drawing,
            _ => return self.muted,
        };
        self.theme.content.port(kind).to_gpui_rgba()
    }

    pub fn wire(&self, port_type: &str) -> Rgba {
        if self.high_contrast {
            self.text
        } else {
            self.port(port_type)
        }
    }

    pub fn colour(&self, rgba: Rgba) -> Colour {
        Colour::from_rgba(
            (rgba.r * 255.0).round() as u8,
            (rgba.g * 255.0).round() as u8,
            (rgba.b * 255.0).round() as u8,
            (rgba.a * 255.0).round() as u8,
        )
    }
}

pub fn alpha(c: Rgba, a: f32) -> Rgba {
    Rgba { a, ..c }
}

/// `Qt.darker(c, factor)`: the same hue at `1 / factor` of the value.
pub fn darker(c: Rgba, factor: f32) -> Rgba {
    Rgba {
        r: c.r / factor,
        g: c.g / factor,
        b: c.b / factor,
        a: c.a,
    }
}

pub fn hsla(c: Rgba) -> Hsla {
    Hsla::from(c)
}

/// A themed icon, or an empty box of the same size when the role has no artwork.
pub fn icon(
    role: &str,
    size: f32,
    colour: Rgba,
    accent: Rgba,
    window: &Window,
    cx: &App,
) -> AnyElement {
    let pal = Pal::of(cx);
    IconBridge::try_global(cx)
        .and_then(|b| {
            b.icon_element(
                role,
                px(size),
                pal.colour(colour),
                pal.colour(accent),
                program_direction(cx).is_rtl(),
                window,
            )
        })
        .map(IntoElement::into_any_element)
        .unwrap_or_else(|| div().size(px(size)).flex_shrink_0().into_any_element())
}

pub fn label(text: impl Into<SharedString>, colour: Rgba) -> Div {
    div()
        .text_color(colour)
        .whitespace_nowrap()
        .child(text.into())
}

pub fn bold(text: impl Into<SharedString>, colour: Rgba) -> Div {
    label(text, colour).font_weight(FontWeight::BOLD)
}

/// A flat tool button: an icon, optionally with text beside it.
#[allow(clippy::too_many_arguments)]
pub fn tool_button(
    id: impl Into<ElementId>,
    icon_role: &str,
    text: Option<SharedString>,
    enabled: bool,
    down: bool,
    pal: &Pal,
    window: &Window,
    cx: &App,
) -> Stateful<Div> {
    let colour = if enabled { pal.text } else { pal.disabled };
    let accent = if enabled { pal.accent } else { pal.disabled };
    let hover = pal.hover;
    let mut b = div()
        .id(id)
        .h(px(CONTROL_HEIGHT))
        .min_w(px(CONTROL_HEIGHT))
        .px(px(if text.is_some() { 6.0 } else { 4.0 }))
        .flex()
        .flex_row()
        .items_center()
        .justify_center()
        .gap(px(6.0))
        .rounded(px(RADIUS))
        .flex_shrink_0()
        .child(icon(icon_role, 16.0, colour, accent, window, cx));
    if let Some(text) = text {
        b = b.child(label(text, colour));
    }
    if down {
        b = b.bg(pal.pressed);
    }
    if enabled {
        b = b.cursor_pointer().hover(move |s| s.bg(hover));
    }
    b
}

/// A text button: `primary` fills it with the accent colour, `flat` drops its frame.
pub fn button(
    id: impl Into<ElementId>,
    text: impl Into<SharedString>,
    primary: bool,
    flat: bool,
    enabled: bool,
    pal: &Pal,
) -> Stateful<Div> {
    if primary {
        return primary_button(id, text, enabled, false, pal);
    }
    let (bg, fg, border) = if flat {
        (
            alpha(pal.raised, 0.0),
            if enabled { pal.text } else { pal.disabled },
            alpha(pal.line, 0.0),
        )
    } else {
        (
            pal.raised,
            if enabled { pal.text } else { pal.disabled },
            pal.control,
        )
    };
    let hover = pal.hover;
    let mut b = div()
        .id(id)
        .h(px(CONTROL_HEIGHT))
        .px(px(12.0))
        .flex()
        .flex_row()
        .items_center()
        .justify_center()
        .gap(px(6.0))
        .rounded(px(RADIUS))
        .bg(bg)
        .border_1()
        .border_color(border)
        .flex_shrink_0()
        .child(label(text, fg));
    if enabled {
        b = b.cursor_pointer().hover(move |s| s.bg(hover));
    }
    b
}

/// A port's 10 px marker: a diamond for units, a rounded square for tags, else a dot.
pub fn port_marker(port_type: &str, hollow: bool, pal: &Pal) -> AnyElement {
    let colour = pal.port(port_type);
    let fill = if hollow { pal.field } else { colour };
    let edge = if hollow { colour } else { darker(colour, 1.25) };
    let width = if hollow { 2.0 } else { 1.0 };
    if port_type == "Units" {
        let (fill, edge) = (hsla(fill), hsla(edge));
        return gpui::canvas(
            |_, _, _| {},
            move |bounds, _, window, _| {
                let c = bounds.center();
                let half = px(4.0 * std::f32::consts::SQRT_2);
                let pts = [
                    gpui::point(c.x, c.y - half),
                    gpui::point(c.x + half, c.y),
                    gpui::point(c.x, c.y + half),
                    gpui::point(c.x - half, c.y),
                ];
                let mut f = gpui::PathBuilder::fill();
                f.move_to(pts[0]);
                for p in &pts[1..] {
                    f.line_to(*p);
                }
                f.close();
                if let Ok(path) = f.build() {
                    window.paint_path(path, fill);
                }
                let mut e = gpui::PathBuilder::stroke(px(width));
                e.move_to(pts[0]);
                for p in &pts[1..] {
                    e.line_to(*p);
                }
                e.close();
                if let Ok(path) = e.build() {
                    window.paint_path(path, edge);
                }
            },
        )
        .size(px(10.0))
        .flex_shrink_0()
        .into_any_element();
    }
    let d = 10.0;
    div()
        .size(px(d))
        .flex_shrink_0()
        .rounded(px(if port_type == "Tags" { 1.0 } else { d / 2.0 }))
        .bg(fill)
        .border_color(edge)
        .border_px(px(width))
        .into_any_element()
}

/// The accent button; `quiet` draws an enabled one outlined, like a disabled one.
pub fn primary_button(
    id: impl Into<ElementId>,
    text: impl Into<SharedString>,
    enabled: bool,
    quiet: bool,
    pal: &Pal,
) -> Stateful<Div> {
    let filled = enabled && !quiet;
    let dark = pal.theme.theme_type.is_dark();
    let fg = if filled {
        pal.on_accent
    } else if enabled {
        pal.text
    } else {
        pal.disabled
    };
    let (hover, down) = if filled {
        (
            darker(pal.accent, if dark { 1.1 } else { 1.15 }),
            darker(pal.accent, if dark { 1.25 } else { 1.35 }),
        )
    } else {
        (pal.hover, pal.pressed)
    };
    let mut b = div()
        .id(id)
        .h(px(CONTROL_HEIGHT))
        .min_w(px(80.0))
        .px(px(12.0))
        .flex()
        .flex_row()
        .items_center()
        .justify_center()
        .rounded(px(RADIUS))
        .flex_shrink_0()
        .child(label(text, fg).font_weight(FontWeight::SEMIBOLD));
    b = if filled {
        b.bg(pal.accent)
    } else {
        b.border_1().border_color(pal.line)
    };
    if enabled {
        b = b
            .cursor_pointer()
            .hover(move |s| s.bg(hover))
            .active(move |s| s.bg(down));
    }
    b
}

/// A combo box face: the current text and a down arrow.
pub fn combo(
    id: impl Into<ElementId>,
    text: impl Into<SharedString>,
    width: f32,
    enabled: bool,
    open: bool,
    pal: &Pal,
) -> Stateful<Div> {
    let fg = if enabled { pal.text } else { pal.disabled };
    let hover = pal.hover;
    let mut b = div()
        .id(id)
        .w(px(width))
        .h(px(CONTROL_HEIGHT))
        .pl(px(8.0))
        .pr(px(6.0))
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(4.0))
        .rounded(px(RADIUS))
        .bg(pal.field)
        .border_1()
        .border_color(if open { pal.focus } else { pal.control })
        .flex_shrink_0()
        .child(label(text, fg).overflow_hidden().text_ellipsis().flex_1())
        .child(label("⌄", pal.muted));
    if enabled {
        b = b.cursor_pointer().hover(move |s| s.bg(hover));
    }
    b
}

/// Shared look of a popup's frame: raised, outlined, rounded.
pub fn popup_frame(pal: &Pal) -> Div {
    div()
        .bg(pal.raised)
        .border_1()
        .border_color(pal.line)
        .rounded(px(POPUP_RADIUS))
        .shadow_md()
        .text_color(pal.text)
        .child(hikari_shell::covers_web_views())
}

/// A one-line text input's text, caret and selection, edited by keystrokes routed to it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TextInput {
    pub text: String,
    cursor: usize,
    anchor: Option<usize>,
}

/// What a keystroke did to a [`TextInput`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextKey {
    Edited,
    Moved,
    Accept,
    Cancel,
    Up,
    Down,
    Tab,
    Ignored,
}

impl TextInput {
    pub fn new(text: impl Into<String>) -> Self {
        let text = text.into();
        let cursor = text.len();
        Self {
            text,
            cursor,
            anchor: None,
        }
    }

    /// Starts with everything selected, as a field opened for renaming does.
    pub fn selected_all(text: impl Into<String>) -> Self {
        let mut t = Self::new(text);
        t.anchor = Some(0);
        t
    }

    pub fn set_text(&mut self, text: impl Into<String>) {
        self.text = text.into();
        self.cursor = self.text.len();
        self.anchor = None;
    }

    pub fn trimmed(&self) -> &str {
        self.text.trim()
    }

    pub fn cursor(&self) -> usize {
        self.cursor
    }

    pub fn set_cursor(&mut self, at: usize) {
        self.cursor = at.min(self.text.len());
        self.anchor = None;
    }

    /// Ctrl+C, Ctrl+X and Ctrl+V through the system clipboard, then [`Self::handle_key`].
    pub fn handle_key_with_clipboard(&mut self, ks: &Keystroke, cx: &mut App) -> TextKey {
        let m = &ks.modifiers;
        if (m.control || m.platform) && !m.alt && !m.shift {
            match ks.key.as_str() {
                "c" | "x" => {
                    if let Some((from, to)) = self.selection() {
                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                            self.text[from..to].to_owned(),
                        ));
                        if ks.key == "x" {
                            self.delete_selection();
                            return TextKey::Edited;
                        }
                    }
                    return TextKey::Moved;
                }
                "v" => {
                    let text = cx
                        .read_from_clipboard()
                        .and_then(|c| c.text())
                        .unwrap_or_default();
                    let line = text.lines().next().unwrap_or("").to_owned();
                    self.insert(&line);
                    return TextKey::Edited;
                }
                _ => {}
            }
        }
        self.handle_key(ks)
    }

    /// The line and column (in bytes) of the cursor.
    pub fn line_col(&self) -> (usize, usize) {
        let before = &self.text[..self.cursor];
        let line = before.matches('\n').count();
        let col = before
            .rfind('\n')
            .map_or(self.cursor, |i| self.cursor - i - 1);
        (line, col)
    }

    /// Moves the cursor a line up or down, keeping its column where the line allows.
    pub fn move_line(&mut self, down: bool) -> bool {
        let (line, col) = self.line_col();
        let starts: Vec<usize> = std::iter::once(0)
            .chain(self.text.match_indices('\n').map(|(i, _)| i + 1))
            .collect();
        let target = if down { line + 1 } else { line.wrapping_sub(1) };
        let Some(start) = starts.get(target).copied() else {
            return false;
        };
        let end = starts.get(target + 1).map_or(self.text.len(), |s| s - 1);
        let mut at = (start + col).min(end);
        while !self.text.is_char_boundary(at) {
            at -= 1;
        }
        self.set_cursor(at);
        true
    }

    /// Paints several lines, with the caret on the cursor's line when focused.
    pub fn render_lines(&self, focused: bool, placeholder: &str, colour: Rgba, pal: &Pal) -> Div {
        let mut col = div().flex().flex_col();
        if self.text.is_empty() {
            let mut row = div().flex().flex_row().items_center().min_h(px(16.0));
            if focused {
                row = row.child(caret(pal));
            }
            return col.child(
                row.child(
                    div()
                        .text_color(pal.muted)
                        .child(SharedString::from(placeholder.to_owned())),
                ),
            );
        }
        let mut offset = 0;
        for line in self.text.split('\n') {
            let end = offset + line.len();
            let mut row = div()
                .flex()
                .flex_row()
                .items_center()
                .min_h(px(16.0))
                .whitespace_nowrap()
                .text_color(colour);
            if focused && self.cursor >= offset && self.cursor <= end {
                let at = self.cursor - offset;
                if at > 0 {
                    row = row.child(SharedString::from(line[..at].to_owned()));
                }
                row = row.child(caret(pal));
                if at < line.len() {
                    row = row.child(SharedString::from(line[at..].to_owned()));
                }
            } else {
                row = row.child(SharedString::from(line.to_owned()));
            }
            col = col.child(row);
            offset = end + 1;
        }
        col
    }

    fn selection(&self) -> Option<(usize, usize)> {
        let a = self.anchor?;
        (a != self.cursor).then(|| (a.min(self.cursor), a.max(self.cursor)))
    }

    fn delete_selection(&mut self) -> bool {
        let Some((from, to)) = self.selection() else {
            return false;
        };
        self.text.replace_range(from..to, "");
        self.cursor = from;
        self.anchor = None;
        true
    }

    fn prev(&self, at: usize) -> usize {
        self.text[..at]
            .char_indices()
            .next_back()
            .map_or(0, |(i, _)| i)
    }

    fn next(&self, at: usize) -> usize {
        self.text[at..]
            .chars()
            .next()
            .map_or(self.text.len(), |c| at + c.len_utf8())
    }

    fn word_left(&self, at: usize) -> usize {
        let mut i = at;
        while i > 0 && self.text[..i].ends_with(char::is_whitespace) {
            i = self.prev(i);
        }
        while i > 0 && !self.text[..i].ends_with(char::is_whitespace) {
            i = self.prev(i);
        }
        i
    }

    fn word_right(&self, at: usize) -> usize {
        let mut i = at;
        while i < self.text.len() && !self.text[i..].starts_with(char::is_whitespace) {
            i = self.next(i);
        }
        while i < self.text.len() && self.text[i..].starts_with(char::is_whitespace) {
            i = self.next(i);
        }
        i
    }

    fn move_to(&mut self, to: usize, extend: bool) {
        if extend {
            if self.anchor.is_none() {
                self.anchor = Some(self.cursor);
            }
        } else {
            self.anchor = None;
        }
        self.cursor = to;
    }

    pub fn insert(&mut self, s: &str) {
        self.delete_selection();
        self.text.insert_str(self.cursor, s);
        self.cursor += s.len();
    }

    pub fn handle_key(&mut self, ks: &Keystroke) -> TextKey {
        let m = &ks.modifiers;
        let word = m.control || m.alt;
        match ks.key.as_str() {
            "enter" => return TextKey::Accept,
            "escape" => return TextKey::Cancel,
            "up" => return TextKey::Up,
            "down" => return TextKey::Down,
            "tab" => return TextKey::Tab,
            "backspace" => {
                if !self.delete_selection() && self.cursor > 0 {
                    let from = if word {
                        self.word_left(self.cursor)
                    } else {
                        self.prev(self.cursor)
                    };
                    self.text.replace_range(from..self.cursor, "");
                    self.cursor = from;
                }
                return TextKey::Edited;
            }
            "delete" => {
                if !self.delete_selection() && self.cursor < self.text.len() {
                    let to = if word {
                        self.word_right(self.cursor)
                    } else {
                        self.next(self.cursor)
                    };
                    self.text.replace_range(self.cursor..to, "");
                }
                return TextKey::Edited;
            }
            "left" => {
                let to = match self.selection() {
                    Some((from, _)) if !m.shift => from,
                    _ if word => self.word_left(self.cursor),
                    _ => self.prev(self.cursor),
                };
                self.move_to(to, m.shift);
                return TextKey::Moved;
            }
            "right" => {
                let to = match self.selection() {
                    Some((_, to)) if !m.shift => to,
                    _ if word => self.word_right(self.cursor),
                    _ => self.next(self.cursor),
                };
                self.move_to(to, m.shift);
                return TextKey::Moved;
            }
            "home" => {
                self.move_to(0, m.shift);
                return TextKey::Moved;
            }
            "end" => {
                let end = self.text.len();
                self.move_to(end, m.shift);
                return TextKey::Moved;
            }
            _ => {}
        }
        if (m.control || m.platform) && !m.alt {
            if ks.key == "a" {
                self.anchor = Some(0);
                self.cursor = self.text.len();
                return TextKey::Moved;
            }
            return TextKey::Ignored;
        }
        match ks.key_char.as_deref() {
            Some(ch) if !ch.is_empty() && !ch.chars().any(char::is_control) => {
                self.insert(ch);
                TextKey::Edited
            }
            _ => TextKey::Ignored,
        }
    }

    /// Paints the text with a caret (when focused) and the selection behind it.
    pub fn render(&self, focused: bool, placeholder: &str, colour: Rgba, pal: &Pal) -> Div {
        let mut row = div()
            .flex()
            .flex_row()
            .items_center()
            .overflow_hidden()
            .whitespace_nowrap();
        if self.text.is_empty() {
            if focused {
                row = row.child(caret(pal));
            }
            return row.child(
                div()
                    .text_color(pal.muted)
                    .child(SharedString::from(placeholder.to_owned())),
            );
        }
        let (from, to) = self.selection().unwrap_or((self.cursor, self.cursor));
        let piece = |s: &str| div().child(SharedString::from(s.to_owned()));
        if from > 0 {
            row = row.child(piece(&self.text[..from]).text_color(colour));
        }
        if focused && self.cursor == from {
            row = row.child(caret(pal));
        }
        if to > from {
            let selected = piece(&self.text[from..to]);
            row = row.child(if focused {
                selected.bg(pal.accent).text_color(pal.on_accent)
            } else {
                selected.text_color(colour)
            });
        }
        if focused && self.cursor == to && to > from {
            row = row.child(caret(pal));
        }
        if to < self.text.len() {
            row = row.child(piece(&self.text[to..]).text_color(colour));
        }
        row
    }
}

fn caret(pal: &Pal) -> Div {
    div().w(px(1.0)).h(px(15.0)).bg(pal.text).flex_shrink_0()
}

/// A framed one-line text field around a [`TextInput`], drawn as qt-final's `FieldBackground`.
pub fn text_field(
    id: impl Into<ElementId>,
    input: &TextInput,
    focused: bool,
    placeholder: &str,
    pal: &Pal,
) -> Stateful<Div> {
    let hover = pal.text;
    div()
        .id(id)
        .h(px(CONTROL_HEIGHT))
        .px(px(7.0))
        .flex()
        .items_center()
        .rounded(px(RADIUS))
        .bg(pal.field)
        .border_1()
        .border_color(if focused { pal.accent } else { pal.control })
        .when(!focused, |d| d.hover(move |s| s.border_color(hover)))
        .cursor_text()
        .child(input.render(focused, placeholder, pal.text, pal))
}

/// The node card's rename field, with qt-final's own 2 px focus or problem border.
pub fn card_rename_field(
    id: impl Into<ElementId>,
    input: &TextInput,
    problem: bool,
    pal: &Pal,
) -> Stateful<Div> {
    div()
        .id(id)
        .h(px(CONTROL_HEIGHT))
        .px(px(6.0))
        .flex()
        .items_center()
        .rounded(px(2.0))
        .bg(pal.field)
        .border_2()
        .border_color(if problem { pal.danger } else { pal.focus })
        .cursor_text()
        .child(input.render(true, "", pal.text, pal))
}

/// One row of a [`Menu`].
#[derive(Debug, Clone, PartialEq)]
pub enum MenuEntry {
    Item(MenuItem),
    Heading(String),
    Separator,
    Submenu {
        icon: Option<&'static str>,
        text: String,
        enabled: bool,
        entries: Vec<MenuEntry>,
    },
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct MenuItem {
    pub id: String,
    pub icon: Option<&'static str>,
    pub text: String,
    pub keys: String,
    pub enabled: bool,
    pub checkable: bool,
    pub checked: bool,
    pub danger: bool,
}

impl MenuItem {
    pub fn new(id: impl Into<String>, text: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            text: text.into(),
            enabled: true,
            ..Self::default()
        }
    }

    pub fn icon(mut self, role: &'static str) -> Self {
        self.icon = Some(role);
        self
    }

    pub fn keys(mut self, keys: impl Into<String>) -> Self {
        self.keys = keys.into();
        self
    }

    pub fn enabled(mut self, on: bool) -> Self {
        self.enabled = on;
        self
    }

    pub fn checked(mut self, on: bool) -> Self {
        self.checkable = true;
        self.checked = on;
        self
    }

    pub fn danger(mut self) -> Self {
        self.danger = true;
        self
    }

    pub fn entry(self) -> MenuEntry {
        MenuEntry::Item(self)
    }
}

/// An open popup menu: its rows, where it opened (window coordinates) and the keyboard state.
#[derive(Debug, Clone, PartialEq)]
pub struct Menu {
    pub key: &'static str,
    pub entries: Vec<MenuEntry>,
    pub at: gpui::Point<Pixels>,
    /// The menu corner placed at `at`.
    pub corner: gpui::Anchor,
    /// Drawn as a combo box's list (Fusion's ComboBox popup) instead of a menu.
    pub list: Option<ComboList>,
    pub highlighted: Option<usize>,
    pub open_submenu: Option<usize>,
    pub sub_highlighted: Option<usize>,
}

/// How a [`Menu`] shown as a combo box's list is sized and which row is the box's value.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ComboList {
    pub width: f32,
    pub current: Option<usize>,
}

/// Records an element's bounds each frame, for a popup placed against it.
pub fn bounds_probe(slot: std::rc::Rc<std::cell::Cell<gpui::Bounds<Pixels>>>) -> impl IntoElement {
    gpui::canvas(move |b, _, _| slot.set(b), |_, _, _, _| {})
        .absolute()
        .top_0()
        .left_0()
        .size_full()
}

/// What a key did to an open menu.
#[derive(Debug, Clone, PartialEq)]
pub enum MenuKey {
    Handled,
    Close,
    Pick(String),
}

impl Menu {
    pub fn new(key: &'static str, entries: Vec<MenuEntry>, at: gpui::Point<Pixels>) -> Self {
        Self {
            key,
            entries,
            at,
            corner: gpui::Anchor::TopLeft,
            list: None,
            highlighted: None,
            open_submenu: None,
            sub_highlighted: None,
        }
    }

    /// A combo box's list over the box at `bounds`, its `current` row bold and highlighted.
    pub fn combo_list(
        key: &'static str,
        items: impl IntoIterator<Item = String>,
        bounds: gpui::Bounds<Pixels>,
        current: Option<usize>,
    ) -> Self {
        let entries = items
            .into_iter()
            .enumerate()
            .map(|(i, t)| MenuItem::new(i.to_string(), t).entry())
            .collect();
        let mut menu = Self::new(key, entries, bounds.origin);
        menu.highlighted = current;
        menu.list = Some(ComboList {
            width: f32::from(bounds.size.width),
            current,
        });
        menu
    }

    /// Places the menu's `corner` at its point, as Qt's `popup(x - width, …)` right-aligns one.
    pub fn hung_from(mut self, corner: gpui::Anchor) -> Self {
        self.corner = corner;
        self
    }

    fn selectable(entries: &[MenuEntry], i: usize) -> bool {
        match entries.get(i) {
            Some(MenuEntry::Item(item)) => item.enabled,
            Some(MenuEntry::Submenu { enabled, .. }) => *enabled,
            _ => false,
        }
    }

    fn step(entries: &[MenuEntry], from: Option<usize>, down: bool) -> Option<usize> {
        let n = entries.len();
        if n == 0 {
            return None;
        }
        let mut i = from.unwrap_or(if down { n - 1 } else { 0 });
        for _ in 0..n {
            i = if down { (i + 1) % n } else { (i + n - 1) % n };
            if Self::selectable(entries, i) {
                return Some(i);
            }
        }
        None
    }

    pub fn submenu_entries(&self) -> Option<&[MenuEntry]> {
        match self.entries.get(self.open_submenu?) {
            Some(MenuEntry::Submenu { entries, .. }) => Some(entries),
            _ => None,
        }
    }

    pub fn hover(&mut self, i: usize) {
        self.highlighted = Some(i);
        if matches!(
            self.entries.get(i),
            Some(MenuEntry::Submenu { enabled: true, .. })
        ) {
            if self.open_submenu != Some(i) {
                self.open_submenu = Some(i);
                self.sub_highlighted = None;
            }
        } else {
            self.open_submenu = None;
            self.sub_highlighted = None;
        }
    }

    pub fn handle_key(&mut self, ks: &Keystroke) -> MenuKey {
        let in_sub = self.open_submenu.is_some() && self.sub_highlighted.is_some();
        match ks.key.as_str() {
            "escape" => {
                if in_sub {
                    self.sub_highlighted = None;
                    self.open_submenu = None;
                    return MenuKey::Handled;
                }
                MenuKey::Close
            }
            "down" | "up" => {
                let down = ks.key == "down";
                if in_sub {
                    let entries = self.submenu_entries().unwrap_or(&[]).to_vec();
                    self.sub_highlighted = Self::step(&entries, self.sub_highlighted, down);
                } else {
                    self.highlighted = Self::step(&self.entries, self.highlighted, down);
                    self.open_submenu = None;
                }
                MenuKey::Handled
            }
            "right" => {
                if let Some(i) = self.highlighted
                    && matches!(
                        self.entries.get(i),
                        Some(MenuEntry::Submenu { enabled: true, .. })
                    )
                {
                    self.open_submenu = Some(i);
                    let entries = self.submenu_entries().unwrap_or(&[]).to_vec();
                    self.sub_highlighted = Self::step(&entries, None, true);
                }
                MenuKey::Handled
            }
            "left" => {
                self.open_submenu = None;
                self.sub_highlighted = None;
                MenuKey::Handled
            }
            "enter" | "space" => {
                if in_sub {
                    if let Some(MenuEntry::Item(item)) = self
                        .submenu_entries()
                        .and_then(|e| e.get(self.sub_highlighted.unwrap_or(usize::MAX)))
                        && item.enabled
                    {
                        return MenuKey::Pick(item.id.clone());
                    }
                    return MenuKey::Handled;
                }
                match self.highlighted.and_then(|i| self.entries.get(i)) {
                    Some(MenuEntry::Item(item)) if item.enabled => MenuKey::Pick(item.id.clone()),
                    Some(MenuEntry::Submenu { enabled: true, .. }) => {
                        self.open_submenu = self.highlighted;
                        let entries = self.submenu_entries().unwrap_or(&[]).to_vec();
                        self.sub_highlighted = Self::step(&entries, None, true);
                        MenuKey::Handled
                    }
                    _ => MenuKey::Handled,
                }
            }
            _ => MenuKey::Handled,
        }
    }
}

pub const MENU_ROW_HEIGHT: f32 = 30.0;
pub const MENU_MIN_WIDTH: f32 = 202.0;
const MENU_SEPARATOR_HEIGHT: f32 = 3.0;

fn rows_height(entries: &[MenuEntry], cx: &App) -> f32 {
    let heading = f32::from(UiFont::current(cx).role_line_height(TypeRole::NOTE_BOLD)) + 6.0;
    entries
        .iter()
        .map(|e| match e {
            MenuEntry::Separator => MENU_SEPARATOR_HEIGHT,
            MenuEntry::Heading(_) => heading,
            _ => MENU_ROW_HEIGHT,
        })
        .sum()
}

/// An open [`Menu`] at its window point, with its open submenu beside the row that opened it.
/// `slot` finds the menu in the view; a pick clears it before `on_pick` runs.
pub fn menu_popup<V: 'static>(
    menu: &Menu,
    pal: &Pal,
    window: &Window,
    cx: &mut gpui::Context<V>,
    slot: fn(&mut V) -> &mut Option<Menu>,
    on_pick: impl Fn(&mut V, &str, &mut Window, &mut gpui::Context<V>) + 'static,
) -> AnyElement {
    let weak = cx.entity().downgrade();
    let on_pick = std::rc::Rc::new(on_pick);
    let pick = {
        let weak = weak.clone();
        let on_pick = on_pick.clone();
        move |id: &str, window: &mut Window, cx: &mut App| {
            let id = id.to_owned();
            let on_pick = on_pick.clone();
            let _ = weak.update(cx, |v, cx| {
                *slot(v) = None;
                on_pick(v, &id, window, cx);
                cx.notify();
            });
        }
    };
    let hover = {
        let weak = weak.clone();
        move |i: usize, _: &mut Window, cx: &mut App| {
            let _ = weak.update(cx, |v, cx| {
                if let Some(m) = slot(v).as_mut()
                    && (m.highlighted != Some(i) || m.sub_highlighted.is_some())
                {
                    m.hover(i);
                    cx.notify();
                }
            });
        }
    };
    if let Some(list) = menu.list {
        let close = weak.clone();
        return gpui::deferred(
            gpui::anchored()
                .position(menu.at)
                .snap_to_window_with_margin(px(6.0))
                .child(
                    render_combo_rows(&menu.entries, list, menu.highlighted, pal, pick, hover)
                        .occlude()
                        .child(hikari_shell::covers_web_views())
                        .on_mouse_down_out(move |_, _, cx| {
                            let _ = close.update(cx, |v, cx| {
                                *slot(v) = None;
                                cx.notify();
                            });
                        }),
                ),
        )
        .with_priority(2)
        .into_any_element();
    }
    let main = render_menu_rows(
        &format!("menu-{}", menu.key),
        &menu.entries,
        menu.highlighted,
        menu.open_submenu,
        pal,
        window,
        cx,
        pick.clone(),
        hover,
    )
    .occlude()
    .child(hikari_shell::covers_web_views());
    let mut container = div().relative().child(main);
    if let (Some(at), Some(entries)) = (menu.open_submenu, menu.submenu_entries()) {
        let sub_hover = {
            let weak = weak.clone();
            move |i: usize, _: &mut Window, cx: &mut App| {
                let _ = weak.update(cx, |v, cx| {
                    if let Some(m) = slot(v).as_mut()
                        && m.sub_highlighted != Some(i)
                    {
                        m.sub_highlighted = Some(i);
                        cx.notify();
                    }
                });
            }
        };
        container = container.child(
            div()
                .absolute()
                .top(px(rows_height(&menu.entries[..at], cx)))
                .left(gpui::relative(1.0))
                .ml(px(-1.0))
                .child(
                    gpui::deferred(
                        gpui::anchored().snap_to_window_with_margin(px(4.0)).child(
                            render_menu_rows(
                                &format!("menu-{}-sub", menu.key),
                                entries,
                                menu.sub_highlighted,
                                None,
                                pal,
                                window,
                                cx,
                                pick,
                                sub_hover,
                            )
                            .occlude()
                            .child(hikari_shell::covers_web_views()),
                        ),
                    )
                    .with_priority(3),
                ),
        );
    }
    let close = weak.clone();
    gpui::deferred(
        gpui::anchored()
            .anchor(menu.corner)
            .position(menu.at)
            .snap_to_window_with_margin(px(4.0))
            .child(container.on_mouse_down_out(move |_, _, cx| {
                let _ = close.update(cx, |v, cx| {
                    *slot(v) = None;
                    cx.notify();
                });
            })),
    )
    .with_priority(2)
    .into_any_element()
}

/// Text with `code` spans set in monospace on `fill`, as Qt's `CodeSpans.richText` shows them.
pub fn code_spans(text: &str, colour: Rgba, fill: Rgba, cx: &App) -> AnyElement {
    let ui = UiFont::current(cx);
    let base = gpui::font(ui.family);
    let mono = gpui::font(ui.mono_family);
    let mut out = String::new();
    let mut runs: Vec<gpui::TextRun> = Vec::new();
    let mut push = |s: &str, font: &gpui::Font, bg: Option<Rgba>| {
        if s.is_empty() {
            return;
        }
        out.push_str(s);
        runs.push(gpui::TextRun {
            len: s.len(),
            font: font.clone(),
            color: hsla(colour),
            background_color: bg.map(hsla),
            underline: None,
            strikethrough: None,
        });
    };
    let mut rest = text;
    loop {
        let span = rest
            .find('`')
            .and_then(|a| rest[a + 1..].find('`').map(|b| (a, a + 1 + b)));
        let Some((a, b)) = span else {
            push(rest, &base, None);
            break;
        };
        push(&rest[..a], &base, None);
        push("\u{202f}", &base, Some(fill));
        push(&rest[a + 1..b], &mono, Some(fill));
        push("\u{202f}", &base, Some(fill));
        rest = &rest[b + 1..];
    }
    div()
        .w_full()
        .child(gpui::StyledText::new(out).with_runs(runs))
        .into_any_element()
}

/// A key drawn as a keycap (`Keycap.qml`).
pub fn keycap(text: &str, pal: &Pal, cx: &App) -> Div {
    let size = f32::from(UiFont::current(cx).role_size(KEYCAP));
    div()
        .relative()
        .min_w(px(size + 7.0))
        .px(px(4.0))
        .pt(px(1.0))
        .pb(px(2.0))
        .flex()
        .justify_center()
        .rounded(px(3.0))
        .bg(pal.raised)
        .border_1()
        .border_color(pal.control)
        .type_role(KEYCAP, cx)
        .line_height(px(size + 4.0))
        .text_color(pal.text)
        .child(SharedString::from(text.to_owned()))
        .child(
            div()
                .absolute()
                .left_0()
                .right_0()
                .bottom_0()
                .h(px(2.0))
                .rounded(px(1.0))
                .bg(pal.control),
        )
}

/// Paints one level of a menu. `on_pick` runs for an enabled item; `on_hover` reports the row
/// under the pointer so a submenu can open.
#[allow(clippy::too_many_arguments)]
pub fn render_menu_rows(
    id_prefix: &str,
    entries: &[MenuEntry],
    highlighted: Option<usize>,
    open_submenu: Option<usize>,
    pal: &Pal,
    window: &Window,
    cx: &App,
    on_pick: impl Fn(&str, &mut Window, &mut App) + Clone + 'static,
    on_hover: impl Fn(usize, &mut Window, &mut App) + Clone + 'static,
) -> Div {
    let mut col = popup_frame(pal)
        .bg(pal.panel)
        .shadow(if pal.high_contrast {
            Vec::new()
        } else {
            vec![gpui::BoxShadow {
                color: gpui::hsla(0.0, 0.0, 0.0, 0.2),
                offset: gpui::point(px(1.0), px(1.0)),
                blur_radius: px(0.0),
                spread_radius: px(0.0),
                inset: false,
            }]
        })
        .min_w(px(MENU_MIN_WIDTH))
        .flex()
        .flex_col();
    for (i, entry) in entries.iter().enumerate() {
        match entry {
            MenuEntry::Separator => {
                col = col.child(
                    div()
                        .h(px(1.0))
                        .my(px(1.0))
                        .mx(px(5.0))
                        .bg(gpui::hsla(0.0, 0.0, 0.0, 0.24)),
                );
            }
            MenuEntry::Heading(text) => {
                col = col.child(
                    div()
                        .px(px(12.0))
                        .pt(px(4.0))
                        .pb(px(2.0))
                        .type_role(TypeRole::NOTE_BOLD, cx)
                        .text_color(pal.muted)
                        .whitespace_nowrap()
                        .child(SharedString::from(text.clone())),
                );
            }
            MenuEntry::Item(item) => {
                let lit = item.enabled && highlighted == Some(i);
                let fg = if !item.enabled {
                    pal.disabled
                } else if lit {
                    pal.on_accent
                } else if item.danger {
                    pal.danger
                } else {
                    pal.text
                };
                let mut row = menu_row(format!("{id_prefix}-{i}"), lit, item.enabled, pal)
                    .child(menu_lead(
                        item.icon,
                        item.checkable.then_some(item.checked),
                        item.enabled,
                        lit,
                        pal,
                        window,
                        cx,
                    ))
                    .child(
                        div()
                            .flex_1()
                            .text_color(fg)
                            .whitespace_nowrap()
                            .child(SharedString::from(item.text.clone())),
                    );
                if !item.keys.is_empty() {
                    row = row.child(
                        div()
                            .pl(px(24.0))
                            .pr(px(5.0))
                            .text_color(if lit { pal.on_accent } else { pal.muted })
                            .whitespace_nowrap()
                            .child(SharedString::from(item.keys.clone())),
                    );
                }
                let hover = on_hover.clone();
                row = row.on_mouse_move(move |_, window, cx| hover(i, window, cx));
                if item.enabled {
                    let pick = on_pick.clone();
                    let id = item.id.clone();
                    row = row.on_mouse_down(gpui::MouseButton::Left, move |_, window, cx| {
                        cx.stop_propagation();
                        pick(&id, window, cx);
                    });
                }
                col = col.child(row);
            }
            MenuEntry::Submenu {
                icon,
                text,
                enabled,
                ..
            } => {
                let lit = *enabled && (highlighted == Some(i) || open_submenu == Some(i));
                let fg = if !*enabled {
                    pal.disabled
                } else if lit {
                    pal.on_accent
                } else {
                    pal.text
                };
                let mut row = menu_row(format!("{id_prefix}-{i}"), lit, *enabled, pal)
                    .child(menu_lead(*icon, None, *enabled, lit, pal, window, cx))
                    .child(
                        div()
                            .flex_1()
                            .text_color(fg)
                            .whitespace_nowrap()
                            .child(SharedString::from(text.clone())),
                    )
                    .child(menu_arrow(fg));
                let hover = on_hover.clone();
                row = row.on_mouse_move(move |_, window, cx| hover(i, window, cx));
                if *enabled {
                    let hover = on_hover.clone();
                    row = row.on_mouse_down(gpui::MouseButton::Left, move |_, window, cx| {
                        cx.stop_propagation();
                        hover(i, window, cx);
                    });
                }
                col = col.child(row);
            }
        }
    }
    col
}

fn render_combo_rows(
    entries: &[MenuEntry],
    list: ComboList,
    highlighted: Option<usize>,
    pal: &Pal,
    on_pick: impl Fn(&str, &mut Window, &mut App) + Clone + 'static,
    on_hover: impl Fn(usize, &mut Window, &mut App) + Clone + 'static,
) -> Div {
    let mut col = div()
        .w(px(list.width))
        .flex()
        .flex_col()
        .bg(pal.panel)
        .border_1()
        .border_color(pal.line)
        .rounded(px(POPUP_RADIUS))
        .when(!pal.high_contrast, |d| {
            d.shadow(vec![gpui::BoxShadow {
                color: gpui::hsla(0.0, 0.0, 0.0, 0.2),
                offset: gpui::point(px(1.0), px(1.0)),
                blur_radius: px(0.0),
                spread_radius: px(0.0),
                inset: false,
            }])
        })
        .overflow_hidden()
        .text_color(pal.text);
    for (i, entry) in entries.iter().enumerate() {
        let MenuEntry::Item(item) = entry else {
            continue;
        };
        let pick = on_pick.clone();
        let hover = on_hover.clone();
        let id = item.id.clone();
        col = col.child(
            div()
                .id(SharedString::from(format!("combo-row-{i}")))
                .h(px(24.0))
                .px(px(10.0))
                .flex()
                .items_center()
                .cursor_pointer()
                .when(highlighted == Some(i), |d| d.bg(pal.select))
                .when(list.current == Some(i), |d| {
                    d.font_weight(FontWeight::SEMIBOLD)
                })
                .child(
                    div()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .child(SharedString::from(item.text.clone())),
                )
                .on_mouse_move(move |_, window, cx| hover(i, window, cx))
                .on_mouse_down(gpui::MouseButton::Left, move |_, window, cx| {
                    cx.stop_propagation();
                    pick(&id, window, cx);
                }),
        );
    }
    col
}

fn menu_row(id: String, lit: bool, enabled: bool, pal: &Pal) -> Stateful<Div> {
    let mut row = div()
        .id(SharedString::from(id))
        .h(px(MENU_ROW_HEIGHT))
        .pl(px(6.0))
        .flex()
        .flex_row()
        .items_center();
    if lit {
        row = row.bg(pal.accent);
    }
    if enabled {
        row = row.cursor_pointer();
    }
    row
}

/// The check gutter and icon room every Qt menu row keeps, so labels line up.
fn menu_lead(
    role: Option<&'static str>,
    checked: Option<bool>,
    enabled: bool,
    lit: bool,
    pal: &Pal,
    window: &Window,
    cx: &App,
) -> AnyElement {
    let mut check = div().size(px(14.0)).flex_shrink_0();
    if let Some(checked) = checked {
        let on = checked && enabled;
        check = check
            .rounded(px(3.0))
            .border_1()
            .bg(if on { pal.accent } else { pal.field })
            .border_color(if !enabled {
                pal.disabled
            } else if on && lit {
                pal.on_accent
            } else if on {
                pal.accent
            } else {
                pal.control
            });
        if checked {
            let mark = hsla(if enabled { pal.on_accent } else { pal.disabled });
            check = check.child(
                gpui::canvas(
                    |_, _, _| {},
                    move |bounds, _, window, _| {
                        let o = bounds.origin;
                        let mut path = gpui::PathBuilder::stroke(px(1.6));
                        path.move_to(o + gpui::point(px(2.5), px(7.0)));
                        path.line_to(o + gpui::point(px(5.4), px(9.9)));
                        path.line_to(o + gpui::point(px(11.0), px(3.6)));
                        if let Ok(path) = path.build() {
                            window.paint_path(path, mark);
                        }
                    },
                )
                .size_full(),
            );
        }
    }
    let room = div()
        .ml(px(6.0))
        .mr(px(6.0))
        .size(px(16.0))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center();
    let room = match role {
        Some(role) => {
            let (c, a) = if !enabled {
                (pal.disabled, pal.disabled)
            } else if lit {
                (pal.on_accent, pal.on_accent)
            } else {
                (pal.text, pal.accent)
            };
            room.child(icon(role, 16.0, c, a, window, cx))
        }
        None => room,
    };
    div()
        .flex()
        .flex_row()
        .items_center()
        .flex_shrink_0()
        .child(check)
        .child(room)
        .into_any_element()
}

/// Fusion's submenu arrow: a filled 3 × 6 triangle, 15 px in from the menu's right edge.
fn menu_arrow(colour: Rgba) -> AnyElement {
    let colour = hsla(colour);
    div()
        .w(px(3.0))
        .h(px(6.0))
        .ml(px(14.0))
        .mr(px(14.0))
        .flex_shrink_0()
        .child(
            gpui::canvas(
                |_, _, _| {},
                move |bounds, _, window, _| {
                    let o = bounds.origin;
                    let mut path = gpui::PathBuilder::fill();
                    path.move_to(o);
                    path.line_to(o + gpui::point(px(3.0), px(3.0)));
                    path.line_to(o + gpui::point(px(0.0), px(6.0)));
                    path.close();
                    if let Ok(path) = path.build() {
                        window.paint_path(path, colour);
                    }
                },
            )
            .size_full(),
        )
        .into_any_element()
}
