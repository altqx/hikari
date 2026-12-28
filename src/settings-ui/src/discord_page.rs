use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyElement, App, AppContext as _, Context, Div, Entity, FontWeight, Global, Image, ImageFormat,
    IntoElement, ParentElement as _, Pixels, SharedString, Styled as _, Subscription, Window,
    canvas, div, img, prelude::FluentBuilder as _, px,
};
use gpui_component::input::{InputEvent, InputState};
use hikari_i18n::FluentArgs;
use hikari_settings::{SettingValue, WindowId};
use hikari_shell::controls::{
    Button, CheckBox, ComboBox, ControlColours, FieldInput, SpinBox, SpinBoxEvent, TextField,
    icon_element, label_height, rgba,
};
use hikari_shell::{LayoutDirection, LocaleDirectionExt as _, SettingsChanged, program_direction};
use hikari_theme::Colour;

use crate::column::CONTENT_X;
use crate::panel::SettingsPanelView;
use crate::qt_page::{ROW_PAD_X, TEXT_FIELD_WIDTH};
use crate::sidebar::SIDEBAR_WIDTH_PX;

const ENABLED: &str = "privacy.discordPresence";
const MODE: &str = "privacy.discordMode";
const ACTIVITIES: &str = "privacy.discordActivities";
const MODE_ICON: &str = "privacy.discordModeIcon";
const PROJECT_NAME: &str = "privacy.discordProjectName";
const FILE_NAME: &str = "privacy.discordFileName";
const TEXT: &str = "privacy.discordText";
const DETAILS: &str = "privacy.discordDetails";
const STATE: &str = "privacy.discordState";
const PLUGIN: &str = "privacy.discordPlugin";
const TIME: &str = "privacy.discordTime";
const IDLE_MINUTES: &str = "privacy.discordIdleMinutes";
const IDLE: &str = "privacy.discordIdle";
const IDLE_BACKGROUND: &str = "privacy.discordIdleBackground";
const GET_BUTTON: &str = "privacy.discordGetButton";
const LINK: &str = "privacy.discordLink";
const LINK_LABEL: &str = "privacy.discordLinkLabel";
const LINK_URL: &str = "privacy.discordLinkUrl";

const PLACEHOLDERS: [&str; 7] = [
    "mode", "file", "project", "show", "episode", "title", "plugin",
];
const LINE_LIMIT: usize = 128;
const LINE_WIDTH: f32 = 420.0;
const COUNT_WIDTH: f32 = 120.0;
const INDENT: f32 = 24.0;
const ACTIVITY_CHECK: (f32, f32) = (27.0, 4.0);
const BADGE_INK: Colour = Colour::from_rgb(0x1E, 0x2A, 0x6B);
const PREVIEW_WIDTH: f32 = 300.0;
const COLUMN_GAP: f32 = 24.0;
const WIDE_FROM: f32 = 760.0;
const APP_ICON: &[u8] =
    include_bytes!("../../../packaging/linux/icons/hicolor/128x128/apps/hikarisub.png");

/// What the user's Discord status shows now.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DiscordPreview {
    pub details: String,
    pub state: String,
    pub elapsed: bool,
    /// The small image's key, such as `editing`; empty without one.
    pub mode: String,
    pub buttons: Vec<String>,
}

/// Lists plugins by id and name.
pub type RunningPlugins = Rc<dyn Fn(&App) -> Vec<(String, SharedString)>>;

/// What the Discord section asks the app for.
pub struct DiscordSettingsHost {
    pub preview: Rc<dyn Fn(&App) -> DiscordPreview>,
    /// The id and name of each running plugin that may set status text.
    pub plugins: RunningPlugins,
}

impl Global for DiscordSettingsHost {}

struct Mode {
    key: &'static str,
    icon: &'static str,
    colour: Colour,
    name: &'static str,
    when: &'static str,
    layout: bool,
}

const fn mode(
    key: &'static str,
    icon: &'static str,
    (r, g, b): (u8, u8, u8),
    name: &'static str,
    when: &'static str,
    layout: bool,
) -> Mode {
    Mode {
        key,
        icon,
        colour: Colour::from_rgb(r, g, b),
        name,
        when,
        layout,
    }
}

const MODES: [Mode; 12] = [
    mode(
        "editing",
        "editor",
        (0x8F, 0xD3, 0xFF),
        "workspace-editing",
        "discord-in-the-editing-layout-or",
        true,
    ),
    mode(
        "timing",
        "audio-line-mode",
        (0x7E, 0xE0, 0xC3),
        "workspace-timing",
        "discord-in-the-timing-layout-and",
        true,
    ),
    mode(
        "translation",
        "translation-mode",
        (0xB9, 0xA6, 0xFF),
        "workspace-translation",
        "discord-in-the-translation-layout",
        true,
    ),
    mode(
        "typesetting",
        "tool-position",
        (0xFB, 0xD4, 0x6D),
        "workspace-typesetting",
        "discord-in-the-typesetting-layout-and",
        true,
    ),
    mode(
        "karaoke",
        "karaoke",
        (0xFF, 0xA8, 0xA0),
        "workspace-karaoke",
        "discord-in-the-karaoke-layout",
        true,
    ),
    mode(
        "watching",
        "media-play",
        (0xC9, 0xE7, 0xA4),
        "discord-watching",
        "discord-while-simple-mode-is-open",
        false,
    ),
    mode(
        "effects",
        "node-editor",
        (0xA6, 0xE3, 0xE9),
        "discord-effects",
        "discord-while-the-node-effects-mode",
        false,
    ),
    mode(
        "styling",
        "styles",
        (0xFF, 0xD1, 0xA8),
        "discord-styling",
        "discord-while-the-style-manager-is",
        false,
    ),
    mode(
        "spelling",
        "spellchecker",
        (0xE6, 0xD6, 0xB8),
        "discord-spell-checking",
        "discord-while-the-spellchecker-panel-is",
        false,
    ),
    mode(
        "reviewing",
        "qc-notes",
        (0xFF, 0xC6, 0xE0),
        "discord-reviewing",
        "discord-while-qc-notes-has-focus",
        false,
    ),
    mode(
        "exporting",
        "export",
        (0xC5, 0xCA, 0xE9),
        "discord-exporting",
        "discord-while-an-export-collect-fonts",
        false,
    ),
    mode(
        "agent",
        "ai-assistant",
        (0xF6, 0xB8, 0xF0),
        "discord-with-the-ai-agent",
        "discord-while-an-agent-turn-runs",
        false,
    ),
];

/// The controls of the Discord section that live longer than one frame.
pub(crate) struct DiscordViews {
    details: Entity<InputState>,
    state: Entity<InputState>,
    link_label: Entity<InputState>,
    link_url: Entity<InputState>,
    minutes: Entity<SpinBox>,
    last_line: Option<Entity<InputState>>,
    icon: Arc<Image>,
    rows: Rc<Cell<Extent>>,
    preview: Rc<Cell<Extent>>,
    _subscriptions: Vec<Subscription>,
}

#[derive(Clone, Copy, Default)]
struct Extent {
    top: Pixels,
    height: Pixels,
}

fn link_ok(url: &str) -> bool {
    let Some((host, rest)) = url
        .strip_prefix("https://")
        .filter(|rest| !rest.contains(char::is_whitespace))
        .map(|rest| rest.split_at(rest.find('/').unwrap_or(rest.len())))
    else {
        return false;
    };
    host.char_indices()
        .any(|(at, c)| c == '.' && at > 0 && (at + 1 < host.len() || !rest.is_empty()))
}

fn at_most(limit: usize) -> impl Fn(&str) -> FieldInput {
    move |text| {
        if text.chars().count() > limit {
            FieldInput::Invalid
        } else {
            FieldInput::Acceptable
        }
    }
}

/// How far the preview moves down its column to stay in view while the rows scroll past.
fn preview_shift(view_top: Pixels, rows: Extent, preview: Extent) -> Pixels {
    (view_top - rows.top)
        .min(rows.height - preview.height)
        .max(px(0.0))
}

fn measured(element: Div, extent: &Rc<Cell<Extent>>, scrolled: Pixels) -> Div {
    let extent = Rc::clone(extent);
    element.relative().child(
        canvas(
            move |bounds, _, _| {
                extent.set(Extent {
                    top: bounds.top() - scrolled,
                    height: bounds.size.height,
                });
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full(),
    )
}

fn indented(el: Div, cx: &App) -> Div {
    match program_direction(cx) {
        LayoutDirection::Ltr => el.pl(px(INDENT)),
        LayoutDirection::Rtl => el.pr(px(INDENT)),
    }
}

fn row(cx: &App) -> Div {
    div()
        .flex()
        .flex_row_for(program_direction(cx))
        .items_center()
        .gap(px(8.0))
}

fn column(gap: f32) -> Div {
    div().flex().flex_col().gap(px(gap))
}

impl SettingsPanelView {
    fn is_on(&self, id: &str, cx: &App) -> bool {
        self.settings.read(cx).boolean(id, WindowId::YOURS)
    }

    fn caption(&self, id: &str, window: &Window, cx: &App) -> Div {
        div()
            .line_height(px(label_height(window, cx)))
            .text_color(rgba(ControlColours::active(cx).text))
            .child(self.tr(id, cx))
    }

    fn note(&self, text: SharedString, window: &Window, cx: &App) -> Div {
        div()
            .line_height(px(label_height(window, cx)))
            .text_align_for(program_direction(cx))
            .text_color(rgba(ControlColours::active(cx).muted))
            .child(text)
    }

    fn sub_section(&self, title: &str, rows: Div, window: &Window, cx: &App) -> Div {
        let c = ControlColours::active(cx);
        column(10.0)
            .child(div().h(px(1.0)).my(px(6.0)).bg(rgba(c.line)))
            .child(
                self.caption(title, window, cx)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_align_for(program_direction(cx)),
            )
            .child(rows)
    }

    fn check(&self, id: &'static str, label: &str, cx: &mut Context<Self>) -> CheckBox {
        let panel = cx.entity().downgrade();
        CheckBox::new(format!("setting-{id}"), self.tr(label, cx))
            .inset(1.0, 9.0)
            .checked(self.is_on(id, cx))
            .on_toggle(move |on, _, cx| {
                let _ = panel.update(cx, |this, cx| this.put(id, SettingValue::Bool(on), cx));
            })
    }

    fn choice(
        &self,
        id: &'static str,
        name: &str,
        options: Vec<(String, SharedString)>,
        cx: &mut Context<Self>,
    ) -> Div {
        let stored = self.stored_text(id, cx);
        let current = options.iter().position(|(value, _)| *value == stored);
        let (values, texts): (Vec<_>, Vec<_>) = options.into_iter().unzip();
        let panel = cx.entity().downgrade();
        div().w(px(TEXT_FIELD_WIDTH)).flex().flex_col().child(
            ComboBox::new(format!("setting-{id}"), texts, current.or(Some(0)))
                .aria_label(self.tr(name, cx))
                .disabled(!self.is_on(ENABLED, cx))
                .on_select(move |index, _, cx| {
                    let value = values[index].clone();
                    let _ =
                        panel.update(cx, |this, cx| this.put(id, SettingValue::Text(value), cx));
                }),
        )
    }

    fn named_choice(
        &self,
        id: &'static str,
        name: &str,
        options: &[(&str, &str)],
        cx: &mut Context<Self>,
    ) -> Div {
        let options = options
            .iter()
            .map(|(value, text)| ((*value).to_owned(), self.tr(text, cx)))
            .collect();
        self.choice(id, name, options, cx)
    }

    pub(crate) fn discord_section(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.build_discord_views(window, cx);
        let width = f32::from(window.viewport_size().width)
            - SIDEBAR_WIDTH_PX
            - 2.0 * CONTENT_X
            - 2.0 * ROW_PAD_X
            - 2.0;
        let wide = width >= WIDE_FROM;
        let (rows_at, preview_at) = {
            let views = self.discord.as_ref().expect("the views were just built");
            (Rc::clone(&views.rows), Rc::clone(&views.preview))
        };
        let scrolled = self.column.handle.offset().y;
        let shift = if wide {
            let view_top = self.column.handle.bounds().top() - scrolled;
            preview_shift(view_top, rows_at.get(), preview_at.get())
        } else {
            px(0.0)
        };
        let preview = measured(self.discord_preview(window, cx), &preview_at, scrolled)
            .w(px(PREVIEW_WIDTH))
            .flex_shrink_0();
        let rows = measured(self.discord_rows(window, cx), &rows_at, scrolled);
        let body = if wide {
            div()
                .flex()
                .flex_row_for(program_direction(cx))
                .items_start()
                .gap(px(COLUMN_GAP))
                .child(rows.flex_1().min_w_0())
                .child(preview.top(shift))
        } else {
            column(12.0).child(preview).child(rows)
        };
        body.p(px(ROW_PAD_X)).into_any_element()
    }

    fn discord_rows(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        column(10.0)
            .child(self.check(ENABLED, "options-show-what-i-am-doing", cx))
            .child(self.note(
                self.tr("options-your-discord-status-shows-what", cx),
                window,
                cx,
            ))
            .child(self.discord_shows(window, cx))
            .child(self.discord_text(window, cx))
            .child(self.discord_time(window, cx))
            .child(self.discord_idle(window, cx))
            .child(self.discord_buttons(window, cx))
    }

    fn discord_shows(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let off = !self.is_on(ENABLED, cx);
        let mut modes = column(6.0).child(self.note(
            self.tr("options-the-mode-follows-your-layout", cx),
            window,
            cx,
        ));
        let ticked = self.stored_list(ACTIVITIES, cx);
        for mode in &MODES {
            modes = modes.child(self.discord_mode(mode, &ticked, window, cx));
        }
        let modes = modes.child(self.note(
            self.tr("options-unticked-activities-show-the-layout", cx),
            window,
            cx,
        ));
        let rows = column(8.0)
            .child(self.check(MODE, "options-the-mode", cx).disabled(off))
            .when(self.is_on(MODE, cx), |el| el.child(indented(modes, cx)))
            .child(
                self.check(MODE_ICON, "options-the-mode-s-icon", cx)
                    .disabled(off),
            )
            .child(
                self.check(PROJECT_NAME, "options-the-project-s-name", cx)
                    .disabled(off),
            )
            .child(
                self.check(FILE_NAME, "options-the-file-name", cx)
                    .disabled(off),
            );
        self.sub_section("options-what-shows", rows, window, cx)
    }

    fn discord_mode(
        &self,
        mode: &'static Mode,
        ticked: &[String],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let panel = cx.entity().downgrade();
        let check = CheckBox::new(format!("discord-activity-{}", mode.key), "")
            .aria_label(self.tr(mode.name, cx))
            .inset(ACTIVITY_CHECK.1, 0.0)
            .disabled(mode.layout || !self.is_on(ENABLED, cx))
            .checked(mode.layout || ticked.iter().any(|key| key == mode.key))
            .on_toggle(move |on, _, cx| {
                let _ = panel.update(cx, |this, cx| {
                    let mut keys = this.stored_list(ACTIVITIES, cx);
                    keys.retain(|key| key != mode.key);
                    if on {
                        keys.push(mode.key.to_owned());
                    }
                    this.put(ACTIVITIES, SettingValue::List(keys), cx);
                });
            });
        row(cx)
            .child(div().w(px(ACTIVITY_CHECK.0)).flex_shrink_0().child(check))
            .child(mode_badge(mode, 20.0, 12.0, window, cx))
            .child(self.caption(mode.name, window, cx).flex_shrink_0())
            .child(
                self.note(self.tr(mode.when, cx), window, cx)
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap(),
            )
    }

    /// The name of the switch that keeps `{placeholder}` empty now.
    fn emptied_by(&self, placeholder: &str, cx: &App) -> Option<SharedString> {
        let (switch, name) = match placeholder {
            "mode" => (MODE, "options-the-mode"),
            "file" | "episode" => (FILE_NAME, "options-the-file-name"),
            "project" => (PROJECT_NAME, "options-the-project-s-name"),
            _ => return None,
        };
        (!self.is_on(switch, cx)).then(|| self.tr(name, cx))
    }

    fn discord_line(
        &self,
        id: &'static str,
        name: &str,
        state: &Entity<InputState>,
        window: &Window,
        cx: &App,
    ) -> Div {
        let c = ControlColours::active(cx);
        let text = self.stored_text(id, cx);
        let length = text.chars().count();
        let mut args = FluentArgs::new();
        args.set("arg1", length.to_string());
        let counter = self.i18n.read(cx).format("options-128", &args);
        let notes = PLACEHOLDERS
            .iter()
            .filter(|name| text.contains(&format!("{{{name}}}")))
            .filter_map(|name| {
                let mut args = FluentArgs::new();
                args.set("arg1", *name);
                args.set("arg2", self.emptied_by(name, cx)?.to_string());
                let note = self
                    .i18n
                    .read(cx)
                    .format("options-stays-empty-while-is-off", &args);
                Some(self.note(note.into(), window, cx))
            })
            .collect::<Vec<_>>();
        column(4.0)
            .child(
                self.caption(name, window, cx)
                    .text_align_for(program_direction(cx)),
            )
            .child(
                row(cx)
                    .child(
                        div().w(px(LINE_WIDTH)).child(
                            TextField::new(format!("setting-{id}"), state)
                                .aria_label(self.tr(name, cx))
                                .disabled(!self.is_on(ENABLED, cx))
                                .filter(at_most(512)),
                        ),
                    )
                    .child(self.note(counter.into(), window, cx).text_color(rgba(
                        if length > LINE_LIMIT {
                            c.danger
                        } else {
                            c.muted
                        },
                    ))),
            )
            .children(notes)
    }

    fn discord_text(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let views = self.discord.as_ref().expect("the views were built");
        let (details, state) = (views.details.clone(), views.state.clone());
        let can_insert = self.is_on(ENABLED, cx) && views.last_line.is_some();
        let own = (self.stored_text(TEXT, cx) == "own").then(|| {
            let mut inserts = row(cx)
                .flex_wrap()
                .items_start()
                .gap(px(6.0))
                .child(self.note(self.tr("options-insert", cx), window, cx));
            for name in PLACEHOLDERS {
                let text = format!("{{{name}}}");
                let inserted = text.clone();
                inserts = inserts.child(
                    Button::new(format!("discord-insert-{name}"), text)
                        .struck(self.emptied_by(name, cx).is_some())
                        .disabled(!can_insert)
                        .no_focus()
                        .on_click(cx.listener(move |this, _, window, cx| {
                            let views = this.discord.as_ref();
                            if let Some(line) = views.and_then(|v| v.last_line.clone()) {
                                line.update(cx, |line, cx| {
                                    line.insert(inserted.clone(), window, cx);
                                });
                            }
                        })),
                );
            }
            column(8.0)
                .child(self.discord_line(
                    DETAILS,
                    "options-details-first-line",
                    &details,
                    window,
                    cx,
                ))
                .child(self.discord_line(STATE, "options-state-second-line", &state, window, cx))
                .child(inserts)
        });
        let mut plugins = vec![(String::new(), self.tr("options-none", cx))];
        if let Some(host) = cx.try_global::<DiscordSettingsHost>() {
            plugins.extend(Rc::clone(&host.plugins)(cx));
        }
        let rows = column(8.0)
            .child(self.named_choice(
                TEXT,
                "options-text-d7c1da12",
                &[("standard", "options-standard"), ("own", "options-my-own")],
                cx,
            ))
            .children(own)
            .child(
                row(cx)
                    .child(
                        self.caption("options-text-from-plugin", window, cx)
                            .w(px(160.0)),
                    )
                    .child(self.choice(PLUGIN, "options-text-from-plugin", plugins, cx)),
            )
            .child(self.note(self.tr("options-shows-only-where-you-put", cx), window, cx));
        self.sub_section("options-text-d7c1da12", rows, window, cx)
    }

    fn discord_time(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let rows = column(8.0).child(self.named_choice(
            TIME,
            "options-time-shown",
            &[
                ("started", "options-since-hikarisub-started"),
                ("file", "options-since-the-file-opened"),
                ("hidden", "options-hidden"),
            ],
            cx,
        ));
        self.sub_section("options-time", rows, window, cx)
    }

    fn discord_idle(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let off = !self.is_on(ENABLED, cx);
        let minutes = self
            .discord
            .as_ref()
            .expect("the views were built")
            .minutes
            .clone();
        let name = self.tr("options-minutes-without-input", cx);
        minutes.update(cx, |minutes, cx| {
            minutes.set_disabled(off, cx);
            minutes.set_aria_label(name, cx);
        });
        let rows = column(8.0)
            .child(
                row(cx)
                    .child(self.caption("options-after-no-input-for", window, cx))
                    .child(div().w(px(COUNT_WIDTH)).flex().flex_col().child(minutes))
                    .child(self.note(self.tr("options-min", cx), window, cx)),
            )
            .child(self.named_choice(
                IDLE,
                "options-when-idle",
                &[
                    ("idle", "options-show-idle"),
                    ("clear", "options-clear-the-status"),
                    ("keep", "options-keep-it"),
                ],
                cx,
            ))
            .child(
                self.check(IDLE_BACKGROUND, "options-do-the-same-while-hikarisub", cx)
                    .disabled(off),
            );
        self.sub_section("options-idle-and-away", rows, window, cx)
    }

    fn discord_buttons(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let c = ControlColours::active(cx);
        let off = !self.is_on(ENABLED, cx);
        let views = self.discord.as_ref().expect("the views were built");
        let (label, address) = (views.link_label.clone(), views.link_url.clone());
        let url = self.stored_text(LINK_URL, cx);
        let bad = !url.is_empty() && !link_ok(&url);
        let field = |field: TextField| div().h(px(24.0)).w(px(TEXT_FIELD_WIDTH)).child(field);
        let name = |id: &str| {
            div()
                .h(px(24.0))
                .flex()
                .items_center()
                .child(self.caption(id, window, cx))
        };
        let link = row(cx)
            .items_start()
            .child(
                column(6.0)
                    .flex_shrink_0()
                    .child(name("options-label"))
                    .child(name("options-address")),
            )
            .child(
                column(6.0)
                    .child(field(
                        TextField::new(format!("setting-{LINK_LABEL}"), &label)
                            .aria_label(self.tr("options-label", cx))
                            .disabled(off)
                            .filter(at_most(32)),
                    ))
                    .child(field(
                        TextField::new(format!("setting-{LINK_URL}"), &address)
                            .aria_label(self.tr("options-address", cx))
                            .disabled(off)
                            .error(bad),
                    ))
                    .when(bad, |el| {
                        el.child(
                            self.caption("options-needs-an-https-address", window, cx)
                                .text_color(rgba(c.danger)),
                        )
                    }),
            );
        let rows = column(8.0)
            .child(
                self.check(GET_BUTTON, "options-get-hikarisub", cx)
                    .disabled(off),
            )
            .child(
                self.check(LINK, "options-a-link-of-your-own", cx)
                    .disabled(off),
            )
            .when(self.is_on(LINK, cx), |el| el.child(indented(link, cx)));
        self.sub_section("options-buttons", rows, window, cx)
    }

    fn discord_preview(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let c = ControlColours::active(cx);
        let line = px(label_height(window, cx));
        let card = column(8.0)
            .p(px(11.0))
            .rounded(px(8.0))
            .bg(rgba(c.raised))
            .border_1()
            .border_color(rgba(c.line));
        let card = if self.is_on(ENABLED, cx) {
            let shown = cx
                .try_global::<DiscordSettingsHost>()
                .map(|host| Rc::clone(&host.preview))
                .map(|preview| preview(cx))
                .unwrap_or_default();
            let icon = Arc::clone(&self.discord.as_ref().expect("the views were built").icon);
            let badge = MODES
                .iter()
                .find(|mode| mode.key == shown.mode)
                .map(|mode| {
                    div()
                        .absolute()
                        .left(px(44.0))
                        .top(px(44.0))
                        .size(px(24.0))
                        .rounded(px(12.0))
                        .bg(rgba(c.raised))
                        .p(px(2.0))
                        .child(mode_badge(mode, 20.0, 14.0, window, cx))
                });
            let text = |text: SharedString| {
                div()
                    .line_height(line)
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .text_color(rgba(c.text))
                    .child(text)
            };
            let lines = column(2.0)
                .flex_1()
                .min_w_0()
                .child(text("HikariSub".into()).font_weight(FontWeight::BOLD))
                .children(
                    [shown.details, shown.state]
                        .into_iter()
                        .filter(|line| !line.is_empty())
                        .map(|line| text(line.into())),
                )
                .when(shown.elapsed, |el| {
                    el.child(self.note(self.tr("options-12-34-elapsed", cx), window, cx))
                });
            let buttons = shown.buttons.into_iter().map(|label| {
                div()
                    .h(px(32.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(4.0))
                    .bg(rgba(c.background))
                    .border_1()
                    .border_color(rgba(c.line))
                    .child(text(label.into()))
            });
            card.child(
                row(cx)
                    .gap(px(12.0))
                    .child(
                        div()
                            .relative()
                            .size(px(64.0))
                            .flex_shrink_0()
                            .child(img(icon).size_full())
                            .children(badge),
                    )
                    .child(lines),
            )
            .children(buttons)
        } else {
            card.child(self.note(
                self.tr("options-nothing-is-shown-in-discord", cx),
                window,
                cx,
            ))
        };
        column(8.0).child(card).child(self.note(
            self.tr("options-roughly-how-discord-shows-it", cx),
            window,
            cx,
        ))
    }

    fn build_discord_views(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.discord.is_some() {
            return;
        }
        let settings = self.settings.clone();
        let mut subscriptions = Vec::new();
        let mut line =
            |id: &'static str, placeholder: &'static str, cx: &mut Context<Self>| {
                let stored = self.stored_text(id, cx);
                let line = cx.new(|cx| {
                    InputState::new(window, cx)
                        .placeholder(placeholder)
                        .default_value(stored)
                });
                subscriptions.push(cx.subscribe(
                    &line,
                    move |this, line, event: &InputEvent, cx| match event {
                        InputEvent::Change => {
                            let text = line.read(cx).value().to_string();
                            this.put(id, SettingValue::Text(text), cx);
                        }
                        InputEvent::Focus if matches!(id, DETAILS | STATE) => {
                            if let Some(views) = this.discord.as_mut() {
                                views.last_line = Some(line);
                            }
                            cx.notify();
                        }
                        _ => {}
                    },
                ));
                line
            };
        let details = line(DETAILS, "", cx);
        let state = line(STATE, "", cx);
        let link_label = line(LINK_LABEL, "", cx);
        let link_url = line(LINK_URL, "https://", cx);
        let stored = settings.read(cx).integer(IDLE_MINUTES, WindowId::YOURS);
        let minutes = cx.new(|cx| SpinBox::new(stored, 1, 120, window, cx));
        subscriptions.push(cx.subscribe(&minutes, |this, _, event: &SpinBoxEvent, cx| {
            let SpinBoxEvent::Changed(minutes) = event;
            this.put(IDLE_MINUTES, SettingValue::Int(*minutes), cx);
        }));
        subscriptions.push(cx.subscribe_in(
            &settings,
            window,
            |this, _, _: &SettingsChanged, window, cx| this.show_stored_discord(window, cx),
        ));
        self.discord = Some(DiscordViews {
            details,
            state,
            link_label,
            link_url,
            minutes,
            last_line: None,
            icon: Arc::new(Image::from_bytes(ImageFormat::Png, APP_ICON.to_vec())),
            rows: Rc::default(),
            preview: Rc::default(),
            _subscriptions: subscriptions,
        });
    }

    fn show_stored_discord(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(views) = self.discord.as_ref() else {
            return;
        };
        let lines = [
            (DETAILS, views.details.clone()),
            (STATE, views.state.clone()),
            (LINK_LABEL, views.link_label.clone()),
            (LINK_URL, views.link_url.clone()),
        ];
        let minutes = views.minutes.clone();
        for (id, line) in lines {
            let stored = self.stored_text(id, cx);
            if line.read(cx).value().as_ref() != stored {
                line.update(cx, |line, cx| line.set_value(stored, window, cx));
            }
        }
        let stored = self
            .settings
            .read(cx)
            .integer(IDLE_MINUTES, WindowId::YOURS);
        if minutes.read(cx).value() != stored {
            minutes.update(cx, |minutes, cx| minutes.set_value(stored, window, cx));
        }
    }
}

fn mode_badge(mode: &Mode, size: f32, icon: f32, window: &Window, cx: &App) -> Div {
    div()
        .size(px(size))
        .flex_shrink_0()
        .rounded(px(size / 2.0))
        .bg(rgba(mode.colour))
        .flex()
        .items_center()
        .justify_center()
        .children(icon_element(mode.icon, icon, BADGE_INK, false, window, cx))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_needs_https_and_a_dotted_host() {
        for (url, ok) in [
            ("https://hikarisub.org", true),
            ("https://example.org/a b", false),
            ("https://example.org/a?b=c", true),
            ("http://example.org", false),
            ("https://localhost/a.b", false),
            ("https://.org", false),
            ("https://example.", false),
        ] {
            assert_eq!(link_ok(url), ok, "{url}");
        }
    }

    #[test]
    fn the_preview_stays_in_view_but_inside_its_section() {
        let rows = Extent {
            top: px(100.0),
            height: px(900.0),
        };
        let preview = Extent {
            top: px(100.0),
            height: px(200.0),
        };
        for (view_top, shift) in [(40.0, 0.0), (350.0, 250.0), (2000.0, 700.0)] {
            assert_eq!(preview_shift(px(view_top), rows, preview), px(shift));
        }
    }
}
