use std::sync::{Arc, LazyLock};

use gpui::{
    AnyElement, App, Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, Styled as _, Window, div, prelude::FluentBuilder as _, px,
};
use hikari_i18n::FluentArgs;
use hikari_package_info::{
    PackageInfo, PackageKind, detect_current_package_kind, has_stable_only_option,
};
use hikari_settings::{SettingValue, WindowId, ids, options_conversion_fps};
use hikari_shell::controls::{
    Button, CheckBox, ControlColours, EditableComboBox, FieldLook, LinkButton, field_frame, rgba,
};
use hikari_shell::{
    CommandRegistry, FileDialogOutcome, FileDialogRole, FileDialogService, LocaleDirectionExt as _,
    OpenFolderRequest, SettingRowExtra, program_direction, setting_row_extra,
};
use hikari_telemetry::WHAT_IS_SENT_URL;
use hikari_theme::UiFont;
use hikari_tools::style_manager::{StyleCatalogs, Tier};
use serde_json::Value;

use crate::control_specs::number_spec;
use crate::panel::{SettingsPanelView, VisibleSettingRow};
use crate::project_pages::SCRIPT_FIELDS;
use crate::qt_page::{
    FIELD_TEXT_INSET, InputKind, NOTE_TEXT, RowControl, RowFrame, body_text_px, input_frame,
    line_of, sized_input,
};
use crate::questions::Question;
use crate::renderers::subtitle_renderers;

pub(crate) const INDENT: f32 = 24.0;
const LINK_INDENT: f32 = 22.0;
const FPS_WIDTH: f32 = 120.0;
const CAN_SEND_REPORTS: bool = match option_env!("HIKARI_POSTHOG_KEY") {
    Some(key) => !key.is_empty(),
    None => false,
};
const CYCLED_TAGS: [(&str, &str); 6] = [
    ("\\blur", ids::EDITING_CYCLE_VALUES_BLUR),
    ("\\bord", ids::EDITING_CYCLE_VALUES_BORD),
    ("\\shad", ids::EDITING_CYCLE_VALUES_SHAD),
    ("\\alpha", ids::EDITING_CYCLE_VALUES_ALPHA),
    ("\\an", ids::EDITING_CYCLE_VALUES_AN),
    ("\\fsp", ids::EDITING_CYCLE_VALUES_FSP),
];
const OPEN_USER_FOLDER: &str = "app.open_user_folder";

static PACKAGE: LazyLock<PackageInfo> = LazyLock::new(detect_current_package_kind);

/// The names offered by the style catalogue rows, and the styles of the chosen catalogue.
pub(crate) struct StyleChoices {
    pub(crate) catalogues: Vec<String>,
    pub(crate) styles: Vec<String>,
    chosen: String,
}

fn text_of(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

pub(crate) fn muted_note(text: SharedString, cx: &App) -> gpui::Div {
    div()
        .text_size(px(NOTE_TEXT))
        .line_height(line_of(NOTE_TEXT, cx))
        .text_color(rgba(ControlColours::active(cx).muted))
        .child(text)
}

fn row_of(controls: Vec<AnyElement>, cx: &App) -> AnyElement {
    div()
        .flex()
        .flex_row_for(program_direction(cx))
        .items_center()
        .gap(px(8.0))
        .children(controls)
        .into_any_element()
}

pub(crate) fn column(items: Vec<AnyElement>) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .children(items)
        .into_any_element()
}

impl SettingsPanelView {
    fn list_setting(&self, id: &str, cx: &App) -> Vec<String> {
        self.settings.read(cx).list(id, WindowId::YOURS)
    }

    /// The section's rows, with `extra` drawn before the row of setting `before`, or last.
    pub(crate) fn rows_with(
        &mut self,
        rows: &[VisibleSettingRow],
        before: Option<&str>,
        extra: Vec<AnyElement>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let at = before
            .and_then(|id| rows.iter().position(|row| row.id == id))
            .unwrap_or(rows.len());
        let mut items: Vec<AnyElement> = Vec::with_capacity(rows.len() + extra.len());
        for row in &rows[..at] {
            items.push(self.render_row(row.clone(), window, cx));
        }
        items.extend(extra);
        for row in &rows[at..] {
            items.push(self.render_row(row.clone(), window, cx));
        }
        column(items)
    }

    pub(crate) fn notices_section(
        &mut self,
        rows: &[VisibleSettingRow],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let hidden = !self
            .list_setting(ids::NOTICES_HIDDEN_QUESTIONS, cx)
            .is_empty();
        let ask = Button::new("settings-ask-again", self.tr("options-ask-again", cx))
            .icon("notices")
            .disabled(!hidden)
            .on_click(cx.listener(|this, _, _, cx| {
                this.clear_list(ids::NOTICES_HIDDEN_QUESTIONS, cx);
            }));
        let frame = RowFrame::plain(
            "hidden-questions",
            self.tr("options-questions-hidden-with-don-t", cx),
        );
        let row = self.render_frame(frame, vec![ask.into_any_element()], window, cx);
        self.rows_with(rows, None, vec![row], window, cx)
    }

    fn clear_list(&mut self, id: &str, cx: &mut Context<Self>) {
        let _ = self.set_setting(id, SettingValue::List(Vec::new()), cx);
        cx.notify();
    }

    pub(crate) fn folders_section(
        &mut self,
        rows: &[VisibleSettingRow],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let folder = self
            .settings
            .read(cx)
            .file_store()
            .map(|store| store.files().folder().display().to_string());
        let extra = folder.map(|folder| {
            let c = ControlColours::active(cx);
            let path = field_frame(FieldLook::default(), &c)
                .flex_1()
                .min_w_0()
                .px(px(FIELD_TEXT_INSET))
                .overflow_hidden()
                .whitespace_nowrap()
                .text_align_by(&folder)
                .child(folder);
            let open = Button::new("settings-open-user-folder", self.tr("options-open", cx))
                .icon("show-in-folder")
                .aria_label(self.tr("options-open-user-folder", cx))
                .on_click(|_, window, cx| {
                    let _ = CommandRegistry::dispatch_global(
                        OPEN_USER_FOLDER,
                        &Value::Null,
                        Some(window),
                        cx,
                    );
                });
            let frame = RowFrame::plain("user-folder", self.tr("options-user-folder", cx));
            self.render_frame(
                frame,
                vec![path.into_any_element(), open.into_any_element()],
                window,
                cx,
            )
        });
        self.rows_with(
            rows,
            Some(ids::FONTS_EXTERNAL_DIRECTORY),
            extra.into_iter().collect(),
            window,
            cx,
        )
    }

    /// Controls drawn after the row's own one.
    pub(crate) fn row_extras(&self, id: &str, cx: &mut Context<Self>) -> Option<AnyElement> {
        let button = match id {
            ids::FONTS_EXTERNAL_DIRECTORY => Button::new(
                "settings-choose-fonts-folder",
                self.tr("options-choose-f13a012b", cx),
            )
            .aria_label(self.tr("options-choose-external-font-folder", cx))
            .on_click(cx.listener(|this, _, _, cx| this.choose_fonts_folder(cx))),
            ids::TRANSLATION_GLOSSARY => Button::new(
                "settings-open-glossary",
                self.tr("options-open-settings-file", cx),
            )
            .on_click(cx.listener(|this, _, _, cx| this.open_settings_file(None, cx))),
            _ => return feature_extra(id, cx),
        };
        Some(button.icon("folder-open").into_any_element())
    }

    fn choose_fonts_folder(&mut self, cx: &mut Context<Self>) {
        let Some(service) = cx.try_global::<FileDialogService>() else {
            return;
        };
        let backend = Arc::clone(service.backend());
        let current = self
            .settings
            .read(cx)
            .text(ids::FONTS_EXTERNAL_DIRECTORY, WindowId::YOURS);
        let start = if current.is_empty() {
            std::env::home_dir().unwrap_or_default()
        } else {
            current.into()
        };
        let title = self.tr("options-choose-external-font-folder", cx);
        let panel = cx.entity().downgrade();
        backend.open_folders(
            OpenFolderRequest {
                role: FileDialogRole::Custom("fonts"),
                prompt_ftl: "options-choose-external-font-folder".into(),
                multiple: false,
                initial_dir: Some(start.clone()),
            },
            start,
            title,
            cx,
            Box::new(move |outcome: FileDialogOutcome, cx: &mut App| {
                let FileDialogOutcome::Selected(paths) = outcome else {
                    return;
                };
                let Some(folder) = paths.first().map(|path| path.display().to_string()) else {
                    return;
                };
                let _ = panel.update(cx, |this, cx| {
                    let _ = this.set_setting(
                        ids::FONTS_EXTERNAL_DIRECTORY,
                        SettingValue::Text(folder),
                        cx,
                    );
                    cx.notify();
                });
            }),
        );
    }

    pub(crate) fn trusted_folders_section(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let c = ControlColours::active(cx);
        let folders = self.list_setting(ids::TRUST_FOLDERS, cx);
        let mut items = vec![
            muted_note(
                self.tr("options-hikarisub-trusts-these-folders-and", cx),
                cx,
            )
            .into_any_element(),
        ];
        if folders.is_empty() {
            items.push(
                div()
                    .ms_for(program_direction(cx), px(INDENT))
                    .text_color(rgba(c.muted))
                    .child(self.tr("options-no-trusted-folders", cx))
                    .into_any_element(),
            );
        }
        for (index, folder) in folders.into_iter().enumerate() {
            let mut args = FluentArgs::new();
            args.set("arg1", folder.clone());
            let description = self.i18n.read(cx).format("options-stop-trusting", &args);
            let removed = folder.clone();
            items.push(
                div()
                    .id(("settings-trusted-folder", index))
                    .ms_for(program_direction(cx), px(INDENT))
                    .flex()
                    .flex_row_for(program_direction(cx))
                    .items_center()
                    .gap(px(8.0))
                    .child(div().flex_1().min_w_0().truncate().child(folder))
                    .child(
                        Button::new(
                            ("settings-untrust-folder", index),
                            self.tr("options-remove", cx),
                        )
                        .aria_label(description)
                        .on_click(
                            cx.listener(move |this, _, _, cx| this.untrust_folder(&removed, cx)),
                        ),
                    )
                    .into_any_element(),
            );
        }
        column(items)
    }

    fn untrust_folder(&mut self, folder: &str, cx: &mut Context<Self>) {
        let mut folders = self.list_setting(ids::TRUST_FOLDERS, cx);
        folders.retain(|trusted| trusted != folder);
        let _ = self.set_setting(ids::TRUST_FOLDERS, SettingValue::List(folders), cx);
        cx.notify();
    }

    pub(crate) fn kept_answers_section(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let kept = !self
            .list_setting(ids::AUTOMATION_DIALOG_ANSWERS, cx)
            .is_empty();
        let clear = Button::new(
            "settings-clear-answers",
            self.tr("options-clear-last-answers-bdf79a67", cx),
        )
        .icon("clear")
        .disabled(!kept)
        .on_click(cx.listener(|this, _, _, cx| {
            let question = Question {
                title: this.text("options-clear-last-answers-9a0f6ba8", cx),
                text: this.text("options-forget-the-answers-given-in", cx),
                detail: Some(this.text("options-repeat-last-run-is-off", cx)),
                action: this.text("options-clear", cx),
            };
            this.ask_first(
                question,
                |this, cx| this.clear_list(ids::AUTOMATION_DIALOG_ANSWERS, cx),
                cx,
            );
        }));
        let mut frame = RowFrame::plain("last-answers", self.tr("options-last-answers", cx));
        frame.note = self.tr("options-presets-are-kept-delete-them", cx);
        self.render_frame(frame, vec![clear.into_any_element()], window, cx)
    }

    /// Whether this copy of HikariSub shows the row at all.
    pub(crate) fn row_offered(&self, id: &str, cx: &App) -> bool {
        match id {
            ids::UPDATER_CHECK_FOR_STABLE => {
                has_stable_only_option(PACKAGE.kind, PACKAGE.aur_channel)
            }
            ids::UPDATER_AUTO_INSTALL => PACKAGE.kind.installs_updates(),
            ids::PRIVACY_ALWAYS_SEND_CRASH_REPORTS => CAN_SEND_REPORTS,
            ids::VIDEO_SUBTITLE_PROVIDER => subtitle_renderers(cx).len() > 1,
            _ => true,
        }
    }

    pub(crate) fn update_checks_section(
        &mut self,
        rows: &[VisibleSettingRow],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let skipped = self
            .settings
            .read(cx)
            .text(ids::UPDATER_SKIPPED_VERSION, WindowId::YOURS);
        let mut extra = Vec::new();
        if !skipped.is_empty() {
            let again = Button::new(
                "settings-offer-again",
                self.tr("options-offer-it-again", cx),
            )
            .icon("check-updates")
            .on_click(cx.listener(|this, _, _, cx| {
                let none = SettingValue::Text(String::new());
                let _ = this.set_setting(ids::UPDATER_SKIPPED_VERSION, none, cx);
                cx.notify();
            }));
            let frame = RowFrame::plain("skipped-version", self.tr("options-skipped-version", cx));
            let version = div().child(skipped).into_any_element();
            extra.push(self.render_frame(
                frame,
                vec![version, again.into_any_element()],
                window,
                cx,
            ));
            extra.push(
                muted_note(self.tr("options-skip-this-version-hides-one", cx), cx)
                    .into_any_element(),
            );
        }
        self.rows_with(rows, None, extra, window, cx)
    }

    pub(crate) fn update_installs_section(
        &mut self,
        rows: &[VisibleSettingRow],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let installs = PACKAGE.kind.installs_updates();
        let text = if installs {
            "options-downloads-the-update-in-the"
        } else if PACKAGE.kind == PackageKind::Arch {
            "options-you-installed-hikarisub-from-the"
        } else {
            "options-this-copy-does-not-install"
        };
        let note = muted_note(self.tr(text, cx), cx)
            .when(installs, |el| {
                el.ms_for(program_direction(cx), px(INDENT)).mt(px(-5.0))
            })
            .into_any_element();
        self.rows_with(rows, None, vec![note], window, cx)
    }

    pub(crate) fn privacy_section(
        &mut self,
        rows: &[VisibleSettingRow],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let link = div()
            .ms_for(program_direction(cx), px(LINK_INDENT))
            .flex()
            .flex_row_for(program_direction(cx))
            .child(
                LinkButton::new("settings-what-is-sent", self.tr("options-what-is-sent", cx))
                    .icon("help")
                    .on_click(|_, _, cx| cx.open_url(WHAT_IS_SENT_URL)),
            )
            .into_any_element();
        let after_usage = rows
            .iter()
            .position(|row| row.id == ids::PRIVACY_USAGE_DATA)
            .map_or(rows.first(), |at| rows.get(at + 1))
            .map(|row| row.id.clone());
        self.rows_with(rows, after_usage.as_deref(), vec![link], window, cx)
    }

    pub(crate) fn cycle_values_section(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let font_px = body_text_px(cx);
        let muted = ControlColours::active(cx).muted;
        let about = div()
            .text_color(rgba(muted))
            .child(self.tr("options-each-cycle-command-steps-the", cx))
            .into_any_element();
        let mut rows = vec![about];
        for (tag, id) in CYCLED_TAGS {
            let values = self.settings.read(cx).text(id, WindowId::YOURS);
            let described = self.tr_with("options-values-for-in-order", tag, cx);
            let input = self.input_for(id, InputKind::Text, &values, window, cx);
            let field = input_frame(&input, false, window, cx)
                .flex_1()
                .child(
                    sized_input(&input, described, font_px, cx)
                        .font_family(hikari_theme::DEFAULT_MONO_FONT_FAMILY),
                )
                .into_any_element();
            let frame = RowFrame::plain(id, tag.into());
            rows.push(self.render_frame(frame, vec![field], window, cx));
        }
        column(rows)
    }

    fn zooms_like_aegisub(&self, cx: &App) -> bool {
        self.settings
            .read(cx)
            .integer(ids::VIDEO_ZOOM_MODEL, WindowId::YOURS)
            == 0
    }

    fn draws_with_libass(&self, cx: &App) -> bool {
        let renderers = subtitle_renderers(cx);
        let chosen = self
            .settings
            .read(cx)
            .text(ids::VIDEO_SUBTITLE_PROVIDER, WindowId::YOURS);
        let chosen = renderers
            .iter()
            .find(|name| **name == chosen)
            .or(renderers.first());
        renderers.len() < 2 || chosen.is_some_and(|name| name == "libass")
    }

    pub(crate) fn row_enabled(&self, id: &str, cx: &App) -> bool {
        match id {
            ids::VIDEO_PREVIEW_SUBTITLES_AT => self.draws_with_libass(cx),
            ids::VIDEO_SCROLL_ACTION
            | ids::VIDEO_CTRL_SCROLL_ACTION
            | ids::VIDEO_SHIFT_SCROLL_ACTION => self.zooms_like_aegisub(cx),
            _ => true,
        }
    }

    pub(crate) fn row_note(&self, row: &VisibleSettingRow, cx: &App) -> SharedString {
        match row.id.as_str() {
            ids::VIDEO_ZOOM_MODEL if self.zooms_like_aegisub(cx) => {
                self.tr("options-middle-drag-pans-a-touchpad", cx)
            }
            ids::VIDEO_ZOOM_MODEL => self.tr("options-the-wheel-zooms-around-the", cx),
            ids::VIDEO_PREVIEW_SUBTITLES_AT if self.draws_with_libass(cx) => {
                self.tr("options-screen-size-draws-subtitles-at", cx)
            }
            ids::VIDEO_PREVIEW_SUBTITLES_AT => self.tr("options-video-resolution-only-with", cx),
            _ => row.description.clone().into(),
        }
    }

    pub(crate) fn video_view_section(
        &mut self,
        rows: &[VisibleSettingRow],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let extra = self
            .zooms_like_aegisub(cx)
            .then(|| muted_note(self.tr("options-a-visual-tool-that-uses", cx), cx))
            .map(IntoElement::into_any_element);
        self.rows_with(
            rows,
            Some(ids::VIDEO_ZOOM_PERCENT),
            extra.into_iter().collect(),
            window,
            cx,
        )
    }

    pub(crate) fn script_resolution_section(
        &mut self,
        rows: &[VisibleSettingRow],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let note = muted_note(self.tr("options-checked-when-a-video-opens", cx), cx);
        self.rows_with(
            rows,
            Some(ids::VIDEO_UNTAGGED_MATRIX_WARNING),
            vec![note.into_any_element()],
            window,
            cx,
        )
    }

    /// Two numbers on one line, in place of a row each.
    fn number_pair(
        &mut self,
        key: &'static str,
        label: &str,
        pair: [&'static str; 2],
        between: Option<&'static str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = ControlColours::active(cx);
        let [first, second] = pair.map(|id| {
            let value = self.settings.read(cx).value(id, WindowId::YOURS);
            let spec = number_spec(id).expect("a number row");
            self.render_control(id, &value, RowControl::Number(spec), window, cx)
        });
        let mut controls = vec![first];
        controls.extend(between.map(|sign| {
            div()
                .text_color(rgba(c.muted))
                .child(sign)
                .into_any_element()
        }));
        controls.push(second);
        let frame = RowFrame::plain(key, self.tr(label, cx));
        self.render_frame(frame, controls, window, cx)
    }

    pub(crate) fn playback_section(
        &mut self,
        rows: &[VisibleSettingRow],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let pair = [ids::AUDIO_LEAD_IN_VALUE, ids::AUDIO_LEAD_OUT_VALUE];
        self.paired_section(
            rows,
            ("lead-in-out", "options-lead-in-and-lead-out"),
            pair,
            None,
            window,
            cx,
        )
    }

    pub(crate) fn conversion_ass_section(
        &mut self,
        rows: &[VisibleSettingRow],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let pair = [
            ids::CONVERT_RESOLUTION_WIDTH,
            ids::CONVERT_RESOLUTION_HEIGHT,
        ];
        self.paired_section(
            rows,
            ("resolution", "options-resolution"),
            pair,
            Some("×"),
            window,
            cx,
        )
    }

    fn paired_section(
        &mut self,
        rows: &[VisibleSettingRow],
        (key, label): (&'static str, &str),
        pair: [&'static str; 2],
        between: Option<&'static str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let paired = |row: &VisibleSettingRow| pair.contains(&row.id.as_str());
        let after = rows
            .iter()
            .rposition(paired)
            .and_then(|at| rows.get(at + 1))
            .map(|row| row.id.clone());
        let line = rows
            .iter()
            .any(paired)
            .then(|| self.number_pair(key, label, pair, between, window, cx));
        let others: Vec<_> = rows.iter().filter(|row| !paired(row)).cloned().collect();
        self.rows_with(
            &others,
            after.as_deref(),
            line.into_iter().collect(),
            window,
            cx,
        )
    }

    pub(crate) fn conversion_timing_section(
        &mut self,
        rows: &[VisibleSettingRow],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let label = self.tr("options-frame-rate", cx);
        let current = self
            .settings
            .read(cx)
            .text(ids::CONVERT_FPS, WindowId::YOURS);
        let input = self.input_for(ids::CONVERT_FPS, InputKind::Text, &current, window, cx);
        let rates = options_conversion_fps();
        let panel = cx.entity().downgrade();
        let combo = EditableComboBox::new(
            "setting-convert.fps",
            &input,
            rates.iter().map(|rate| (*rate).into()).collect(),
        )
        .aria_label(label.clone())
        .on_select(move |index, _, cx| {
            let _ = panel.update(cx, |this, cx| {
                let rate = SettingValue::Text(rates[index].to_owned());
                let _ = this.set_setting(ids::CONVERT_FPS, rate, cx);
                cx.notify();
            });
        });
        let field = div().w(px(FPS_WIDTH)).child(combo).into_any_element();
        let row = self.render_frame(
            RowFrame::plain("frame-rate", label),
            vec![field],
            window,
            cx,
        );
        self.rows_with(
            rows,
            Some(ids::CONVERT_FPS_FROM_VIDEO),
            vec![row],
            window,
            cx,
        )
    }

    pub(crate) fn credits_section(
        &mut self,
        rows: &[VisibleSettingRow],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = ControlColours::active(cx);
        let mut items = vec![
            div()
                .text_color(rgba(c.muted))
                .child(self.tr("project-saving-a-file-writes-the", cx))
                .into_any_element(),
        ];
        for (field, name) in SCRIPT_FIELDS {
            let text_id = format!("scriptProperties.{field}");
            let switch_id = format!("{text_id}On");
            let (text, switch) = (
                rows.iter().find(|row| row.id == text_id),
                rows.iter().find(|row| row.id == switch_id),
            );
            if text.is_none() && switch.is_none() {
                continue;
            }
            items.push(self.credit_row(name, text_id, switch_id, window, cx));
        }
        for row in rows
            .iter()
            .filter(|row| row.id == ids::SCRIPT_PROPERTIES_ASK_FOR_CHANGE)
        {
            items.push(self.render_row(row.clone(), window, cx));
        }
        column(items)
    }

    fn credit_row(
        &mut self,
        name: &str,
        text_id: String,
        switch_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (text, written) = {
            let settings = self.settings.read(cx);
            (
                settings.text(&text_id, WindowId::YOURS),
                settings.boolean(&switch_id, WindowId::YOURS),
            )
        };
        let label = self.tr(name, cx);
        let panel = cx.entity().downgrade();
        let toggled = switch_id.clone();
        let write = CheckBox::new(
            format!("setting-{switch_id}"),
            self.tr("options-write-84819f46", cx),
        )
        .aria_label(self.tr_with("options-write-414bbe13", &label, cx))
        .checked(written)
        .on_toggle(move |on, _, cx| {
            let _ = panel.update(cx, |this, cx| {
                let _ = this.set_setting(&toggled, SettingValue::Bool(on), cx);
            });
        });
        let input = self.input_for(&text_id, InputKind::Text, &text, window, cx);
        let field = input_frame(&input, false, window, cx)
            .flex_1()
            .min_w_0()
            .child(sized_input(&input, label.clone(), body_text_px(cx), cx));
        let mut frame = RowFrame::plain(text_id.clone(), label);
        frame.settings = vec![text_id, switch_id];
        self.render_frame(
            frame,
            vec![write.into_any_element(), field.into_any_element()],
            window,
            cx,
        )
    }

    /// The style catalogues on disk and the styles of the one the conversion uses.
    pub(crate) fn load_style_choices(&mut self, cx: &App) {
        let chosen = self
            .settings
            .read(cx)
            .text(ids::CONVERT_STYLE_CATALOG, WindowId::YOURS);
        if self
            .style_choices
            .as_ref()
            .is_some_and(|choices| choices.chosen == chosen)
        {
            return;
        }
        let Some(folder) = self
            .settings
            .read(cx)
            .file_store()
            .map(|store| store.files().folder().join("catalogs"))
        else {
            return;
        };
        let store = StyleCatalogs::new(folder);
        let styles = store
            .list_in(chosen.as_bytes(), Tier::Mine)
            .unwrap_or_default();
        self.style_choices = Some(StyleChoices {
            catalogues: store
                .names_in_tier(Tier::Mine)
                .iter()
                .map(|name| text_of(name))
                .collect(),
            styles: styles.iter().map(|style| text_of(&style.name)).collect(),
            chosen,
        });
    }

    /// Follows a new catalogue with its first style, as qt-final's `chooseOptionsDialogCatalog` does.
    pub(crate) fn picked(&mut self, id: &str, cx: &mut Context<Self>) {
        if id != ids::CONVERT_STYLE_CATALOG {
            return;
        }
        self.load_style_choices(cx);
        let first = self
            .style_choices
            .as_ref()
            .and_then(|choices| choices.styles.first().cloned());
        if let Some(first) = first {
            let _ = self.set_setting(ids::CONVERT_STYLE, SettingValue::Text(first), cx);
        }
    }

    /// One setting's row or a hand-made one: label or check box, "Changed", note, then controls.
    pub(crate) fn render_frame(
        &mut self,
        frame: RowFrame,
        controls: Vec<AnyElement>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = ControlColours::active(cx);
        let changed = frame
            .settings
            .iter()
            .any(|id| self.modified.contains(id.as_str()));
        let reset = changed.then(|| {
            let settings = frame.settings.clone();
            div()
                .flex()
                .flex_row_for(program_direction(cx))
                .items_center()
                .gap(px(6.0))
                .child(
                    div()
                        .text_color(rgba(c.muted))
                        .child(self.tr("options-changed", cx)),
                )
                .child(
                    hikari_shell::controls::ToolButton::new(
                        format!("settings-reset-{}", frame.key),
                        "restore-default",
                        self.tr("options-reset-to-the-default", cx),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.reset_shown(&settings, cx);
                    })),
                )
        });
        let more = (!frame.settings.is_empty()).then(|| {
            let label = frame.label.clone();
            self.row_menu_button(&frame.key, &frame.settings, label, changed, window, cx)
        });
        let focus = self.row_focus(&frame.key, cx);
        let (head, below) = match frame.inline {
            Some(control) => (
                focus
                    .around_controls(div().min_w_0().child(control), cx)
                    .into_any_element(),
                None,
            ),
            None => (
                div()
                    .line_height(UiFont::label_height(cx))
                    .font_weight(FontWeight::NORMAL)
                    .text_color(rgba(c.text))
                    .child(frame.label)
                    .into_any_element(),
                Some(focus.around_controls(div().mt(px(4.0)).child(row_of(controls, cx)), cx)),
            ),
        };
        let header = div()
            .flex()
            .flex_row_for(program_direction(cx))
            .items_center()
            .gap(px(6.0))
            .child(head)
            .children(reset);
        let body = div()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .child(header)
            .when(!frame.note.is_empty(), |el| {
                el.child(muted_note(frame.note, cx))
            })
            .children(frame.under)
            .children(below)
            .children(more);
        self.render_row_around(frame.key, body, window, cx)
    }
}

fn feature_extra(id: &str, cx: &App) -> Option<AnyElement> {
    let SettingRowExtra {
        note,
        button,
        on_click,
    } = setting_row_extra(id, cx)?;
    let button = Button::new(format!("setting-button-{id}"), button)
        .on_click(move |_, window, cx| on_click(window, cx));
    let row = div()
        .flex()
        .flex_row_for(program_direction(cx))
        .items_center()
        .gap(px(8.0))
        .child(button)
        .child(div().min_w_0().child(note));
    Some(row.into_any_element())
}
