use gpui::{
    App, ElementId, Entity, IntoElement, RenderOnce, SharedString, TextRun, Window, accesskit, div,
    font, prelude::*, px,
};
use hikari_settings::Tier;
use hikari_theme::IconBridge;

use super::style::{ControlColours, rgba};
use crate::UiFont;
use crate::adapters::I18nEntity;
use crate::i18n_layout::{LocaleDirectionExt as _, program_direction};

const HEIGHT: f32 = 20.0;
const ICON: f32 = 14.0;
const TEXT: f32 = 11.0;
const ICON_SIDE: f32 = 4.0;
const TEXT_SIDE: f32 = 6.0;
const GAP: f32 = 4.0;

fn text_key(tier: Option<Tier>) -> &'static str {
    match tier {
        Some(Tier::Project) => "main-window-project",
        Some(Tier::Mine) => "main-window-yours",
        None => "options-built-in-5ab392f7",
    }
}

/// qt-final's `TierChip`: a 20 px outlined pill naming the tier an item is saved in.
#[derive(IntoElement)]
pub struct TierChip {
    id: ElementId,
    i18n: Entity<I18nEntity>,
    tier: Option<Tier>,
    disabled: bool,
    on_accent: bool,
}

impl TierChip {
    pub fn new(id: impl Into<ElementId>, i18n: &Entity<I18nEntity>, tier: Tier) -> Self {
        Self::of(id, i18n, Some(tier))
    }

    /// Names what comes with HikariSub, such as a built-in skill.
    pub fn built_in(id: impl Into<ElementId>, i18n: &Entity<I18nEntity>) -> Self {
        Self::of(id, i18n, None)
    }

    fn of(id: impl Into<ElementId>, i18n: &Entity<I18nEntity>, tier: Option<Tier>) -> Self {
        Self {
            id: id.into(),
            i18n: i18n.clone(),
            tier,
            disabled: false,
            on_accent: false,
        }
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// How wide the chip of `tier` is.
    pub fn width(i18n: &Entity<I18nEntity>, tier: Tier, window: &Window, cx: &App) -> f32 {
        let text: SharedString = i18n.read(cx).get(text_key(Some(tier))).into_owned().into();
        let run = TextRun {
            len: text.len(),
            font: font(UiFont::current(cx).family),
            ..Default::default()
        };
        let text = (window.text_system())
            .shape_line(text, px(TEXT), &[run], None)
            .width()
            .ceil();
        2.0 + ICON_SIDE + ICON + GAP + f32::from(text) + TEXT_SIDE
    }

    /// Draws for a row filled with the accent colour.
    pub fn on_accent(mut self, on_accent: bool) -> Self {
        self.on_accent = on_accent;
        self
    }
}

impl RenderOnce for TierChip {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = ControlColours::active(cx);
        let role = match self.tier {
            Some(Tier::Project) => "project",
            Some(Tier::Mine) => "mine",
            None => "builtin-script",
        };
        let text = self.i18n.read(cx).get(text_key(self.tier)).into_owned();
        let project = self.tier == Some(Tier::Project);
        let (border, ink, icon_ink, icon_accent) = if self.disabled {
            (c.disabled, c.disabled, c.disabled, c.disabled)
        } else if self.on_accent {
            (c.on_accent, c.on_accent, c.on_accent, c.on_accent)
        } else if project {
            (c.accent, c.accent, c.text, c.accent)
        } else {
            (c.line, c.text, c.text, c.accent)
        };
        let icon = IconBridge::try_global(cx).and_then(|bridge| {
            bridge.icon_element(role, px(ICON), icon_ink, icon_accent, false, window)
        });
        let dir = program_direction(cx);
        let chip = if dir.is_rtl() {
            div().pr(px(ICON_SIDE)).pl(px(TEXT_SIDE))
        } else {
            div().pl(px(ICON_SIDE)).pr(px(TEXT_SIDE))
        };
        chip.id(self.id)
            .role(accesskit::Role::Label)
            .aria_label(text.clone())
            .flex()
            .flex_row_for(dir)
            .items_center()
            .flex_shrink_0()
            .h(px(HEIGHT))
            .gap(px(GAP))
            .rounded(px(HEIGHT / 2.0))
            .border_1()
            .border_color(rgba(border))
            .text_size(px(TEXT))
            .text_color(rgba(ink))
            .children(icon)
            .child(text)
    }
}
