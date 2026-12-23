use gpui::{
    App, AppContext as _, Bounds, Context, Entity, FocusHandle, Focusable, IntoElement, Pixels,
    Render, ScrollHandle, SharedString, TitlebarOptions, Window, WindowBounds, WindowOptions,
    canvas, div, point, prelude::*, px, size,
};
use gpui_component::input::InputState;
use hikari_settings::{Defaults, Tier};
use hikari_workspace::quick_pick::{QuickPickButton, QuickPickItem};

use std::cell::Cell;
use std::rc::Rc;

use super::button::{Button, ButtonKind, JoinedEdges, LinkButton, ToolButton};
use super::date_picker::{DatePicker, DateShortcut, local_today};
use super::field::{ComboBox, ComboTier, SpinBox, TextField, number_format};
use super::focus::control_scope;
use super::input_box::{InputBox, InputBoxEvent, InputBoxOptions};
use super::popover::Popover;
use super::quick_pick::{QuickPick, QuickPickEvent, QuickPickOptions};
use super::range::{ProgressBar, ScrollBar, ScrollBarStyle, Slider};
use super::style::{BODY_TEXT, ControlColours, rgba};
use super::surface::{FieldError, GroupBox, popover_surface};
use super::tier_chip::TierChip;
use super::tier_save::TierSaveButton;
use super::toggle::{CheckBox, CheckState, Segment, SegmentedButtons, Tab, TabBar};
use crate::adapters::{I18nEntity, SettingsEntity};
use crate::choose_styles::ChooseStylesPopover;
use crate::overlays::{
    DialogContent, DialogHost, DialogSpec, DialogWindowHandle, DialogWindowSpec, Modality,
    ToastButton, ToastHost, ToastLevel, open_dialog_window,
};
use crate::popup_kit::{
    MessageBoxSpec, MessageChoice, MessageChoiceRole, MessageHost, NoticeSeverity,
};
use crate::seams_adapters::I18nHandle;
use crate::{ColourPickerOptions, ColourPopover, TagColour};

/// Set to open the control gallery next to the main window.
pub const CONTROL_GALLERY_ENV: &str = "HIKARI_CONTROL_GALLERY";

/// Every shared control in every state it can be put in without a pointer, for side-by-side
/// comparison with the Qt app.
pub struct ControlGallery {
    colour: Entity<ColourPopover>,
    i18n: Entity<I18nEntity>,
    checks: [bool; 2],
    radio: usize,
    combo: Option<usize>,
    slider: f64,
    segment: usize,
    tab: usize,
    tier_save: [Tier; 2],
    search: Entity<InputState>,
    filled: Entity<InputState>,
    disabled_field: Entity<InputState>,
    spin: Entity<SpinBox>,
    disabled_spin: Entity<SpinBox>,
    unit_spin: Entity<SpinBox>,
    preset: Option<usize>,
    styles: Entity<ChooseStylesPopover>,
    styles_anchor: Rc<Cell<Option<Bounds<Pixels>>>>,
    list_scroll: ScrollHandle,
    grid_scroll: ScrollHandle,
    messages: Entity<MessageHost>,
    dialogs: Entity<DialogHost>,
    toasts: Entity<ToastHost>,
    date: Entity<DatePicker>,
    popover_date: Entity<DatePicker>,
    popover_anchor: Rc<Cell<Option<Bounds<Pixels>>>>,
    popover_open: bool,
    quick_pick: Entity<QuickPick>,
    input_box: Entity<InputBox>,
    focus: FocusHandle,
}

impl Focusable for ControlGallery {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl ControlGallery {
    pub fn new(i18n: Entity<I18nEntity>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let placeholder = i18n.read(cx).get("select-lines-search-text").into_owned();
        let sample = i18n.read(cx).get("select-lines-dialogue").into_owned();
        let search = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder.clone()));
        let filled = cx.new(|cx| InputState::new(window, cx).default_value(sample.clone()));
        let disabled_field = cx.new(|cx| InputState::new(window, cx).default_value(sample));
        let spin = cx.new(|cx| SpinBox::new(12, 0, 999, window, cx));
        let disabled_spin = cx.new(|cx| {
            let mut spin = SpinBox::new(3, 0, 9, window, cx);
            spin.set_disabled(true, cx);
            spin
        });
        let unit = number_format(i18n.read(cx).runtime(), "time-shift-ms");
        let unit_spin = cx.new(|cx| {
            let mut spin = SpinBox::new(10, 0, 100_000, window, cx);
            spin.set_step(10);
            spin.set_format(unit, window, cx);
            spin
        });
        let styles = cx.new(|cx| ChooseStylesPopover::new(i18n.clone(), window, cx));
        let messages = cx.new(|cx| MessageHost::new(i18n.clone(), cx));
        let dialogs = cx.new(|_| DialogHost::new(i18n.clone()));
        let toasts = cx.new(|_| ToastHost::new(i18n.clone()));
        let date = cx.new(|cx| {
            let mut picker = DatePicker::new(i18n.clone(), local_today(), window, cx);
            picker.set_shortcuts(vec![
                DateShortcut::days(i18n.read(cx).get("main-window-a-week-ago").into_owned(), 7),
                DateShortcut::months(i18n.read(cx).get("main-window-a-month-ago").into_owned(), 1),
            ]);
            picker
        });
        let colour = {
            let i18n = i18n.clone();
            let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
            cx.new(|cx| ColourPopover::installed(i18n, settings, hikari_settings::WindowId(0), cx))
        };
        let popover_date = cx.new(|cx| DatePicker::new(i18n.clone(), local_today(), window, cx));
        let quick_pick = cx.new(|cx| QuickPick::new(window, cx));
        cx.subscribe_in(&quick_pick, window, |_, pick, event, window, cx| {
            if matches!(
                event,
                QuickPickEvent::Accepted(_) | QuickPickEvent::Picked(_)
            ) {
                pick.update(cx, |pick, cx| pick.finish(window, cx));
            }
        })
        .detach();
        let input_box = cx.new(|cx| InputBox::new(window, cx));
        cx.subscribe_in(&input_box, window, Self::check_input)
            .detach();
        Self {
            colour,
            i18n,
            checks: [true, false],
            radio: 0,
            combo: Some(0),
            slider: 40.0,
            segment: 0,
            tab: 0,
            tier_save: [Tier::Project, Tier::Mine],
            search,
            filled,
            disabled_field,
            spin,
            disabled_spin,
            unit_spin,
            preset: Some(0),
            styles,
            styles_anchor: Rc::default(),
            list_scroll: ScrollHandle::new(),
            grid_scroll: ScrollHandle::new(),
            messages,
            dialogs,
            toasts,
            date,
            popover_date,
            popover_anchor: Rc::default(),
            popover_open: false,
            quick_pick,
            input_box,
            focus: cx.focus_handle(),
        }
    }

    fn text(&self, key: &str, cx: &App) -> SharedString {
        self.i18n.read(cx).get(key).into_owned().into()
    }

    fn pick(&mut self, many: bool, window: &mut Window, cx: &mut Context<Self>) {
        let text = |key: &str| self.text(key, cx).to_string();
        let button = QuickPickButton {
            id: "copy".into(),
            icon: "edit-copy".into(),
            tooltip: text("main-window-copy-details"),
        };
        let item = |id: &str, icon: &str, label: &str, description: &str| QuickPickItem {
            icon: icon.into(),
            description: text(description),
            ..QuickPickItem::new(id, text(label))
        };
        let mut items = vec![
            QuickPickItem::separator(text("quick-pick-recently-used")),
            QuickPickItem {
                shortcut: "Ctrl+C".into(),
                buttons: vec![button.clone()],
                ..item(
                    "a",
                    "edit-copy",
                    "main-window-copy-details",
                    "quick-pick-automation",
                )
            },
            QuickPickItem {
                disabled: text("quick-pick-needs-a-selection"),
                ..item(
                    "b",
                    "help",
                    "select-lines-select-lines",
                    "quick-pick-automation",
                )
            },
            QuickPickItem {
                detail: text("quick-pick-search-files-by-name-type"),
                ..item(
                    "c",
                    "log",
                    "main-window-open-the-log",
                    "quick-pick-automation",
                )
            },
            QuickPickItem::separator(text("quick-pick-all-commands")),
            QuickPickItem {
                checked: Some(true),
                trailing: text("quick-pick-open"),
                ..item("d", "", "select-lines-match-case", "quick-pick-automation")
            },
        ];
        items.extend((0..20).map(|n| {
            QuickPickItem::new(n.to_string(), format!("{} {n}", text("select-lines-style")))
        }));
        let options = QuickPickOptions {
            title: text("quick-pick-command-palette-12614ee4"),
            step: "1/2".into(),
            owner: "Hikari".into(),
            placeholder: text("quick-pick-type-the-name-of-a"),
            foot: text("quick-pick-run-a-command"),
            busy: many,
            back: true,
            title_buttons: vec![button],
            ..QuickPickOptions::default()
        };
        self.quick_pick.update(cx, |pick, cx| {
            pick.change(
                |model| {
                    model.set_many(many);
                    model.set_items(items);
                },
                cx,
            );
            pick.show(options, "", window, cx);
        });
    }

    fn ask_for_text(&mut self, password: bool, window: &mut Window, cx: &mut Context<Self>) {
        let options = InputBoxOptions {
            title: self.text("select-lines-search-text", cx).to_string(),
            owner: "Hikari".into(),
            placeholder: self.text("select-lines-text", cx).to_string(),
            prompt: self.text("quick-pick-run-a-command", cx).to_string(),
            password,
            busy: password,
            ..InputBoxOptions::default()
        };
        self.input_box.update(cx, |input, cx| {
            input.show(options, "Episode 12", None, window, cx);
        });
    }

    fn check_input(
        &mut self,
        input: &Entity<InputBox>,
        event: &InputBoxEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let refusal = self.text("quick-pick-no-matches", cx).to_string();
        input.update(cx, |input, cx| match event {
            InputBoxEvent::Accepted(text) if text.is_empty() => input.configure(
                |options| options.message = Some((NoticeSeverity::Error, refusal)),
                window,
                cx,
            ),
            InputBoxEvent::Accepted(_) => input.finish(window, cx),
            _ => {}
        });
    }

    fn ask(&mut self, cx: &mut Context<Self>) {
        let spec = MessageBoxSpec {
            title: self.text("select-lines-select-lines", cx).to_string(),
            text: self.text("main-window-don-t-ask-again", cx).to_string(),
            detail: Some(self.text("select-lines-search-text", cx).to_string()),
            severity: NoticeSeverity::Warning,
            dont_ask: true,
            details: Some("line 1\nline 2\nline 3".into()),
            choices: vec![
                MessageChoice::new(
                    "cancel",
                    self.text("main-window-cancel", cx),
                    MessageChoiceRole::Reject,
                    false,
                ),
                MessageChoice::new(
                    "ok",
                    self.text("main-window-ok", cx),
                    MessageChoiceRole::Accept,
                    true,
                ),
            ],
            ..Default::default()
        };
        self.messages
            .update(cx, |host, cx| host.ask(spec, None, cx));
    }

    fn row(label: &str, colours: &ControlColours) -> gpui::Div {
        div().flex().flex_row().items_center().gap(px(8.0)).child(
            div()
                .w(px(110.0))
                .flex_shrink_0()
                .text_color(rgba(colours.muted))
                .child(SharedString::from(label.to_owned())),
        )
    }
}

impl Render for ControlGallery {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = ControlColours::active(cx);
        let t = |key: &str| self.text(key, cx);
        let ok = t("main-window-ok");
        let cancel = t("main-window-cancel");
        let apply = t("main-window-apply");
        let details = t("main-window-details");
        let close = t("main-window-close");
        let fields: Vec<SharedString> = [
            "select-lines-text",
            "select-lines-style",
            "select-lines-actor",
            "select-lines-effect",
            "select-lines-start-time",
            "select-lines-end-time",
        ]
        .iter()
        .map(|k| t(k))
        .collect();
        let entity = cx.entity();

        let buttons = Self::row("Button", &c)
            .child(Button::new("g-normal", apply.clone()))
            .child(Button::new("g-highlighted", ok.clone()).kind(ButtonKind::Highlighted))
            .child(Button::new("g-flat", details.clone()).flat())
            .child(Button::new("g-checked", close.clone()).checked(true))
            .child(Button::new("g-icon", t("main-window-copy-details")).icon("edit-copy"))
            .child(Button::new("g-disabled", apply.clone()).disabled(true));
        let primaries = Self::row("Primary", &c)
            .child(Button::new("g-primary", ok.clone()).primary())
            .child(Button::new("g-quiet", ok.clone()).kind(ButtonKind::QuietPrimary))
            .child(
                Button::new("g-primary-off", ok.clone())
                    .primary()
                    .disabled(true),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .child(
                        Button::new("g-split-a", ok.clone())
                            .primary()
                            .joined(JoinedEdges {
                                left: false,
                                right: true,
                            }),
                    )
                    .child(
                        Button::new("g-split-b", "▾")
                            .primary()
                            .min_width(24.0)
                            .joined(JoinedEdges {
                                left: true,
                                right: false,
                            }),
                    ),
            )
            .child(
                Button::new("g-menu-button", ok.clone())
                    .primary()
                    .menu(t("main-window-details"), |_, _, _| {}),
            )
            .child(Button::new("g-danger", t("main-window-dismiss")).danger())
            .child(
                Button::new("g-danger-off", t("main-window-dismiss"))
                    .danger()
                    .disabled(true),
            );
        let tools = Self::row("ToolButton", &c)
            .child(ToolButton::new(
                "g-tool",
                "edit-copy",
                t("main-window-copy-details"),
            ))
            .child(ToolButton::new("g-tool-on", "help", t("main-window-details")).checked(true))
            .child(ToolButton::new("g-tool-off", "tab-close", close.clone()).disabled(true))
            .child(LinkButton::new("g-link", t("main-window-open-the-log")).icon("log"));
        let save = t("main-window-save-eb22fb70");
        let tier_saves = Self::row("TierSaveButton", &c)
            .child(
                TierSaveButton::new(
                    "g-tier-project",
                    &self.i18n,
                    save.clone(),
                    self.tier_save[0],
                    true,
                )
                .on_tier_change({
                    let entity = entity.clone();
                    move |tier, _, cx| {
                        entity.update(cx, |g, cx| {
                            g.tier_save[0] = tier;
                            cx.notify();
                        })
                    }
                }),
            )
            .child(
                TierSaveButton::new(
                    "g-tier-mine",
                    &self.i18n,
                    save.clone(),
                    self.tier_save[1],
                    true,
                )
                .on_tier_change({
                    let entity = entity.clone();
                    move |tier, _, cx| {
                        entity.update(cx, |g, cx| {
                            g.tier_save[1] = tier;
                            cx.notify();
                        })
                    }
                }),
            )
            .child(TierSaveButton::new(
                "g-tier-plain",
                &self.i18n,
                save.clone(),
                Tier::Mine,
                false,
            ))
            .child(
                TierSaveButton::new("g-tier-icon", &self.i18n, save, self.tier_save[0], true)
                    .icon("save"),
            );

        let checks = Self::row("CheckBox", &c)
            .child(
                CheckBox::new("g-check-a", t("select-lines-match-case"))
                    .checked(self.checks[0])
                    .on_toggle({
                        let entity = entity.clone();
                        move |on, _, cx| {
                            entity.update(cx, |g, cx| {
                                g.checks[0] = on;
                                cx.notify();
                            })
                        }
                    }),
            )
            .child(
                CheckBox::new("g-check-b", t("select-lines-regular-expressions"))
                    .checked(self.checks[1])
                    .on_toggle({
                        let entity = entity.clone();
                        move |on, _, cx| {
                            entity.update(cx, |g, cx| {
                                g.checks[1] = on;
                                cx.notify();
                            })
                        }
                    }),
            )
            .child(
                CheckBox::new("g-check-p", t("select-lines-comments")).state(CheckState::Partial),
            )
            .child(
                CheckBox::new("g-check-d", t("select-lines-dialogue"))
                    .checked(true)
                    .disabled(true),
            )
            .child(CheckBox::new("g-check-du", t("select-lines-selection")).disabled(true));
        let state = |on| t(if on { "options-on" } else { "options-off" });
        let mut switches = Self::row("Switch", &c);
        for (index, on) in self.checks.into_iter().enumerate() {
            let entity = entity.clone();
            switches = switches.child(
                CheckBox::switch(("g-switch", index), state(on))
                    .checked(on)
                    .on_toggle(move |on, _, cx| {
                        entity.update(cx, |g, cx| {
                            g.checks[index] = on;
                            cx.notify();
                        })
                    }),
            );
        }
        for on in [true, false] {
            switches = switches.child(
                CheckBox::switch(("g-switch-disabled", usize::from(on)), state(on))
                    .checked(on)
                    .disabled(true),
            );
        }
        let radio_labels = [t("select-lines-with"), t("select-lines-without")];
        let mut radios = Self::row("RadioButton", &c);
        for (index, label) in radio_labels.into_iter().enumerate() {
            let entity = entity.clone();
            radios = radios.child(
                CheckBox::radio(("g-radio", index), label)
                    .checked(self.radio == index)
                    .on_toggle(move |_, _, cx| {
                        entity.update(cx, |g, cx| {
                            g.radio = index;
                            cx.notify();
                        })
                    }),
            );
        }
        radios = radios.child(
            CheckBox::radio("g-radio-d", t("select-lines-add-to-selection"))
                .checked(true)
                .disabled(true),
        );

        let text_fields = Self::row("TextField", &c)
            .child(
                div()
                    .w(px(180.0))
                    .child(TextField::new("g-search", &self.search)),
            )
            .child(
                div()
                    .w(px(140.0))
                    .child(TextField::new("g-filled", &self.filled)),
            )
            .child(
                div()
                    .w(px(140.0))
                    .child(TextField::new("g-error", &self.filled).error(true)),
            )
            .child(
                div()
                    .w(px(140.0))
                    .child(TextField::new("g-field-off", &self.disabled_field).disabled(true)),
            );
        let combos = Self::row("ComboBox", &c)
            .child(div().w(px(160.0)).child(
                ComboBox::new("g-combo", fields.clone(), self.combo).on_select({
                    let entity = entity.clone();
                    move |index, _, cx| {
                        entity.update(cx, |g, cx| {
                            g.combo = Some(index);
                            cx.notify();
                        })
                    }
                }),
            ))
            .child(
                div()
                    .w(px(160.0))
                    .child(ComboBox::new("g-combo-off", fields.clone(), Some(1)).disabled(true)),
            )
            .child(div().w(px(90.0)).child(self.spin.clone()))
            .child(div().w(px(90.0)).child(self.disabled_spin.clone()));
        let tier = |tier, hidden| ComboTier {
            tier: Some(tier),
            hidden,
        };
        let presets = |id: &'static str, show_tiers: bool| {
            let entity = entity.clone();
            div().w(px(260.0)).child(
                ComboBox::new(id, fields[..3].to_vec(), self.preset)
                    .presets(
                        &self.i18n,
                        vec![
                            tier(Tier::Project, false),
                            tier(Tier::Mine, true),
                            tier(Tier::Mine, false),
                        ],
                        show_tiers,
                    )
                    .on_select(move |index, _, cx| {
                        entity.update(cx, |g, cx| {
                            g.preset = Some(index);
                            cx.notify();
                        })
                    }),
            )
        };
        let styles_anchor = self.styles_anchor.clone();
        let tiers = Self::row("Tiers, styles", &c)
            .child(TierChip::new("g-chip-project", &self.i18n, Tier::Project))
            .child(TierChip::new("g-chip-mine", &self.i18n, Tier::Mine))
            .child(TierChip::new("g-chip-off", &self.i18n, Tier::Project).disabled(true))
            .child(
                div()
                    .p(px(2.0))
                    .bg(rgba(c.accent))
                    .child(TierChip::new("g-chip-accent", &self.i18n, Tier::Mine).on_accent(true)),
            )
            .child(presets("g-presets-tiers", true))
            .child(presets("g-presets", false))
            .child(div().w(px(110.0)).child(self.unit_spin.clone()))
            .child(
                div()
                    .relative()
                    .child(
                        Button::new("g-styles", t("time-shift-choose-styles")).on_click({
                            let styles = self.styles.clone();
                            let anchor = self.styles_anchor.clone();
                            move |_, window, cx| {
                                styles.update(cx, |chooser, cx| {
                                    let names: Vec<String> =
                                        (1..=40).map(|i| format!("Style {i}")).collect();
                                    let counts = names.iter().take(30).cloned().zip(1..).collect();
                                    let checked = names[..2].to_vec();
                                    chooser.open_for(
                                        anchor.get(),
                                        names,
                                        checked,
                                        counts,
                                        None,
                                        window,
                                        cx,
                                    );
                                });
                            }
                        }),
                    )
                    .child(
                        canvas(move |b, _, _| styles_anchor.set(Some(b)), |_, _, _, _| {})
                            .absolute()
                            .inset_0(),
                    )
                    .child(self.styles.clone()),
            );
        let sliders = Self::row("Slider", &c)
            .child(
                div().w(px(200.0)).flex().child(
                    Slider::new("g-slider", self.slider, 0.0, 100.0)
                        .step(1.0)
                        .on_change({
                            let entity = entity.clone();
                            move |value, _, cx| {
                                entity.update(cx, |g, cx| {
                                    g.slider = value;
                                    cx.notify();
                                })
                            }
                        }),
                ),
            )
            .child(
                div()
                    .w(px(200.0))
                    .flex()
                    .child(Slider::new("g-slider-off", 60.0, 0.0, 100.0).disabled(true)),
            )
            .child(
                div()
                    .w(px(120.0))
                    .child(ProgressBar::new("g-progress", Some(0.6))),
            )
            .child(div().w(px(120.0)).child(ProgressBar::new("g-busy", None)))
            .child(
                div()
                    .w(px(120.0))
                    .child(ProgressBar::new("g-fusion", Some(0.6)).fusion()),
            )
            .child(
                div()
                    .w(px(120.0))
                    .child(ProgressBar::new("g-fusion-busy", None).fusion()),
            );
        let segments = Self::row("Segmented", &c).child(
            SegmentedButtons::new(
                "g-segments",
                vec![
                    Segment::new(t("select-lines-dialogue")),
                    Segment::new(t("select-lines-comments")),
                    Segment::new(t("select-lines-selection")).enabled(false),
                ],
                self.segment,
            )
            .on_activate({
                let entity = entity.clone();
                move |index, _, cx| {
                    entity.update(cx, |g, cx| {
                        g.segment = index;
                        cx.notify();
                    })
                }
            }),
        );
        let tabs = Self::row("TabBar", &c).child(
            div().w(px(420.0)).child(
                TabBar::new(
                    "g-tabs",
                    fields.iter().take(4).cloned().map(Tab::new).collect(),
                    self.tab,
                )
                .on_select({
                    let entity = entity.clone();
                    move |index, _, cx| {
                        entity.update(cx, |g, cx| {
                            g.tab = index;
                            cx.notify();
                        })
                    }
                }),
            ),
        );
        let mut list = div()
            .id("g-list")
            .track_scroll(&self.list_scroll)
            .overflow_y_scroll()
            .size_full()
            .flex()
            .flex_col();
        let mut grid = div()
            .id("g-grid")
            .track_scroll(&self.grid_scroll)
            .overflow_y_scroll()
            .size_full()
            .flex()
            .flex_col();
        for index in 0..30 {
            let label: SharedString = format!("{} {index}", fields[index % fields.len()]).into();
            list = list.child(div().h(px(22.0)).px(px(6.0)).child(label.clone()));
            grid = grid.child(div().h(px(22.0)).px(px(6.0)).child(label));
        }
        let scrolls = Self::row("ScrollBar", &c)
            .child(
                div()
                    .w(px(200.0))
                    .h(px(110.0))
                    .flex()
                    .flex_row()
                    .border_1()
                    .border_color(rgba(c.line))
                    .child(div().flex_1().child(list))
                    .child(ScrollBar::vertical("g-list-bar", &self.list_scroll)),
            )
            .child(
                div()
                    .w(px(200.0))
                    .h(px(110.0))
                    .flex()
                    .flex_row()
                    .border_1()
                    .border_color(rgba(c.line))
                    .child(div().flex_1().child(grid))
                    .child(
                        div().p(px(2.0)).h_full().child(
                            ScrollBar::vertical("g-grid-bar", &self.grid_scroll)
                                .style(ScrollBarStyle::Grid),
                        ),
                    ),
            );
        let group = Self::row("GroupBox", &c)
            .child(
                div().w(px(260.0)).child(
                    GroupBox::new(t("select-lines-in-field"))
                        .child(CheckBox::radio("g-group-a", t("select-lines-text")).checked(true))
                        .child(CheckBox::radio("g-group-b", t("select-lines-style"))),
                ),
            )
            .child(div().w(px(220.0)).child(FieldError::new(
                "g-error-text",
                t("select-lines-search-text"),
            )))
            .child(
                popover_surface(&c)
                    .p(px(12.0))
                    .child(t("main-window-choose-a-date")),
            );
        let surfaces = Self::row("Surfaces", &c)
            .child(
                Button::new("g-open-message", t("main-window-details")).on_click({
                    let entity = entity.clone();
                    move |_, _, cx| entity.update(cx, |g, cx| g.ask(cx))
                }),
            )
            .child(
                Button::new("g-open-dialog", t("select-lines-select-lines")).on_click({
                    let entity = entity.clone();
                    move |_, _, cx| {
                        entity.update(cx, |g, cx| {
                            let spec = DialogSpec::confirm(
                                "control-gallery",
                                "select-lines-select-lines",
                                g.text("select-lines-search-text", cx),
                            )
                            .severity(NoticeSeverity::Warning)
                            .detail(g.text("getting-started-help-getting-started-opens-the", cx));
                            g.dialogs.update(cx, |d, cx| d.open(spec, cx));
                        })
                    }
                }),
            )
            .child(
                Button::new("g-open-toast", t("main-window-open-the-log")).on_click({
                    let entity = entity.clone();
                    move |_, _, cx| {
                        entity.update(cx, |g, cx| {
                            let title = g.text("main-window-enjoying-hikarisub", cx);
                            let text = g.text("main-window-a-star-on-github-helps", cx);
                            let actions = vec![
                                ToastButton::new("main-window-star-on-github", None),
                                ToastButton::new(
                                    "getting-started-help-getting-started-opens-the",
                                    None,
                                ),
                            ];
                            g.toasts.update(cx, |toasts, cx| {
                                toasts.push_notice_with_actions(
                                    ToastLevel::Info,
                                    title,
                                    text,
                                    actions,
                                    cx,
                                )
                            });
                        })
                    }
                }),
            )
            .child(
                Button::new("g-tooltip", t("main-window-dismiss"))
                    .tooltip(t("select-lines-regular-expressions")),
            )
            .child({
                let recorder = self.popover_anchor.clone();
                div()
                    .relative()
                    .child(
                        Button::new("g-popover", t("main-window-choose-a-date")).on_click({
                            let entity = entity.clone();
                            move |_, _, cx| {
                                entity.update(cx, |g, cx| {
                                    g.popover_open = true;
                                    cx.notify();
                                })
                            }
                        }),
                    )
                    .child(
                        canvas(move |b, _, _| recorder.set(Some(b)), |_, _, _, _| {})
                            .absolute()
                            .inset_0(),
                    )
            })
            .child(
                Button::new("g-prompt", t("main-window-warnings")).on_click({
                    let message = t("main-window-choose-a-date");
                    let detail = t("getting-started-help-getting-started-opens-the");
                    let buttons = [
                        gpui::PromptButton::ok(ok.clone()),
                        gpui::PromptButton::cancel(cancel.clone()),
                    ];
                    move |_, window, cx| {
                        drop(window.prompt(
                            gpui::PromptLevel::Warning,
                            &message,
                            Some(&*detail),
                            &buttons,
                            cx,
                        ));
                    }
                }),
            )
            .child(self.date.clone())
            .children([false, true].map(|many| {
                Button::new(
                    ("g-quick-pick", usize::from(many)),
                    t("quick-pick-quick-open-d69c898b"),
                )
                .checked(many)
                .on_click(cx.listener(move |g, _, window, cx| g.pick(many, window, cx)))
            }))
            .children([false, true].map(|password| {
                Button::new(
                    ("g-input-box", usize::from(password)),
                    t("select-lines-text"),
                )
                .checked(password)
                .on_click(cx.listener(move |g, _, window, cx| {
                    g.ask_for_text(password, window, cx);
                }))
            }))
            .child(
                Button::new("g-open-window", t("select-lines-search-text")).on_click({
                    let title = t("select-lines-select-lines");
                    let label = t("select-lines-search-text");
                    let (ok, cancel) = (ok.clone(), cancel.clone());
                    move |_, window, cx| {
                        open_sample_window(
                            title.clone(),
                            label.clone(),
                            ok.clone(),
                            cancel.clone(),
                            window,
                            cx,
                        )
                    }
                }),
            )
            .child(
                Button::new("g-colour", t("colours-more-colour-options")).on_click({
                    let picker = self.colour.clone();
                    move |_, _, cx| {
                        picker.update(cx, |picker, cx| {
                            picker.open_with(
                                TagColour::rgb(0x9c, 0xdb, 0xc9),
                                ColourPickerOptions::default(),
                                cx,
                            );
                        });
                    }
                }),
            )
            .child(self.colour.clone());

        let body = div()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .p(px(24.0))
            .child(buttons)
            .child(primaries)
            .child(tools)
            .child(tier_saves)
            .child(checks)
            .child(switches)
            .child(radios)
            .child(text_fields)
            .child(combos)
            .child(tiers)
            .child(sliders)
            .child(segments)
            .child(tabs)
            .child(scrolls)
            .child(group)
            .child(surfaces)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .justify_end()
                    .gap(px(8.0))
                    .child(Button::new("g-cancel", cancel))
                    .child(Button::new("g-ok", ok).primary()),
            );

        control_scope(
            div()
                .id("hikari-control-gallery")
                .track_focus(&self.focus)
                .relative()
                .size_full()
                .bg(rgba(c.panel))
                .text_color(rgba(c.text))
                .text_size(px(BODY_TEXT))
                .child(body)
                .children(self.popover_open.then(|| {
                    let close = entity.clone();
                    Popover::new(
                        "g-popover-panel",
                        self.popover_anchor.get(),
                        t("main-window-choose-a-date"),
                    )
                    .show_title(true)
                    .on_keep({
                        let close = close.clone();
                        move |_, cx| {
                            close.update(cx, |g, cx| {
                                g.popover_open = false;
                                cx.notify();
                            })
                        }
                    })
                    .on_revert(move |_, cx| {
                        close.update(cx, |g, cx| {
                            g.popover_open = false;
                            cx.notify();
                        })
                    })
                    .child(
                        CheckBox::new("g-popover-check", t("select-lines-dialogue")).checked(true),
                    )
                    .child(self.popover_date.clone())
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .gap(px(8.0))
                            .child(Button::new("g-popover-ok", t("main-window-today")).primary()),
                    )
                }))
                .child(self.quick_pick.clone())
                .child(self.input_box.clone())
                .child(self.messages.read(cx).box_view().clone())
                .child(self.dialogs.clone())
                .child(self.toasts.clone()),
        )
    }
}

/// Opens the control gallery window.
pub fn open_control_gallery(cx: &mut App) {
    let i18n = cx
        .try_global::<I18nHandle>()
        .map(|h| h.0.clone())
        .unwrap_or_else(|| cx.new(|_| I18nEntity::bundled()));
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::new(
            point(px(300.0), px(40.0)),
            size(px(1100.0), px(900.0)),
        ))),
        titlebar: Some(TitlebarOptions {
            title: Some("Control gallery".into()),
            ..Default::default()
        }),
        ..Default::default()
    };
    cx.open_window(options, move |window, cx| {
        cx.new(|cx| ControlGallery::new(i18n, window, cx))
    })
    .detach();
}

type SampleHandle = Rc<std::cell::RefCell<Option<DialogWindowHandle>>>;

struct SampleWindow {
    label: SharedString,
    spin: Entity<SpinBox>,
    field: Entity<InputState>,
    ok: SharedString,
    cancel: SharedString,
    handle: SampleHandle,
}

impl Render for SampleWindow {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(self.spin.clone())
                    .child(self.spin.read(cx).value().to_string()),
            )
            .child(self.label.clone())
            .child(TextField::new("g-window-field", &self.field))
    }
}

impl DialogContent for SampleWindow {
    fn buttons(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> Vec<gpui::AnyElement> {
        let (accept, reject) = (self.handle.clone(), self.handle.clone());
        vec![
            Button::new("g-window-ok", self.ok.clone())
                .primary()
                .on_click(move |_, _, cx| {
                    if let Some(handle) = accept.borrow().clone() {
                        handle.accept(cx);
                    }
                })
                .into_any_element(),
            Button::new("g-window-cancel", self.cancel.clone())
                .on_click(move |_, _, cx| {
                    if let Some(handle) = reject.borrow().clone() {
                        handle.reject(cx);
                    }
                })
                .into_any_element(),
        ]
    }
}

fn open_sample_window(
    title: SharedString,
    label: SharedString,
    ok: SharedString,
    cancel: SharedString,
    window: &mut Window,
    cx: &mut App,
) {
    let handle: SampleHandle = Rc::default();
    let field = cx.new(|cx| InputState::new(window, cx));
    let spin = cx.new(|cx| SpinBox::new(12, 0, 999, window, cx));
    let view = cx.new(|_| SampleWindow {
        label,
        spin,
        field,
        ok,
        cancel,
        handle: handle.clone(),
    });
    let enter = handle.clone();
    let mut spec = DialogWindowSpec::new("control-gallery-window", title);
    spec.modality = Modality::Window;
    spec.resizable = true;
    spec.shrink = size(px(0.0), px(40.0));
    spec.on_enter = Some(Rc::new(move |_, cx| {
        if let Some(handle) = enter.borrow().clone() {
            handle.accept(cx);
        }
    }));
    *handle.borrow_mut() = open_dialog_window(window, cx, view, spec);
}
