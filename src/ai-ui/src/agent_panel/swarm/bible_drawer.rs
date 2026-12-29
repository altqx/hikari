use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use gpui::{
    AnyElement, App, ClickEvent, Context, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Window,
    accesskit, div, prelude::FluentBuilder as _, px,
};
use hikari_ai::agent_controller::AgentController;
use hikari_ai::swarm::{
    HonyaBibleEntry, HonyaCharacterEntry, HonyaTermPolicy, SwarmCommand, SwarmSnapshot,
};
use hikari_i18n::FluentArgs;
use hikari_shell::controls::{Button, ButtonKind, ToolButton};
use hikari_shell::{
    LocaleDirectionExt as _, ToastHandle, ToastLevel, active_theme, colour_to_rgba,
    panel_padding_px, program_direction,
};
use hikari_theme::{Colour, ThemeMetrics, TypeRole, UiFontStyled as _};

use super::keyboard_button;
use super::overview::SwarmOverviewView;
use crate::agent_panel::threads::chip;
use crate::direction::flow_row;
use crate::widgets::hairline;
use crate::{tr_cx, tr_fmt_cx};

const LOCK_TOAST_TTL: Duration = Duration::from_secs(6);

pub type HonyaLockCb = Arc<dyn Fn(&HonyaBibleEntry, &mut App) + Send + Sync>;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum BibleFilter {
    #[default]
    All,
    Conflicts,
    Glossary,
    Characters,
}

#[derive(Default)]
pub struct HonyaBibleDrawerState {
    open: bool,
    user_toggled: bool,
    filter: BibleFilter,
    lock_cb: Option<HonyaLockCb>,
    project_terms: Vec<HonyaBibleEntry>,
    project_characters: Vec<HonyaCharacterEntry>,
}

impl HonyaBibleDrawerState {
    pub fn new(open: bool) -> Self {
        Self {
            open,
            user_toggled: false,
            filter: BibleFilter::All,
            lock_cb: None,
            project_terms: Vec::new(),
            project_characters: Vec::new(),
        }
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn set_open(&mut self, open: bool) {
        self.open = open;
    }

    pub fn user_toggled(&self) -> bool {
        self.user_toggled
    }

    pub fn sync_default_open_for_studio(&mut self, is_studio: bool) -> bool {
        if self.user_toggled {
            return false;
        }
        if self.open != is_studio {
            self.open = is_studio;
            return true;
        }
        false
    }

    pub fn toggle(&mut self) {
        self.user_toggled = true;
        self.open = !self.open;
    }

    pub fn refresh_project_bible(&mut self, controller: &AgentController) {
        let (terms, characters) = controller.read_project_honya_bible();
        self.project_terms = terms;
        self.project_characters = characters;
    }

    pub fn filter(&self) -> BibleFilter {
        self.filter
    }

    pub fn set_filter(&mut self, filter: BibleFilter) {
        self.filter = filter;
    }

    pub fn set_lock_callback(&mut self, cb: HonyaLockCb) {
        self.lock_cb = Some(cb);
    }

    pub fn lock_term(
        &mut self,
        controller: &AgentController,
        swarm_id: &str,
        entry: &HonyaBibleEntry,
        cx: &mut App,
    ) -> HonyaBibleEntry {
        let mut locked = entry.clone();
        locked.policy = HonyaTermPolicy::Locked;
        locked.conflict = false;
        let _ = controller.send_swarm_command(
            swarm_id,
            SwarmCommand::UpdateHonyaTerm {
                entry: locked.clone(),
            },
        );
        if controller.persist_honya_locked_term(&locked).is_ok() {
            self.refresh_project_bible(controller);
        } else if let Some(toasts) = cx.try_global::<ToastHandle>().map(|h| h.0.clone()) {
            let message = tr_cx(cx, "agent-swarm-bible-lock-failed");
            toasts.update(cx, |host, cx| {
                host.push(ToastLevel::Warning, message, Some(LOCK_TOAST_TTL), cx);
            });
        }
        if let Some(cb) = &self.lock_cb {
            cb(&locked, cx);
        }
        locked
    }

    pub fn merged_entries_cached(
        &self,
        snapshot: &SwarmSnapshot,
    ) -> (Vec<HonyaBibleEntry>, Vec<HonyaCharacterEntry>) {
        Self::merge_entries(&self.project_terms, &self.project_characters, snapshot)
    }

    pub fn merged_entries(
        controller: &AgentController,
        snapshot: &SwarmSnapshot,
    ) -> (Vec<HonyaBibleEntry>, Vec<HonyaCharacterEntry>) {
        let (project_terms, project_chars) = controller.read_project_honya_bible();
        Self::merge_entries(&project_terms, &project_chars, snapshot)
    }

    fn merge_entries(
        project_terms: &[HonyaBibleEntry],
        project_chars: &[HonyaCharacterEntry],
        snapshot: &SwarmSnapshot,
    ) -> (Vec<HonyaBibleEntry>, Vec<HonyaCharacterEntry>) {
        let mut by_term: BTreeMap<String, HonyaBibleEntry> = BTreeMap::new();
        for entry in project_terms {
            by_term.insert(entry.term.clone(), entry.clone());
        }
        for entry in &snapshot.honya_bible {
            by_term.insert(entry.term.clone(), entry.clone());
        }
        let mut terms: Vec<HonyaBibleEntry> = by_term.into_values().collect();
        terms.sort_by(|a, b| {
            b.conflict
                .cmp(&a.conflict)
                .then_with(|| a.term.cmp(&b.term))
        });

        let mut by_char: BTreeMap<String, HonyaCharacterEntry> = BTreeMap::new();
        for ch in project_chars {
            by_char.insert(ch.name.clone(), ch.clone());
        }
        for ch in &snapshot.honya_characters {
            by_char.insert(ch.name.clone(), ch.clone());
        }
        (terms, by_char.into_values().collect())
    }

    pub fn render(
        &self,
        snapshot: &SwarmSnapshot,
        docked_side: bool,
        _window: &Window,
        cx: &mut Context<SwarmOverviewView>,
    ) -> AnyElement {
        let theme = active_theme(cx);
        let roles = theme.roles;
        let muted = colour_to_rgba(roles.muted());
        let (terms, characters) = self.merged_entries_cached(snapshot);
        let conflict_count = terms.iter().filter(|e| e.conflict).count();

        let header = flow_row(cx)
            .id("swarmBibleHeader")
            .w_full()
            .items_center()
            .gap(px(6.0))
            .px(panel_padding_px())
            .py(px(6.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .type_role(TypeRole::SMALL, cx)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .child(tr_cx(cx, "agent-swarm-bible-title")),
            )
            .when(conflict_count > 0, |row| {
                let mut args = FluentArgs::new();
                args.set("count", conflict_count as i64);
                row.child(chip(
                    tr_fmt_cx(cx, "agent-swarm-bible-filter-conflicts", &args),
                    roles.warning(),
                ))
            })
            .child(
                ToolButton::new(
                    "swarmBibleClose",
                    "tab-close",
                    tr_cx(cx, "agent-swarm-bible-toggle"),
                )
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.toggle_bible_drawer(cx);
                })),
            );

        let filter_row = {
            let mut conflict_args = FluentArgs::new();
            conflict_args.set("count", conflict_count as i64);
            let filters: [(BibleFilter, &'static str, SharedString); 4] = [
                (
                    BibleFilter::All,
                    "swarmBibleFilterAll",
                    tr_cx(cx, "agent-swarm-bible-filter-all"),
                ),
                (
                    BibleFilter::Conflicts,
                    "swarmBibleFilterConflicts",
                    tr_fmt_cx(cx, "agent-swarm-bible-filter-conflicts", &conflict_args),
                ),
                (
                    BibleFilter::Glossary,
                    "swarmBibleFilterGlossary",
                    tr_cx(cx, "agent-swarm-bible-filter-glossary"),
                ),
                (
                    BibleFilter::Characters,
                    "swarmBibleFilterCharacters",
                    tr_cx(cx, "agent-swarm-bible-filter-characters"),
                ),
            ];
            let mut row = flow_row(cx)
                .id("swarmBibleFilters")
                .w_full()
                .flex_wrap()
                .gap(px(4.0))
                .px(panel_padding_px())
                .pb(px(6.0));
            for (kind, id, label) in filters {
                let active = self.filter == kind;
                let fill = if active {
                    theme.tint_fill(roles.accent(), 0.16)
                } else {
                    roles.raised()
                };
                let border = if active { roles.accent() } else { roles.line() };
                row = row.child(
                    keyboard_button(div().id(id), label.clone(), cx)
                        .px(px(6.0))
                        .py(px(2.0))
                        .rounded(px(ThemeMetrics::RADIUS))
                        .bg(colour_to_rgba(fill))
                        .border_1()
                        .border_color(colour_to_rgba(border))
                        .type_role(TypeRole::SMALL, cx)
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.set_bible_filter(kind, cx);
                        }))
                        .child(label),
                );
            }
            row
        };

        let mut content = div()
            .id("swarmBibleContent")
            .w_full()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .px(panel_padding_px())
            .pb(px(8.0))
            .text_align_for(program_direction(cx));

        if terms.is_empty() && characters.is_empty() {
            content = content.child(
                div()
                    .id("swarmBibleEmpty")
                    .py(px(8.0))
                    .type_role(TypeRole::SMALL, cx)
                    .text_color(muted)
                    .child(tr_cx(cx, "agent-swarm-bible-empty")),
            );
        } else {
            let show_glossary = !matches!(self.filter, BibleFilter::Characters);
            let show_characters = matches!(self.filter, BibleFilter::All | BibleFilter::Characters);

            if show_glossary {
                let filtered_terms: Vec<&HonyaBibleEntry> = terms
                    .iter()
                    .filter(|e| !matches!(self.filter, BibleFilter::Conflicts) || e.conflict)
                    .collect();
                if filtered_terms.is_empty() {
                    content = content.child(
                        div()
                            .type_role(TypeRole::SMALL, cx)
                            .text_color(muted)
                            .child(tr_cx(cx, "agent-swarm-bible-glossary-empty")),
                    );
                } else {
                    for (ix, entry) in filtered_terms.into_iter().enumerate() {
                        content = content.child(render_glossary_row(ix, entry, cx));
                    }
                }
            }

            if show_characters {
                if !characters.is_empty() {
                    if show_glossary {
                        content = content.child(hairline(cx));
                    }
                    content = content.child(
                        div()
                            .type_role(TypeRole::SMALL, cx)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(muted)
                            .child(tr_cx(cx, "agent-swarm-bible-filter-characters")),
                    );
                    for (ix, ch) in characters.iter().enumerate() {
                        content = content.child(render_character_row(ix, ch, cx));
                    }
                } else if matches!(self.filter, BibleFilter::Characters) {
                    content = content.child(
                        div()
                            .type_role(TypeRole::SMALL, cx)
                            .text_color(muted)
                            .child(tr_cx(cx, "agent-swarm-bible-characters-empty")),
                    );
                }
            }
        }

        div()
            .id("swarmBibleDrawer")
            .role(accesskit::Role::Region)
            .aria_label(tr_cx(cx, "agent-swarm-bible-title"))
            .flex()
            .flex_col()
            .bg(colour_to_rgba(roles.panel()))
            .when(!docked_side, |d| {
                d.w_full()
                    .border_t_1()
                    .border_color(colour_to_rgba(roles.line()))
            })
            .when(docked_side, |d| d.size_full())
            .child(header)
            .child(filter_row)
            .child(hairline(cx))
            .child(content)
            .into_any_element()
    }
}

fn policy_chip(policy: HonyaTermPolicy, roles: &hikari_theme::Roles) -> (&'static str, Colour) {
    match policy {
        HonyaTermPolicy::Locked => ("agent-swarm-bible-policy-locked", roles.accent()),
        HonyaTermPolicy::Preferred => ("agent-swarm-bible-policy-preferred", roles.muted()),
        HonyaTermPolicy::Forbidden => ("agent-swarm-bible-policy-forbidden", roles.danger()),
        HonyaTermPolicy::DoNotTranslate => ("agent-swarm-bible-policy-dnt", roles.warning()),
    }
}

fn render_glossary_row(
    ix: usize,
    entry: &HonyaBibleEntry,
    cx: &mut Context<SwarmOverviewView>,
) -> AnyElement {
    let theme = active_theme(cx);
    let roles = theme.roles;
    let (policy_id, policy_tint) = policy_chip(entry.policy, &roles);
    let row_bg = if entry.conflict {
        theme.tint_fill(roles.warning(), 0.12)
    } else {
        roles.raised()
    };
    let border = if entry.conflict {
        roles.warning()
    } else {
        roles.line()
    };
    let pair = SharedString::from(format!("{} → {}", entry.term, entry.translation));
    let can_lock = entry.conflict || entry.policy != HonyaTermPolicy::Locked;
    let entry_for_lock = entry.clone();

    div()
        .id(("swarmBibleTerm", ix))
        .w_full()
        .p(px(6.0))
        .rounded(px(ThemeMetrics::RADIUS))
        .bg(colour_to_rgba(row_bg))
        .border_1()
        .border_color(colour_to_rgba(border))
        .flex()
        .flex_col()
        .gap(px(4.0))
        .child(
            flow_row(cx)
                .w_full()
                .items_center()
                .gap(px(4.0))
                .flex_wrap()
                .child(
                    div()
                        .flex_1()
                        .min_w(px(80.0))
                        .type_role(TypeRole::SMALL, cx)
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(pair),
                )
                .child(chip(tr_cx(cx, policy_id), policy_tint))
                .when(entry.conflict, |row| {
                    row.child(chip(
                        tr_cx(cx, "agent-swarm-bible-conflict"),
                        roles.warning(),
                    ))
                })
                .when(can_lock, |row| {
                    row.child(
                        Button::new(("swarmBibleLock", ix), tr_cx(cx, "agent-swarm-bible-lock"))
                            .kind(if entry.conflict {
                                ButtonKind::Highlighted
                            } else {
                                ButtonKind::Normal
                            })
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.lock_honya_term(&entry_for_lock, cx);
                            })),
                    )
                }),
        )
        .when_some(entry.proposed_by.as_ref(), |col, worker| {
            let mut args = FluentArgs::new();
            args.set("worker", worker.as_str());
            col.child(
                div()
                    .type_role(TypeRole::SMALL, cx)
                    .text_color(colour_to_rgba(roles.muted()))
                    .child(tr_fmt_cx(cx, "agent-swarm-bible-proposed-by", &args)),
            )
        })
        .when_some(entry.notes.as_ref(), |col, note| {
            col.child(
                div()
                    .type_role(TypeRole::SMALL, cx)
                    .text_color(colour_to_rgba(roles.muted()))
                    .child(SharedString::from(note.clone())),
            )
        })
        .into_any_element()
}

fn render_character_row(ix: usize, ch: &HonyaCharacterEntry, cx: &App) -> AnyElement {
    let roles = active_theme(cx).roles;
    let heading = if ch.translated_name.is_empty() || ch.translated_name == ch.name {
        SharedString::from(ch.name.clone())
    } else {
        SharedString::from(format!("{} · {}", ch.translated_name, ch.name))
    };
    let mut meta_parts: Vec<&str> = Vec::new();
    if let Some(p) = ch.pronouns.as_deref() {
        meta_parts.push(p);
    }
    if let Some(h) = ch.honorific.as_deref() {
        meta_parts.push(h);
    }
    if let Some(s) = ch.speech_style.as_deref() {
        meta_parts.push(s);
    }
    let meta = (!meta_parts.is_empty()).then(|| SharedString::from(meta_parts.join(" · ")));

    div()
        .id(("swarmBibleChar", ix))
        .w_full()
        .p(px(6.0))
        .rounded(px(ThemeMetrics::RADIUS))
        .bg(colour_to_rgba(roles.raised()))
        .border_1()
        .border_color(colour_to_rgba(roles.line()))
        .flex()
        .flex_col()
        .gap(px(2.0))
        .child(
            div()
                .type_role(TypeRole::SMALL, cx)
                .font_weight(FontWeight::SEMIBOLD)
                .child(heading),
        )
        .when_some(meta, |col, m| {
            col.child(
                div()
                    .type_role(TypeRole::SMALL, cx)
                    .text_color(colour_to_rgba(roles.muted()))
                    .child(m),
            )
        })
        .when_some(ch.notes.as_ref(), |col, note| {
            col.child(
                div()
                    .type_role(TypeRole::SMALL, cx)
                    .text_color(colour_to_rgba(roles.muted()))
                    .child(SharedString::from(note.clone())),
            )
        })
        .into_any_element()
}
