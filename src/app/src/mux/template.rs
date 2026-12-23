use gpui::{
    App, AppContext as _, Context, Div, Entity, Focusable as _, ParentElement as _, SharedString,
    Styled as _, Window, div, px,
};
use gpui_component::input::InputState;
use hikari_matroska::mux::presets::{PresetId, is_preset_file_name};
use hikari_shell::controls::{RadioButton, TextField};

use super::presets::PresetList;
use super::window::MuxWindow;
use crate::lifecycle::dialog_window::{palette, tr, tr_args};

/// What Save as template… asks: which preset to replace, or a new one's name and place.
pub(super) struct TemplateForm {
    pub replaces: Option<PresetId>,
    pub replacing: bool,
    pub in_project: bool,
    pub name: Entity<InputState>,
}

impl TemplateForm {
    pub(super) fn new(
        used: Option<&PresetId>,
        presets: &PresetList,
        window: &mut Window,
        cx: &mut Context<MuxWindow>,
    ) -> Self {
        let form = Self {
            replaces: used.cloned(),
            replacing: used.is_some(),
            in_project: presets.has_project(),
            name: cx.new(|cx| InputState::new(window, cx)),
        };
        if !form.replacing {
            form.focus_name(window, cx);
        }
        form
    }

    fn focus_name(&self, window: &mut Window, cx: &mut App) {
        let name = self.name.read(cx).focus_handle(cx);
        window.focus(&name, cx);
    }

    /// Where the template goes, or why it can't be saved yet.
    pub(super) fn target(
        &self,
        presets: &PresetList,
        cx: &App,
    ) -> Result<PresetId, Option<&'static str>> {
        if let Some(replaced) = self.replaces.clone().filter(|_| self.replacing) {
            return Ok(replaced);
        }
        let name = self.name.read(cx).value().trim().to_owned();
        if name.is_empty() {
            return Err(None);
        }
        let id = if self.in_project {
            PresetId::Project(name)
        } else if is_preset_file_name(&name) {
            PresetId::Personal(name)
        } else {
            return Err(Some("matroska-mux-template-bad-name"));
        };
        if presets.is_taken(&id) {
            return Err(Some("matroska-mux-template-name-taken"));
        }
        Ok(id)
    }

    pub(super) fn view(&self, presets: &PresetList, cx: &Context<MuxWindow>) -> Div {
        let p = palette(cx);
        type Choose = fn(&mut TemplateForm, &mut Window, &mut App);
        let radio = |id: &'static str, label: SharedString, checked: bool, choose: Choose| {
            let weak = cx.entity().downgrade();
            RadioButton::radio(id, label)
                .checked(checked)
                .on_toggle(move |_, window, cx| {
                    let _ = weak.update(cx, |this, cx| {
                        this.change_template(|form| choose(form, window, cx));
                        cx.notify();
                    });
                })
        };
        let mut form = div().flex().flex_col().gap(px(10.0));
        if let Some(replaced) = &self.replaces {
            let name = preset_name(replaced, cx).to_string();
            form = form
                .child(radio(
                    "mux-template-replace",
                    tr_args(cx, "matroska-mux-template-replace", &[("name", name)]),
                    self.replacing,
                    |form, _, _| form.replacing = true,
                ))
                .child(radio(
                    "mux-template-new",
                    tr(cx, "matroska-mux-template-new"),
                    !self.replacing,
                    |form, window, cx| {
                        form.replacing = false;
                        form.focus_name(window, cx);
                    },
                ));
        }
        if self.replacing {
            return form;
        }
        let row = |label: &str| {
            div()
                .flex()
                .items_center()
                .gap(px(10.0))
                .child(div().w(px(90.0)).child(tr(cx, label)))
        };
        form = form.child(
            row("matroska-mux-template-name").child(
                div().w(px(320.0)).child(
                    TextField::new("mux-template-name", &self.name)
                        .aria_label(tr(cx, "matroska-mux-template-name")),
                ),
            ),
        );
        if presets.has_project() && presets.has_personal_folder() {
            form = form.child(
                row("matroska-mux-template-place")
                    .child(radio(
                        "mux-template-project",
                        tr(cx, "matroska-mux-preset-this-project"),
                        self.in_project,
                        |form, _, _| form.in_project = true,
                    ))
                    .child(radio(
                        "mux-template-yours",
                        tr(cx, "matroska-mux-preset-yours"),
                        !self.in_project,
                        |form, _, _| form.in_project = false,
                    )),
            );
        }
        let why_not = self.target(presets, cx).err().flatten();
        form.children(
            why_not.map(|why| div().text_color(p.raw_danger.to_hsla()).child(tr(cx, why))),
        )
    }
}

pub(super) fn preset_name(id: &PresetId, cx: &App) -> SharedString {
    match id {
        PresetId::ProjectDefault => tr(cx, "matroska-mux-preset-this-project"),
        PresetId::Project(name) => name.clone().into(),
        PresetId::Personal(name) => tr_args(
            cx,
            "matroska-mux-preset-of-yours",
            &[("name", name.clone())],
        ),
    }
}
