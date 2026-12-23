mod review;
mod window;

use gpui::accesskit::Role;
use gpui::{
    AnyElement, App, Entity, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use hikari_i18n::FluentArgs;
use hikari_settings_import::{ImportStatus, SnapshotError};
use hikari_shell::controls::ComboBox;
use hikari_shell::widgets::icon;
use hikari_shell::{I18nHandle, LocaleDirectionExt as _, active_theme, colour_to_rgba};

pub(crate) use review::{ImportReview, importer};
pub use window::open_settings_import;

use crate::home_view::direction;

const INTERPRETATION_WIDTH: f32 = 200.0;

fn tr(id: &str, cx: &App) -> String {
    cx.global::<I18nHandle>().0.read(cx).get(id).into_owned()
}

fn tr_args(id: &str, args: &[(&str, String)], cx: &App) -> String {
    let mut fluent = FluentArgs::new();
    for (name, value) in args {
        fluent.set(*name, value.clone());
    }
    cx.global::<I18nHandle>().0.read(cx).format(id, &fluent)
}

pub(crate) fn status_text(status: &ImportStatus, cx: &App) -> String {
    let about = |id: &str, name: &String| tr_args(id, &[("arg1", name.clone())], cx);
    let id = match status {
        ImportStatus::Clear => return String::new(),
        ImportStatus::NoSettingsIn(folder) => {
            return about("settings-import-holds-no-legacy-settings-no", folder);
        }
        ImportStatus::Unreadable(SnapshotError::Read(file)) => {
            return about("settings-import-cannot-read", file);
        }
        ImportStatus::Unreadable(SnapshotError::Write) => {
            "settings-import-cannot-write-the-snapshot"
        }
        ImportStatus::NothingFound => "settings-import-nothing-to-import-was-found",
        ImportStatus::Imported => "settings-import-imported-the-settings-take-effect",
        ImportStatus::AlreadyInEffect => "settings-import-nothing-to-import-the-chosen",
        ImportStatus::SourcesChanged => "settings-import-the-legacy-files-changed-since",
        ImportStatus::SettingsChanged => "settings-import-the-current-settings-changed-since",
        ImportStatus::StagingFailed => "settings-import-the-import-could-not-be",
        ImportStatus::NothingToRollBack => "settings-import-there-is-no-earlier-generation",
        ImportStatus::RolledBack => "settings-import-the-settings-before-the-import",
    };
    tr(id, cx)
}

/// `gap` is the space between the icon and `text`.
pub(crate) fn problem_row(
    text: String,
    gap: f32,
    action: Option<AnyElement>,
    window: &Window,
    cx: &App,
) -> AnyElement {
    let danger = active_theme(cx).roles.danger();
    div()
        .flex()
        .flex_row_for(direction(cx))
        .items_start()
        .gap(px(gap))
        .children(
            icon("notice-error", 14.0, danger, danger, window, cx)
                .map(|img| div().mt(px(2.0)).flex_none().child(img)),
        )
        .child(
            div()
                .id("settings-import-problem")
                .role(Role::Alert)
                .aria_label(text.clone())
                .flex_1()
                .min_w_0()
                .text_color(colour_to_rgba(danger))
                .child(text),
        )
        .children(action)
        .into_any_element()
}

/// How files that aren't UTF-8 are read, while the chosen settings have such files.
pub(crate) fn interpretation_row(review: &Entity<ImportReview>, cx: &App) -> Option<AnyElement> {
    let read = review.read(cx);
    if !read.shows_interpretation() {
        return None;
    }
    let choices = [
        "settings-import-choose",
        "settings-import-latin-1-iso-8859-1",
        "settings-import-windows-1252",
    ];
    let name = tr("settings-import-files-that-are-not-utf", cx);
    let current = usize::try_from(read.importer().interpretation()).ok();
    let review = review.clone();
    let choice = ComboBox::new(
        "settings-import-interpretation",
        choices.iter().map(|id| tr(id, cx).into()).collect(),
        current,
    )
    .aria_label(name.clone())
    .min_width(INTERPRETATION_WIDTH)
    .on_select(move |index, _, cx| {
        review.update(cx, |review, cx| review.set_interpretation(index, cx));
    });
    Some(
        div()
            .flex()
            .flex_row_for(direction(cx))
            .items_center()
            .gap(px(8.0))
            .child(name)
            .child(div().flex_none().w(px(INTERPRETATION_WIDTH)).child(choice))
            .into_any_element(),
    )
}
