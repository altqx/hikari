use gpui::{
    App, Context, EventEmitter, InteractiveElement as _, IntoElement, ParentElement as _, Render,
    Rgba, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Window, div,
    px, rgba,
};
use hikari_ai::cited_answer::{
    SearchSuggestionChipView, SearchSuggestionsViewModel, search_suggestions_view,
};
use hikari_shell::{
    I18nHandle, LayoutDirection, LocaleChanged, LocaleDirectionExt as _, active_theme,
};
use hikari_theme::ThemeType;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchSuggestionActivated {
    pub url: String,
}

pub struct SearchSuggestionsView {
    model: SearchSuggestionsViewModel,
    _i18n_sub: Option<Subscription>,
}

impl EventEmitter<SearchSuggestionActivated> for SearchSuggestionsView {}

impl SearchSuggestionsView {
    pub fn from_html(html: &str) -> Self {
        Self {
            model: search_suggestions_view(html),
            _i18n_sub: None,
        }
    }

    pub fn from_model(model: SearchSuggestionsViewModel) -> Self {
        Self {
            model,
            _i18n_sub: None,
        }
    }

    pub fn set_html(&mut self, html: &str, cx: &mut Context<Self>) {
        self.model = search_suggestions_view(html);
        cx.notify();
    }

    pub fn model(&self) -> &SearchSuggestionsViewModel {
        &self.model
    }

    pub fn chips(&self) -> &[SearchSuggestionChipView] {
        &self.model.chips
    }

    pub fn is_empty(&self) -> bool {
        self.model.is_empty()
    }

    pub fn logo_data_url(&self, cx: &App) -> &str {
        if is_dark_theme(cx) {
            if self.model.dark_logo_data_url.is_empty() {
                &self.model.light_logo_data_url
            } else {
                &self.model.dark_logo_data_url
            }
        } else if self.model.light_logo_data_url.is_empty() {
            &self.model.dark_logo_data_url
        } else {
            &self.model.light_logo_data_url
        }
    }

    pub fn surface_rgb(cx: &App) -> (u8, u8, u8) {
        SearchSuggestionsViewModel::surface_color_rgb(is_dark_theme(cx))
    }

    pub fn surface_rgba(cx: &App) -> Rgba {
        let (r, g, b) = Self::surface_rgb(cx);
        rgba((u32::from(r) << 24) | (u32::from(g) << 16) | (u32::from(b) << 8) | 0xFF)
    }

    pub fn activate_chip(&mut self, index: usize, cx: &mut Context<Self>) -> bool {
        let Some(chip) = self.model.chips.get(index) else {
            return false;
        };
        cx.emit(SearchSuggestionActivated {
            url: chip.url.clone(),
        });
        true
    }
}

fn is_dark_theme(cx: &App) -> bool {
    matches!(
        active_theme(cx).theme_type,
        ThemeType::Dark | ThemeType::HighContrastDark
    )
}

fn logo_image(data_url: &str) -> Option<std::sync::Arc<gpui::Image>> {
    let (_, b64) = data_url.split_once(";base64,")?;
    let bytes = hikari_base64::decode(b64.as_bytes())?;
    Some(std::sync::Arc::new(gpui::Image::from_bytes(
        gpui::ImageFormat::Svg,
        bytes,
    )))
}

impl Render for SearchSuggestionsView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self._i18n_sub.is_none()
            && let Some(i18n) = cx.try_global::<I18nHandle>().map(|h| h.0.clone())
        {
            self._i18n_sub = Some(cx.subscribe(&i18n, |_, _, _: &LocaleChanged, cx| cx.notify()));
        }
        if self.model.is_empty() {
            return div().id("searchSuggestionsEmpty");
        }
        let dir = cx
            .try_global::<I18nHandle>()
            .map(|h| h.0.read(cx).direction())
            .unwrap_or(LayoutDirection::Ltr);
        let dark = is_dark_theme(cx);
        let bg = Self::surface_rgba(cx);
        let border = if dark {
            rgba(0xFFFFFF26)
        } else {
            rgba(0x0000000F)
        };
        let chip_bg = if dark {
            rgba(0x2C2C2CFF)
        } else {
            rgba(0xFFFFFFFF)
        };
        let chip_hover = if dark {
            rgba(0x353536FF)
        } else {
            rgba(0xF2F2F2FF)
        };
        let chip_down = if dark {
            rgba(0x464849FF)
        } else {
            rgba(0xD8D8D8FF)
        };
        let chip_border = if dark {
            rgba(0x3C4043FF)
        } else {
            rgba(0xD2D2D2FF)
        };
        let chip_border_down = if dark {
            rgba(0x53575BFF)
        } else {
            rgba(0xB6B6B6FF)
        };
        let chip_ink = if dark {
            rgba(0xFFFFFFFF)
        } else {
            rgba(0x5E5E5EFF)
        };

        let mut chips = div()
            .id("searchSuggestionsCarousel")
            .flex_1()
            .min_w_0()
            .ml(px(4.0))
            .overflow_x_scroll()
            .flex()
            .flex_row_for(dir)
            .items_center();
        for (index, chip) in self.model.chips.iter().enumerate() {
            let label = SharedString::from(chip.text.clone());
            chips = chips.child(
                div()
                    .id(("searchSuggestion_", index))
                    .flex_shrink_0()
                    .mx(px(8.0))
                    .px(px(24.0))
                    .py(px(5.0))
                    .h(px(30.0))
                    .flex()
                    .items_center()
                    .rounded(px(16.0))
                    .bg(chip_bg)
                    .border_1()
                    .border_color(chip_border)
                    .text_color(chip_ink)
                    .font_family("Roboto")
                    .text_size(px(14.0))
                    .line_height(px(20.0))
                    .cursor_pointer()
                    .hover(move |s| s.bg(chip_hover))
                    .active(move |s| s.bg(chip_down).border_color(chip_border_down))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.activate_chip(index, cx);
                    }))
                    .child(label),
            );
        }
        let mut strip = div()
            .id("searchSuggestions")
            .w_full()
            .h(px(48.0))
            .flex()
            .flex_row_for(dir)
            .items_center()
            .rounded(px(8.0))
            .bg(bg)
            .border_1()
            .border_color(border);
        let logo = logo_image(self.logo_data_url(cx));
        strip = strip.child(
            div()
                .id("searchSuggestionsLogo")
                .ml(px(12.0))
                .size(px(18.0))
                .flex_shrink_0()
                .children(logo.map(|image| gpui::img(image).size(px(18.0)))),
        );
        strip.child(chips)
    }
}
