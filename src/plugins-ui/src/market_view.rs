use std::rc::Rc;
use std::sync::Arc;

use gpui::accesskit::Role;
use gpui::{
    AnyElement, App, AppContext as _, Context, Div, Entity, FocusHandle, FontWeight, KeyDownEvent,
    ObjectFit, Render, RenderImage, Rgba, ScrollHandle, ScrollStrategy, SharedString,
    StyledImage as _, Subscription, UniformListScrollHandle, Window, div, img, prelude::*, px,
    uniform_list,
};
use gpui_component::input::{InputEvent, InputState};
use hikari_shell::controls::{Button, ComboBox, LinkButton, ScrollBar, TextField, with_tooltip};
use hikari_shell::{
    EmptyStateView, LayoutDirection, LocaleDirectionExt as _, active_theme, colour_to_rgba,
    program_direction,
};
use hikari_theme::{IconBridge, IconColours, ThemeMetrics, TypeRole, UiFontStyled as _};

use crate::installing::text;
use crate::manifest_text::say;
use crate::market::{MarketStatus, Marketplace};
use crate::market_client::MediaKind;
use crate::marketplace::{MarketAction, ShownListing};

const ROW_HEIGHT: f32 = 52.0;
const FACT_HEIGHT: f32 = 20.0;

pub(crate) fn t(cx: &App, id: &str, args: &[&str]) -> SharedString {
    text(cx, |i18n| say(i18n, id, args))
        .unwrap_or_default()
        .into()
}

#[derive(Clone, Copy)]
pub(crate) struct Colours {
    pub(crate) text: Rgba,
    pub(crate) muted: Rgba,
    pub(crate) line: Rgba,
    pub(crate) field: Rgba,
    pub(crate) hover: Rgba,
    pub(crate) select: Rgba,
    pub(crate) accent: Rgba,
    pub(crate) warning: Rgba,
    pub(crate) danger: Rgba,
}

impl Colours {
    pub(crate) fn active(cx: &App) -> Self {
        let roles = active_theme(cx).roles;
        Self {
            text: colour_to_rgba(roles.text()),
            muted: colour_to_rgba(roles.muted()),
            line: colour_to_rgba(roles.line()),
            field: colour_to_rgba(roles.field()),
            hover: colour_to_rgba(roles.hover()),
            select: colour_to_rgba(roles.select()),
            accent: colour_to_rgba(roles.accent()),
            warning: colour_to_rgba(roles.warning()),
            danger: colour_to_rgba(roles.danger()),
        }
    }
}

pub(crate) fn icon(role: &str, side: f32, window: &Window, cx: &App) -> Option<AnyElement> {
    let roles = active_theme(cx).roles;
    let bridge = IconBridge::try_global(cx)?;
    let icon = bridge.icon_element(role, px(side), roles.text(), roles.accent(), false, window)?;
    Some(icon.into_any_element())
}

/// A plugin's own icon, or the general one if it has none.
pub(crate) fn plugin_picture(
    picture: Option<Arc<RenderImage>>,
    side: f32,
    window: &Window,
    cx: &App,
) -> AnyElement {
    let frame = div()
        .flex_none()
        .size(px(side))
        .flex()
        .items_center()
        .justify_center();
    match picture {
        Some(picture) => frame.child(img(picture).size(px(side)).object_fit(ObjectFit::Contain)),
        None => frame.children(icon("plugins", side.min(24.0), window, cx)),
    }
    .into_any_element()
}

pub(crate) fn badge(
    role: &str,
    label: SharedString,
    colour: Rgba,
    window: &Window,
    cx: &App,
) -> AnyElement {
    div()
        .flex_none()
        .flex()
        .flex_row_for(program_direction(cx))
        .items_center()
        .gap(px(3.0))
        .children(icon(role, 12.0, window, cx))
        .child(
            div()
                .type_role(TypeRole::CAPTION, cx)
                .text_color(colour)
                .child(label),
        )
        .into_any_element()
}

pub(crate) fn heading(label: SharedString) -> AnyElement {
    div()
        .pt(px(6.0))
        .font_weight(FontWeight::BOLD)
        .child(label)
        .into_any_element()
}

/// A mark over the edge where a row of the list begins.
pub(crate) fn chosen_mark(c: Colours, dir: LayoutDirection) -> Div {
    let mark = div().absolute().top_0().w(px(3.0)).h_full().bg(c.accent);
    if dir.is_rtl() {
        mark.right_0()
    } else {
        mark.left_0()
    }
}

/// The scroll bar over the edge where the rows of a list end.
pub(crate) fn list_bar(bar: ScrollBar, dir: LayoutDirection) -> Div {
    let edge = div().absolute().top_0().bottom_0().child(bar);
    if dir.is_rtl() {
        edge.left_0()
    } else {
        edge.right_0()
    }
}

/// Padding for the edges where text begins and ends.
pub(crate) fn text_padding(el: Div, start: f32, end: f32, dir: LayoutDirection) -> Div {
    let (left, right) = if dir.is_rtl() {
        (end, start)
    } else {
        (start, end)
    };
    el.pl(px(left)).pr(px(right))
}

pub(crate) struct MarketView {
    market: Entity<Marketplace>,
    search: Entity<InputState>,
    category: Option<String>,
    chosen: Option<String>,
    rows: UniformListScrollHandle,
    details: ScrollHandle,
    focus: FocusHandle,
    _subscriptions: [Subscription; 2],
}

impl MarketView {
    pub fn new(market: Entity<Marketplace>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let hint = t(cx, "plugins-search-plugins", &[]);
        let search = cx.new(|cx| InputState::new(window, cx).placeholder(hint));
        let subscriptions = [
            cx.observe(&market, |_, _, cx| cx.notify()),
            cx.subscribe(&search, |_, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            }),
        ];
        Self {
            market,
            search,
            category: None,
            chosen: None,
            rows: UniformListScrollHandle::new(),
            details: ScrollHandle::new(),
            focus: cx.focus_handle(),
            _subscriptions: subscriptions,
        }
    }

    /// Fetches the marketplace unless it is there already.
    pub fn open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.market.update(cx, |market, cx| {
            if matches!(
                market.status(),
                MarketStatus::Idle | MarketStatus::Failed(_)
            ) {
                market.refresh(cx);
            }
        });
        let list = self.focus.clone();
        window.defer(cx, move |window, cx| window.focus(&list, cx));
    }

    pub fn show(
        &mut self,
        search: String,
        category: String,
        listing: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.search
            .update(cx, |state, cx| state.set_value(search, window, cx));
        self.category = Some(category).filter(|wanted| !wanted.is_empty());
        if listing.is_some() {
            self.chosen = listing;
        }
        self.open(window, cx);
        cx.notify();
    }

    fn found(&self, cx: &App) -> Vec<ShownListing> {
        let search = self.search.read(cx).value();
        self.market
            .read(cx)
            .listings()
            .iter()
            .filter(|listing| listing.matches(&search, self.category.as_deref()))
            .cloned()
            .collect()
    }

    fn choose(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.chosen.as_deref() != Some(id) {
            self.chosen = Some(id.to_owned());
            self.details.set_offset(gpui::point(px(0.0), px(0.0)));
        }
        cx.notify();
    }

    fn move_choice(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let found = self.found(cx);
        let at = found
            .iter()
            .position(|listing| Some(&listing.id) == self.chosen.as_ref());
        let next = match event.keystroke.key.as_str() {
            "up" => at.and_then(|at| at.checked_sub(1)),
            "down" => Some(at.map_or(0, |at| at + 1)),
            _ => return,
        };
        cx.stop_propagation();
        if let Some((index, listing)) = next.and_then(|next| Some((next, found.get(next)?))) {
            self.choose(&listing.id, cx);
            self.rows.scroll_to_item(index, ScrollStrategy::Nearest);
        }
    }

    fn picture(
        &self,
        listing: &ShownListing,
        side: f32,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let kind = MediaKind::Icon(IconColours::from_theme(&active_theme(cx)));
        let picture = self
            .market
            .update(cx, |market, cx| market.media(&listing.icon, kind, cx));
        plugin_picture(picture, side, window, cx)
    }

    fn row(
        &self,
        index: usize,
        listing: &ShownListing,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = Colours::active(cx);
        let chosen = self.chosen.as_ref() == Some(&listing.id);
        let dir = program_direction(cx);
        let row = div().flex().flex_row_for(dir).items_center();
        let mut title = row.gap(px(6.0)).child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .child(listing.name.clone()),
        );
        if listing.official {
            let mark = div()
                .id(("marketOfficial", index))
                .flex_none()
                .children(icon("plugin-official", 14.0, window, cx));
            let name = t(cx, "plugins-by-hikarisub", &[]);
            title = title.child(with_tooltip(mark, Some(name)));
        }
        if listing.unrestricted {
            let label = t(cx, "plugins-full-trust", &[]);
            title = title.child(badge("plugin-full-access", label, c.warning, window, cx));
        }
        let state = match listing.action {
            MarketAction::Installed => Some("plugins-installed-4005b21d"),
            MarketAction::Update => Some("plugins-update"),
            _ => None,
        };
        let id = listing.id.clone();
        div()
            .id(("marketRow", index))
            .role(Role::ListItem)
            .aria_label(listing.name.clone())
            .aria_selected(chosen)
            .relative()
            .w_full()
            .h(px(ROW_HEIGHT))
            .px(px(8.0))
            .flex()
            .flex_row_for(dir)
            .items_center()
            .gap(px(8.0))
            .cursor_pointer()
            .when(chosen, |row| row.bg(c.select).child(chosen_mark(c, dir)))
            .when(!chosen, |row| row.hover(move |s| s.bg(c.hover)))
            .child(self.picture(listing, 32.0, window, cx))
            .child(
                div().flex_1().min_w_0().child(title).child(
                    div()
                        .truncate()
                        .type_role(TypeRole::SMALL, cx)
                        .text_color(c.muted)
                        .child(listing.summary.clone()),
                ),
            )
            .children(state.map(|state| {
                div()
                    .flex_none()
                    .type_role(TypeRole::SMALL, cx)
                    .text_color(c.muted)
                    .child(t(cx, state, &[]))
            }))
            .on_click(cx.listener(move |this, _, window, cx| {
                window.focus(&this.focus, cx);
                this.choose(&id, cx);
            }))
            .into_any_element()
    }

    fn empty_list(&self, cx: &Context<Self>) -> EmptyStateView {
        let market = self.market.read(cx);
        let text = match market.status() {
            MarketStatus::Failed(why) => {
                let market = self.market.clone();
                let retry = Button::new("marketRetry", t(cx, "plugins-try-again", &[]))
                    .icon("restart")
                    .on_click(move |_, _, cx| {
                        market.update(cx, |market, cx| market.refresh(cx));
                    });
                return EmptyStateView::new(why.clone())
                    .with_icon("notice-error")
                    .with_button(retry);
            }
            MarketStatus::Loading => "plugins-loading-the-marketplace",
            _ if market.listings().is_empty() => "plugins-the-marketplace-lists-no-plugins",
            _ => "plugins-no-plugin-matches-the-search",
        };
        EmptyStateView::new(t(cx, text, &[])).with_icon("plugins")
    }

    fn list(&self, found: Rc<Vec<ShownListing>>, c: Colours, cx: &mut Context<Self>) -> AnyElement {
        let frame = div()
            .id("marketList")
            .role(Role::List)
            .aria_label(t(cx, "plugins-marketplace-plugins", &[]))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, event, _, cx| this.move_choice(event, cx)))
            .relative()
            .flex_basis(px(0.0))
            .flex_grow(2.0)
            .min_h(px(ROW_HEIGHT))
            .bg(c.field)
            .border_1()
            .border_color(c.line);
        if found.is_empty() {
            return frame.child(self.empty_list(cx)).into_any_element();
        }
        let count = found.len();
        let rows = uniform_list(
            "marketRows",
            count,
            cx.processor(move |this, range: std::ops::Range<usize>, window, cx| {
                range
                    .map(|index| this.row(index, &found[index], window, cx))
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(&self.rows)
        .size_full();
        let handle = self.rows.0.borrow().base_handle.clone();
        frame
            .child(rows)
            .child(list_bar(
                ScrollBar::vertical("marketListBar", &handle),
                program_direction(cx),
            ))
            .into_any_element()
    }

    fn action(&self, listing: &ShownListing, window: &Window, cx: &App) -> Option<AnyElement> {
        let c = Colours::active(cx);
        let downloading = self.market.read(cx).downloading();
        let label = match listing.action {
            MarketAction::Installed => {
                return Some(
                    div()
                        .flex_none()
                        .flex()
                        .flex_row_for(program_direction(cx))
                        .items_center()
                        .gap(px(4.0))
                        .children(icon("plugin-installed", 16.0, window, cx))
                        .child(div().text_color(c.muted).child(t(
                            cx,
                            "plugins-installed-4005b21d",
                            &[],
                        )))
                        .into_any_element(),
                );
            }
            MarketAction::Incompatible | MarketAction::Unavailable => return None,
            _ if downloading == Some(&listing.id) => t(cx, "plugins-downloading-f881517a", &[]),
            MarketAction::Update => t(cx, "plugins-update-to", &[&listing.version]),
            MarketAction::Install => t(cx, "plugins-install-ee473786", &[]),
        };
        let market = self.market.clone();
        let id = listing.id.clone();
        let button = Button::new("marketInstall", label)
            .primary()
            .disabled(downloading.is_some())
            .on_click(move |_, _, cx| market.update(cx, |market, cx| market.download(&id, cx)));
        Some(button.into_any_element())
    }

    fn screenshots(&self, listing: &ShownListing, cx: &mut Context<Self>) -> Option<AnyElement> {
        if listing.screenshots.is_empty() {
            return None;
        }
        let c = Colours::active(cx);
        let dir = program_direction(cx);
        let radius = px(ThemeMetrics::RADIUS);
        let mut shots = div().flex().flex_row_for(dir).flex_wrap().gap(px(8.0));
        for (index, shot) in listing.screenshots.iter().enumerate() {
            let picture = self.market.update(cx, |market, cx| {
                market.media(&shot.url, MediaKind::Screenshot, cx)
            });
            let frame = div()
                .id(("marketScreenshot", index))
                .role(Role::Image)
                .aria_label(shot.caption.clone())
                .w(px(200.0))
                .h(px(112.0))
                .rounded(radius)
                .overflow_hidden()
                .bg(c.field)
                .border_1()
                .border_color(c.line)
                .children(picture.map(|picture| {
                    img(picture)
                        .size_full()
                        .rounded(radius)
                        .object_fit(ObjectFit::Contain)
                }));
            shots = shots.child(frame);
        }
        Some(shots.into_any_element())
    }

    fn facts(&self, listing: &ShownListing, c: Colours, cx: &App) -> AnyElement {
        let dir = program_direction(cx);
        let fact = |text: SharedString| div().h(px(FACT_HEIGHT)).truncate().child(text);
        let mut names = div().flex_none().text_color(c.muted);
        let mut values = div().flex_1().min_w_0();
        if let Some(needs) = &listing.needs {
            names = names.child(fact(t(cx, "plugins-needs", &[])));
            values = values.child(fact(t(cx, "plugins-hikarisub-or-later", &[needs])));
        }
        names = names
            .child(fact(t(cx, "plugins-licence", &[])))
            .child(fact(t(cx, "plugins-updated", &[])))
            .child(fact(t(cx, "plugins-source", &[])));
        values = values
            .child(fact(listing.license.clone().into()))
            .child(fact(listing.published.clone().into()));
        if let Some(shown) = listing.repo.strip_prefix("https://") {
            let repo = listing.repo.clone();
            let link = LinkButton::new("marketSource", shown.to_owned())
                .icon("open-link")
                .on_click(move |_, _, cx| cx.open_url(&repo));
            let row = div().h(px(FACT_HEIGHT)).flex().flex_row_for(dir);
            values = values.child(row.items_center().child(link));
        }
        div()
            .pt(px(6.0))
            .flex()
            .flex_row_for(dir)
            .gap(px(16.0))
            .child(names)
            .child(values)
            .into_any_element()
    }

    fn listing(
        &self,
        listing: &ShownListing,
        c: Colours,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let dir = program_direction(cx);
        let mut badges = div()
            .flex()
            .flex_row_for(dir)
            .flex_wrap()
            .items_center()
            .gap_x(px(6.0))
            .child(
                div()
                    .text_size(px(15.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(listing.name.clone()),
            );
        if listing.official {
            let label = t(cx, "plugins-by-hikarisub", &[]);
            badges = badges.child(badge("plugin-official", label, c.accent, window, cx));
        }
        if listing.unrestricted {
            let label = t(cx, "plugins-full-trust", &[]);
            badges = badges.child(badge("plugin-full-access", label, c.warning, window, cx));
        }
        let by = format!("{} · {}", listing.author_name, listing.version);
        let refusal = match listing.action {
            MarketAction::Unavailable => {
                Some(t(cx, "plugins-not-available-for-this-computer", &[]))
            }
            MarketAction::Incompatible => {
                let needs = listing.needs.as_deref().unwrap_or_default();
                Some(t(cx, "plugins-it-needs-hikarisub-or-later", &[needs]))
            }
            _ => None,
        };
        let description = if listing.description.is_empty() {
            listing.summary.clone()
        } else {
            listing.description.clone()
        };
        let permissions = if listing.permissions.is_empty() {
            vec![t(cx, "plugins-nothing-beyond-the-basics-no", &[])]
        } else {
            let lines = listing.permissions.iter();
            lines.map(|line| line.clone().into()).collect()
        };
        let mut details = text_padding(div(), 0.0, ScrollBar::THICKNESS + 2.0, dir)
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(
                div()
                    .flex()
                    .flex_row_for(dir)
                    .items_center()
                    .gap(px(10.0))
                    .child(self.picture(listing, 48.0, window, cx))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(badges)
                            .child(div().truncate().text_color(c.muted).child(by)),
                    ),
            )
            .children(
                self.action(listing, window, cx)
                    .map(|a| div().flex().flex_row_for(dir).child(a)),
            )
            .children(refusal.map(|why| div().text_color(c.danger).child(why)))
            .child(description)
            .children(self.screenshots(listing, cx))
            .child(heading(t(cx, "plugins-permissions", &[])))
            .children(permissions.into_iter().map(|line| format!("• {line}")))
            .child(div().text_color(c.muted).child(t(
                cx,
                "plugins-every-plugin-can-read-and",
                &[],
            )));
        if !listing.changelog.is_empty() {
            details = details
                .child(heading(t(cx, "plugins-what-s-new-in", &[&listing.version])))
                .child(listing.changelog.clone());
        }
        details.child(self.facts(listing, c, cx)).into_any_element()
    }

    fn filters(&self, cx: &mut Context<Self>) -> AnyElement {
        let categories = self.market.read(cx).categories().clone();
        let mut items = vec![t(cx, "plugins-all-categories", &[])];
        items.extend(categories.iter().cloned().map(SharedString::from));
        let current = self
            .category
            .as_ref()
            .and_then(|category| categories.iter().position(|c| c == category))
            .map_or(0, |index| index + 1);
        let this = cx.entity().downgrade();
        let list = self.focus.clone();
        div()
            .flex()
            .flex_row_for(program_direction(cx))
            .gap(px(6.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .on_key_down(move |event: &KeyDownEvent, window, cx| {
                        if event.keystroke.key == "down" {
                            window.focus(&list, cx);
                        }
                    })
                    .child(TextField::new("marketSearch", &self.search).aria_label(t(
                        cx,
                        "plugins-search-plugins",
                        &[],
                    ))),
            )
            .child(
                ComboBox::new("marketCategory", items, Some(current))
                    .aria_label(t(cx, "plugins-category", &[]))
                    .on_select(move |index, _, cx| {
                        let category = index
                            .checked_sub(1)
                            .and_then(|index| categories.get(index).cloned());
                        let _ = this.update(cx, |this, cx| {
                            this.category = category;
                            cx.notify();
                        });
                    }),
            )
            .into_any_element()
    }
}

impl Render for MarketView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = Colours::active(cx);
        let market = self.market.read(cx);
        if *market.status() == MarketStatus::Ready {
            let known = |category: &String| market.categories().contains(category);
            self.category = self.category.take().filter(known);
        }
        let found = Rc::new(self.found(cx));
        if self.chosen.is_none() {
            self.chosen = found.first().map(|listing| listing.id.clone());
        }
        let listings = self.market.read(cx).listings().clone();
        let chosen = listings
            .iter()
            .find(|listing| Some(&listing.id) == self.chosen.as_ref());
        let details = chosen.map(|listing| {
            div()
                .relative()
                .flex_basis(px(0.0))
                .flex_grow(3.0)
                .min_h_0()
                .child(
                    div()
                        .id("marketDetails")
                        .size_full()
                        .overflow_y_scroll()
                        .track_scroll(&self.details)
                        .child(self.listing(listing, c, window, cx)),
                )
                .child(list_bar(
                    ScrollBar::vertical("marketDetailsBar", &self.details),
                    program_direction(cx),
                ))
        });
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .gap(px(ThemeMetrics::SPACING[1]))
            .text_align_for(program_direction(cx))
            .text_color(c.text)
            .child(self.filters(cx))
            .child(self.list(found, c, cx))
            .children(details)
    }
}
