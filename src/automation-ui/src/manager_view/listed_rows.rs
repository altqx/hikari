use gpui::AnyElement;
use hikari_settings::WindowId;
use hikari_shell::ProjectsHandle;
use hikari_shell::controls::Button;

use super::*;

const COMMAND_TRUST_PROJECT: &str = "project.trust";
const OFFER_NAMED: usize = 8;
const OFFER_TIP_PATHS: usize = 30;

/// Why a Project's script isn't loaded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum HeldBack {
    Untrusted,
    NotApproved,
}

impl AutomationPanelView {
    pub(super) fn shell_window(window: &Window, cx: &App) -> WindowId {
        cx.try_global::<ProjectsHandle>().map_or(WindowId(0), |p| {
            p.0.read(cx)
                .settings_window(window.window_handle().window_id())
        })
    }

    fn tr_count(&self, id: &str, count: usize, first: Option<&str>, cx: &App) -> String {
        let mut args = FluentArgs::new();
        args.set("count", count as i64);
        if let Some(first) = first {
            args.set("arg1", first.to_owned());
        }
        self.i18n.read(cx).runtime().format(id, &args)
    }

    /// The bar that offers to load the scripts the open subtitle file names.
    pub(super) fn render_offer(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let offered = self.runtime.read(cx).offered_scripts(cx);
        if offered.is_empty() {
            return None;
        }
        let roles = active_theme(cx).roles;
        let named: Vec<&str> = offered
            .iter()
            .take(OFFER_NAMED)
            .map(|path| script_file_name(path))
            .collect();
        let named = named.join(", ");
        let text = match offered.len().saturating_sub(OFFER_NAMED) {
            0 => self
                .tr_args("automation-this-file-names-scripts", &[("arg1", named)], cx)
                .to_string(),
            more => {
                let id = "automation-this-file-names-scripts-and";
                self.tr_count(id, more, Some(&named), cx)
            }
        };
        let mut tip = offered[..offered.len().min(OFFER_TIP_PATHS)].join("\n");
        let more = offered.len().saturating_sub(OFFER_TIP_PATHS);
        if more > 0 {
            tip.push('\n');
            tip.push_str(&self.tr_count("automation-and-more", more, None, cx));
        }
        let load = Button::new("documentScriptsLoad", self.tr("automation-load", cx))
            .aria_label(self.tr("automation-load-the-scripts-this-file", cx))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.runtime
                    .update(cx, |rt, cx| rt.ask_to_load_document_scripts(cx));
            }));
        let words = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .child(
                div()
                    .id("documentScriptsOfferText")
                    .hk_tooltip(SharedString::from(tip))
                    .child(text),
            )
            .child(
                div()
                    .text_color(colour_to_rgba(roles.muted()))
                    .child(self.tr("automation-loading-a-script-runs-its", cx)),
            );
        Some(
            div()
                .id("documentScriptsOffer")
                .mx(px(8.0))
                .mb(px(6.0))
                .p(px(8.0))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .bg(colour_to_rgba(roles.panel()))
                .border_1()
                .border_color(colour_to_rgba(roles.line()))
                .child(words)
                .child(load)
                .into_any_element(),
        )
    }

    /// A Project's script that isn't loaded, with the button that lets it in.
    pub(super) fn render_held_back(
        &self,
        index: usize,
        path: &str,
        why: HeldBack,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let roles = active_theme(cx).roles;
        let label = match why {
            HeldBack::Untrusted => "automation-trust-this-folder-to-use",
            HeldBack::NotApproved => "automation-load",
        };
        let button = Button::new(("heldBack", index), self.tr(label, cx))
            .flat()
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                match why {
                    HeldBack::Untrusted => Self::dispatch(COMMAND_TRUST_PROJECT, window, cx),
                    HeldBack::NotApproved => this
                        .runtime
                        .update(cx, |rt, cx| rt.ask_about_projects_again(cx)),
                }
            }));
        div()
            .id(("heldBackRow", index))
            .min_h(px(36.0))
            .pl(px(28.0))
            .pr(px(8.0))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.0))
            .child(icon("untrusted", 16.0, roles.text(), window, cx))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_color(colour_to_rgba(roles.muted()))
                    .child(script_file_name(path).to_owned()),
            )
            .child(self.tier_chip(true, false, window, cx))
            .child(button)
            .into_any_element()
    }

    pub(super) fn tier_chip(
        &self,
        project: bool,
        enabled: bool,
        window: &Window,
        cx: &App,
    ) -> AnyElement {
        let roles = active_theme(cx).roles;
        let (role, label) = if project {
            ("project", "automation-project")
        } else {
            ("mine", "automation-yours")
        };
        let (border, ink, tint) = match (enabled, project) {
            (false, _) => (roles.disabled(), roles.disabled(), roles.disabled()),
            (true, true) => (roles.accent(), roles.accent(), roles.text()),
            (true, false) => (roles.line(), roles.text(), roles.text()),
        };
        div()
            .flex_none()
            .h(px(20.0))
            .pl(px(5.0))
            .pr(px(7.0))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(4.0))
            .rounded(px(10.0))
            .border_1()
            .border_color(colour_to_rgba(border))
            .text_size(px(11.0))
            .text_color(colour_to_rgba(ink))
            .child(icon(role, 14.0, tint, window, cx))
            .child(self.tr(label, cx))
            .into_any_element()
    }
}
