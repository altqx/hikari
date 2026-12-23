use gpui::{
    AnyElement, App, AppContext as _, Context, Div, Entity, IntoElement as _, ParentElement as _,
    SharedString, Styled as _, Subscription, Window, div, px,
};
use hikari_ai::settings_controller::what_is_sent_url;
use hikari_settings::{SettingValue, ids as setting_ids};
use hikari_shell::controls::{ComboBox, ControlColours, LinkButton, SpinBox, SpinBoxEvent, rgba};

use super::AiSettingsPageView;
use super::parts::{check_note, form_row, indented, row, section, tr_arg};
use super::setting_rows::FileSetting;
use crate::tr_cx;

pub(super) const SHORT_CHOICE_WIDTH: f32 = 200.0;
const CAP_WIDTH: f32 = 140.0;
const CAP_STEP_CENTS: i64 = 50;
const LINK_INSET: f32 = 22.0;
const MODES: [(&str, &str); 3] = [
    ("manual", "options-manual"),
    ("auto", "options-auto"),
    ("full", "options-full-access"),
];

pub(super) struct SettingSpinBox {
    setting: &'static str,
    most: i64,
    pub(super) spin: Entity<SpinBox>,
    _changed: Subscription,
}

impl SettingSpinBox {
    pub(super) fn new(
        setting: &'static str,
        label: &'static str,
        most: i64,
        window: &mut Window,
        cx: &mut Context<AiSettingsPageView>,
    ) -> Self {
        let label = tr_cx(cx, label);
        let spin = cx.new(|cx| {
            let mut spin = SpinBox::new(0, 0, most, window, cx);
            spin.set_aria_label(label, cx);
            spin
        });
        let changed = cx.subscribe(&spin, move |this, _, event: &SpinBoxEvent, cx| {
            let SpinBoxEvent::Changed(value) = event;
            this.put(setting, *value, cx);
        });
        Self {
            setting,
            most,
            spin,
            _changed: changed,
        }
    }

    pub(super) fn show(
        &self,
        stored: &SettingValue,
        window: &mut Window,
        cx: &mut Context<AiSettingsPageView>,
    ) {
        let SettingValue::Int(stored) = *stored else {
            return;
        };
        let stored = stored.clamp(0, self.most);
        if self.spin.read(cx).value() != stored {
            self.spin
                .update(cx, |spin, cx| spin.set_value_quiet(stored, window, cx));
        }
    }
}

struct CostCap {
    label: &'static str,
    cents: SettingSpinBox,
}

pub(super) struct CostCaps {
    no_cap: SharedString,
    caps: [CostCap; 2],
}

impl CostCaps {
    fn new(window: &mut Window, cx: &mut Context<AiSettingsPageView>) -> Self {
        let caps = [
            (
                setting_ids::AI_AGENT_THREAD_CAP_CENTS,
                "options-cost-cap-per-thread",
                100_000,
            ),
            (
                setting_ids::AI_AGENT_DAILY_CAP_CENTS,
                "options-cost-cap-per-day",
                1_000_000,
            ),
        ]
        .map(|(setting, label, most)| {
            let cents = SettingSpinBox::new(setting, label, most, window, cx);
            cents.spin.update(cx, |spin, cx| {
                spin.set_step(CAP_STEP_CENTS);
                spin.set_decimals(2, window, cx);
            });
            CostCap { label, cents }
        });
        Self {
            no_cap: SharedString::default(),
            caps,
        }
    }

    fn translate(&mut self, window: &mut Window, cx: &mut App) {
        let no_cap = tr_cx(cx, "options-no-cap");
        if self.no_cap == no_cap {
            return;
        }
        for cap in &self.caps {
            let no_cap = no_cap.clone();
            let label = tr_cx(cx, cap.label);
            cap.cents.spin.update(cx, |spin, cx| {
                spin.set_aria_label(label, cx);
                spin.set_format(move |dollars| cap_text(dollars, &no_cap), window, cx);
            });
        }
        self.no_cap = no_cap;
    }
}

fn cap_text(dollars: &str, no_cap: &str) -> String {
    if dollars.bytes().any(|b| matches!(b, b'1'..=b'9')) {
        format!("${dollars}")
    } else {
        no_cap.to_owned()
    }
}

impl AiSettingsPageView {
    pub(super) fn agent_section(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let mut caps = self
            .cost_caps
            .take()
            .unwrap_or_else(|| CostCaps::new(window, cx));
        caps.translate(window, cx);
        let mut rows = div().child(self.mode_row(cx));
        for cap in &caps.caps {
            let stored = self.stored(cap.cents.setting, cx);
            cap.cents.show(&stored, window, cx);
            rows = rows.child(form_row(
                cap.cents.setting,
                tr_cx(cx, cap.label),
                row(cx).child(div().w(px(CAP_WIDTH)).child(cap.cents.spin.clone())),
                cx,
            ));
        }
        self.cost_caps = Some(caps);
        rows = rows
            .child(check_note(tr_cx(cx, "options-at-a-cap-the-turn"), cx))
            .child(self.setting_check(
                setting_ids::AI_AGENT_COST_METER,
                "options-show-the-cost-meter",
                cx,
            ))
            .child(self.setting_check(
                setting_ids::AI_AGENT_AUTO_COMPACT,
                "options-compact-long-conversations-automatically",
                cx,
            ))
            .child(check_note(tr_cx(cx, "options-at-90-of-the-model"), cx));
        section(tr_cx(cx, "options-agent"), true, None, rows, cx)
    }

    fn mode_row(&self, cx: &mut Context<Self>) -> AnyElement {
        let label = tr_cx(cx, "options-mode-for-new-threads");
        let stored = self.stored(setting_ids::AI_AGENT_MODE, cx);
        let current = MODES
            .iter()
            .position(|(mode, _)| stored == SettingValue::from(*mode))
            .unwrap_or(0);
        let names = MODES.iter().map(|(_, name)| tr_cx(cx, name)).collect();
        let this = cx.entity().downgrade();
        let choice = ComboBox::new("setting_ai.agent.mode", names, Some(current))
            .aria_label(label.clone())
            .on_select(move |index, _, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.put(setting_ids::AI_AGENT_MODE, MODES[index].0, cx);
                });
            });
        form_row(
            "aiAgentModeRow",
            label,
            row(cx).child(div().w(px(SHORT_CHOICE_WIDTH)).child(choice)),
            cx,
        )
        .into_any_element()
    }

    pub(super) fn privacy_section(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let never_sent = self
            .never_sent
            .take()
            .unwrap_or_else(|| FileSetting::never_sent(window, cx));
        let never_sent_row = self.file_setting_row(&never_sent, window, cx);
        self.never_sent = Some(never_sent);
        let sent = LinkButton::new(
            "aiWhatIsSent",
            tr_cx(cx, "options-what-is-sent-to-providers"),
        )
        .icon("open-link")
        .on_click(|_, _, cx| cx.open_url(what_is_sent_url()));
        let rows = div()
            .child(never_sent_row)
            .child(self.setting_check(
                setting_ids::AI_PROMPT_CACHING,
                "options-use-prompt-caching",
                cx,
            ))
            .child(check_note(
                tr_cx(cx, "options-the-provider-keeps-the-start"),
                cx,
            ))
            .child(indented(LINK_INSET, cx).child(row(cx).child(sent)))
            .child(self.sandbox_note(cx));
        section(tr_cx(cx, "options-privacy"), true, None, rows, cx)
    }

    fn sandbox_note(&self, cx: &App) -> Div {
        let sandboxed = self.controller.sandboxed();
        let text = match (self.search_service_in_use(cx), sandboxed) {
            (Some(service), true) => {
                tr_arg(cx, "options-requests-go-only-to-the-15d279b8", &service)
            }
            (Some(service), false) => {
                tr_arg(cx, "options-requests-go-only-to-the-85134a7b", &service)
            }
            (None, true) => tr_cx(cx, "options-requests-go-only-to-the-d1a0e4e2"),
            (None, false) => tr_cx(cx, "options-requests-go-only-to-the-2298355f"),
        };
        let note = check_note(text, cx);
        if sandboxed {
            note
        } else {
            note.text_color(rgba(ControlColours::active(cx).warning))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::cap_text;

    #[test]
    fn only_a_cap_of_zero_reads_as_no_cap() {
        assert_eq!(cap_text("0.00", "No cap"), "No cap");
        assert_eq!(cap_text("0.50", "No cap"), "$0.50");
        assert_eq!(cap_text("100.00", "No cap"), "$100.00");
    }
}
