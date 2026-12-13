use gpui::{
    App, Context, EventEmitter, InteractiveElement as _, IntoElement, MouseButton,
    ParentElement as _, Render, Rgba, SharedString, Styled as _, Subscription, Window, div, px,
    rgba,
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
        let chip_bg = if dark {
            rgba(0x303134FF)
        } else {
            rgba(0xFFFFFFFF)
        };
        let chip_border = if dark {
            rgba(0x5F6368FF)
        } else {
            rgba(0xDADCE0FF)
        };
        let chip_ink = if dark {
            rgba(0xE8EAEDFF)
        } else {
            rgba(0x202124FF)
        };

        let mut row = div()
            .id("searchSuggestions")
            .flex()
            .flex_row_for(dir)
            .flex_wrap()
            .items_center()
            .gap(px(6.0))
            .px(px(8.0))
            .py(px(6.0))
            .rounded(px(8.0))
            .bg(bg);

        if !self.logo_data_url(cx).is_empty() {
            row = row.child(div().id("searchSuggestionsLogo").w(px(18.0)).h(px(18.0)));
        }

        for (index, chip) in self.model.chips.iter().enumerate() {
            let label = SharedString::from(chip.text.clone());
            row = row.child(
                div()
                    .id(("searchSuggestion", index))
                    .px(px(10.0))
                    .py(px(4.0))
                    .rounded(px(999.0))
                    .bg(chip_bg)
                    .border_1()
                    .border_color(chip_border)
                    .text_color(chip_ink)
                    .text_xs()
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _event, _window, cx| {
                            this.activate_chip(index, cx);
                        }),
                    )
                    .child(label),
            );
        }

        row
    }
}
