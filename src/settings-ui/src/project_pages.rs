use std::path::{Path, PathBuf};
use std::rc::Rc;

use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, FontWeight, InteractiveElement as _,
    IntoElement, ParentElement as _, Pixels, SharedString, StatefulInteractiveElement as _,
    Styled as _, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::input::{Input, InputEvent, InputState};
use hikari_i18n::FluentArgs;
use hikari_settings::{
    CATALOGUE_PAGES, CatalogueSearchResult, SettingValue, Tier, WindowId, catalogue_description,
    catalogue_label, catalogue_section_title, find_setting, ids,
};
use hikari_shell::controls::{
    Button, CheckBox, ComboBox, ControlColours, FieldLook, TierChip, ToolButton, field_frame,
    icon_element, label_height, rgba,
};
use hikari_shell::{
    LocaleDirectionExt as _, ProjectValueSource, ProjectValues, SettingsPageId,
    SettingsPageRegistry, SettingsTab, program_direction, project_overrides, project_values,
    put_project_setting, spelling_choices, window_project,
};
use hikari_workspace::project_file::{ProjectFile, ProjectFileKind};

use crate::catalogue_text;
use crate::column::{Content, Item as ColumnItem, SECTION_TOP};
use crate::panel::SettingsPanelView;
use crate::qt_page::{
    FIELD_TEXT_INSET, NOTE_TEXT, ROW_PAD_X, RowInput, SaveTyped, body_text_px, card_divider,
    card_note_block, input_frame, line_of, modified_badge, section_card, sized_input,
};

/// qt-final ProjectSettingsPages, in the Project tab's sidebar order.
pub(crate) const PROJECT_PAGE_IDS: [&str; 6] = [
    "lineEditor",
    "spelling",
    "conversion",
    "subtitleProperties",
    "ai",
    "updates",
];

const CHOICE_WIDTH: f32 = 260.0;
const PICK_WIDTH: f32 = 320.0;

pub(crate) const SCRIPT_FIELDS: [(&str, &str); 6] = [
    ("title", "script-properties-title"),
    ("script", "script-properties-author"),
    ("translation", "script-properties-translator"),
    ("editing", "script-properties-proofreading"),
    ("timing", "script-properties-timer"),
    ("update", "script-properties-editing"),
];

fn field_text(
    input: &Entity<InputState>,
    name: SharedString,
    enabled: bool,
    font_px: Pixels,
    cx: &App,
) -> Input {
    let ink = ControlColours::active(cx).disabled;
    sized_input(input, name, font_px, cx)
        .disabled(!enabled)
        .dims_disabled(false)
        .when(!enabled, |el| el.text_color(rgba(ink)))
}

pub(crate) const EXPORT_FORMATS: [(&str, &str); 12] = [
    ("", "project-not-set"),
    ("ass", "Advanced SubStation Alpha (ASS)"),
    ("srt", "SubRip (SRT)"),
    ("vtt", "WebVTT"),
    ("sbv", "YouTube SBV"),
    ("text", "export-plain-text-9a04a9b5"),
    ("microdvd", "MicroDVD"),
    ("mpl2", "MPL2"),
    ("tmplayer", "TMPlayer"),
    ("ttml", "TTML (IMSC1)"),
    ("dfxp", "DFXP"),
    ("srv3", "export-youtube-timed-text-srv3"),
];

#[derive(Clone)]
enum Control {
    Check,
    Choice(Vec<SharedString>),
    Pick(Vec<(String, SharedString)>, f32),
    Named(Vec<(String, SharedString)>),
    Field(SharedString),
    Value,
    Script,
}

struct Row {
    setting: String,
    label: Option<SharedString>,
    control: Control,
}

impl Row {
    fn new(setting: impl Into<String>, control: Control) -> Self {
        Self {
            setting: setting.into(),
            label: None,
            control,
        }
    }
}

enum Item {
    Row(Row),
    Note(SharedString),
    AiKeys,
}

pub(crate) struct ProjectSection {
    key: &'static str,
    items: Vec<Item>,
}

impl ProjectSection {
    /// Whether it has fields that aren't setting rows.
    pub(crate) fn has_other_fields(&self) -> bool {
        self.items.iter().any(|item| matches!(item, Item::AiKeys))
    }
}

/// qt-final `elsewhere()` on the Project tab.
struct Elsewhere {
    ftl: &'static str,
    link: Option<SettingsTab>,
    warning: bool,
    read_only: bool,
}

fn elsewhere(values: &ProjectValues, setting: &str) -> Elsewhere {
    let source = values.sources.get(setting).copied();
    match source {
        Some(ProjectValueSource::Local) => Elsewhere {
            ftl: "project-set-in-project-local-toml",
            link: None,
            warning: false,
            read_only: true,
        },
        Some(ProjectValueSource::Project) if values.waiting.contains(&setting) => Elsewhere {
            ftl: "options-waits-for-trust",
            link: Some(SettingsTab::Yours),
            warning: true,
            read_only: false,
        },
        Some(ProjectValueSource::Project) => Elsewhere {
            ftl: "project-set-in-this-project",
            link: None,
            warning: false,
            read_only: false,
        },
        None => Elsewhere {
            ftl: "project-uses-yours",
            link: Some(SettingsTab::Yours),
            warning: false,
            read_only: false,
        },
    }
}

fn text_of(value: Option<&SettingValue>) -> String {
    match value {
        Some(SettingValue::Text(t)) => t.clone(),
        Some(SettingValue::List(items)) => items.join(", "),
        Some(SettingValue::Int(n)) => n.to_string(),
        Some(SettingValue::Bool(b)) => b.to_string(),
        None => String::new(),
    }
}

impl SettingsPanelView {
    pub(crate) fn tr(&self, id: &str, cx: &App) -> SharedString {
        self.i18n.read(cx).get(id).into_owned().into()
    }

    pub(crate) fn tr_with(&self, id: &str, arg: &str, cx: &App) -> SharedString {
        let mut args = FluentArgs::new();
        args.set("arg1", arg.to_owned());
        self.i18n.read(cx).format(id, &args).into()
    }

    /// The shell window Settings opened from, whose Project the Project tab shows and writes.
    pub(crate) fn set_shell_window(&mut self, window: WindowId, cx: &mut Context<Self>) {
        self.shell_window = window;
        self.sync_project_scope(cx);
    }

    /// Follows the window's Project: the scope tabs show only while one is open.
    pub(crate) fn sync_project_scope(&mut self, cx: &mut Context<Self>) {
        let project = window_project(self.shell_window, cx);
        let none = project.is_none();
        self.set_project_root(project.map(|p| p.root), cx);
        if none && self.page_state.read(cx).tab == SettingsTab::Project {
            self.set_tab(SettingsTab::Yours, cx);
        }
    }

    /// "Project: <name>", the Project scope tab's label.
    pub(crate) fn project_scope_label(&self, cx: &App) -> Option<String> {
        let name = window_project(self.shell_window, cx)?.name;
        let mut args = FluentArgs::new();
        args.set("arg1", name);
        Some(self.i18n.read(cx).format("project-project-a2805ad3", &args))
    }

    /// The Yours tab's "Set in this project" link on a row the window's project overrides.
    pub(crate) fn yours_elsewhere(
        &self,
        setting: &str,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.page_state.read(cx).tab != SettingsTab::Yours
            || !project_overrides(self.shell_window, cx).contains(&setting)
        {
            return None;
        }
        let c = ControlColours::active(cx);
        let dir = program_direction(cx);
        let land = setting.to_owned();
        Some(
            div()
                .mt(px(2.0))
                .flex()
                .flex_row_for(dir)
                .items_center()
                .gap(px(6.0))
                .child(TierChip::new(
                    format!("yours-tier-{setting}"),
                    &self.i18n,
                    Tier::Project,
                ))
                .child(
                    div()
                        .id(SharedString::from(format!("yours-elsewhere-{setting}")))
                        .text_size(px(NOTE_TEXT))
                        .line_height(line_of(NOTE_TEXT, cx))
                        .text_color(rgba(c.accent))
                        .hover(|s| s.underline())
                        .cursor_pointer()
                        .child(self.tr("project-set-in-this-project", cx))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.set_tab(SettingsTab::Project, cx);
                            this.go_to_setting(&land, cx);
                        })),
                )
                .into_any_element(),
        )
    }

    fn all_project_sections(&self, page: &str, cx: &App) -> Option<Vec<ProjectSection>> {
        let effective = |id: &str| self.settings.read(cx).value(id, self.shell_window);
        Some(match page {
            "lineEditor" => vec![ProjectSection {
                key: "lineEditor.translationMode",
                items: vec![
                    Item::Row(Row::new(
                        ids::TRANSLATION_AUTO_MOVE_TAGS_FROM_ORIGINAL,
                        Control::Check,
                    )),
                    Item::Row(Row::new(
                        ids::TRANSLATION_SOURCE_LANGUAGE,
                        Control::Field(self.tr("project-detect", cx)),
                    )),
                    Item::Row(Row::new(
                        ids::TRANSLATION_TARGET_LANGUAGE,
                        Control::Field({
                            let to = self
                                .settings
                                .read(cx)
                                .text(ids::AI_INLINE_TRANSLATE_TO, self.shell_window);
                            let to = to.trim();
                            if to.is_empty() {
                                "English".into()
                            } else {
                                to.to_owned().into()
                            }
                        }),
                    )),
                    Item::Row(Row::new(ids::TRANSLATION_GLOSSARY, Control::Value)),
                ],
            }],
            "spelling" => {
                let grammar = [
                    "options-off",
                    "options-english-us",
                    "options-english-uk",
                    "options-english-canada",
                    "options-english-australia",
                ]
                .iter()
                .map(|id| self.tr(id, cx))
                .collect();
                let choices = spelling_choices(cx);
                let dictionaries = choices
                    .dictionaries
                    .into_iter()
                    .map(|(symbol, name)| (symbol, SharedString::from(name)))
                    .collect();
                let groups = choices
                    .grammar_groups
                    .into_iter()
                    .map(|group| {
                        Item::Row(Row {
                            setting: group.setting.to_owned(),
                            label: Some(group.title.into()),
                            control: Control::Check,
                        })
                    })
                    .collect();
                vec![
                    ProjectSection {
                        key: "spelling.spelling",
                        items: vec![
                            Item::Row(Row::new(ids::EDITOR_SPELLCHECKER, Control::Check)),
                            Item::Row(Row::new(
                                ids::EDITOR_DICTIONARY_LANGUAGE,
                                Control::Named(dictionaries),
                            )),
                        ],
                    },
                    ProjectSection {
                        key: "spelling.grammar",
                        items: vec![Item::Row(Row::new(
                            ids::GRAMMAR_LANGUAGE,
                            Control::Choice(grammar),
                        ))],
                    },
                    ProjectSection {
                        key: "spelling.ruleGroups",
                        items: groups,
                    },
                ]
            }
            "conversion" => vec![ProjectSection {
                key: "conversion.export",
                items: vec![Item::Row(Row::new(
                    ids::EXPORT_FORMAT,
                    Control::Pick(
                        EXPORT_FORMATS
                            .iter()
                            .map(|(value, label)| {
                                let shown = if label.contains('-') && !label.contains(' ') {
                                    self.tr(label, cx)
                                } else {
                                    SharedString::new_static(label)
                                };
                                ((*value).to_owned(), shown)
                            })
                            .collect(),
                        CHOICE_WIDTH,
                    ),
                ))],
            }],
            "subtitleProperties" => {
                let mut items = vec![Item::Note(self.tr("project-saving-a-file-writes-the", cx))];
                for (field, name_ftl) in SCRIPT_FIELDS {
                    items.push(Item::Row(Row {
                        setting: format!("scriptProperties.{field}"),
                        label: Some(self.tr(name_ftl, cx)),
                        control: Control::Script,
                    }));
                }
                items.push(Item::Row(Row::new(
                    ids::SCRIPT_PROPERTIES_ASK_FOR_CHANGE,
                    Control::Check,
                )));
                vec![ProjectSection {
                    key: "subtitleProperties.credits",
                    items,
                }]
            }
            "ai" => vec![
                ProjectSection {
                    key: "ai.models",
                    items: vec![
                        Item::Row(Row::new(ids::TRANSLATION_TRANSLATOR, Control::Value)),
                        Item::Row(Row::new(ids::TRANSLATION_REVIEWER, Control::Value)),
                    ],
                },
                ProjectSection {
                    key: "ai.privacy",
                    items: vec![Item::Row(Row::new(ids::AI_EXCLUDE, Control::Value))],
                },
                ProjectSection {
                    key: "ai.keys",
                    items: vec![Item::AiKeys],
                },
            ],
            "updates" => {
                let mut items = vec![Item::Row(Row::new(
                    ids::PRIVACY_DISCORD_PROJECT,
                    Control::Pick(
                        vec![
                            ("yours".to_owned(), self.tr("project-use-yours", cx)),
                            (
                                "hide".to_owned(),
                                self.tr("project-hide-presence-while-this-project", cx),
                            ),
                            (
                                "own".to_owned(),
                                self.tr("project-use-this-project-s-text", cx),
                            ),
                        ],
                        PICK_WIDTH,
                    ),
                ))];
                if text_of(Some(&effective(ids::PRIVACY_DISCORD_PROJECT))) == "own" {
                    for id in [
                        ids::PRIVACY_DISCORD_SHOW,
                        ids::PRIVACY_DISCORD_DETAILS,
                        ids::PRIVACY_DISCORD_STATE,
                    ] {
                        items.push(Item::Row(Row::new(
                            id,
                            Control::Field(SharedString::default()),
                        )));
                    }
                }
                items.push(Item::Note(self.tr("project-what-shows-stays-yours-a", cx)));
                vec![ProjectSection {
                    key: "updates.discord",
                    items,
                }]
            }
            _ => return None,
        })
    }

    fn found_in_search(&self, hits: impl Fn(&CatalogueSearchResult) -> bool) -> bool {
        self.search_result().is_none_or(hits)
    }

    /// The sections of `page` the search leaves, each with the rows it leaves.
    fn project_sections(&self, page: &str, cx: &App) -> Option<Vec<ProjectSection>> {
        let mut sections = self.all_project_sections(page, cx)?;
        sections.retain(|section| {
            self.found_in_search(|found| found.sections.contains_key(section.key))
        });
        for section in &mut sections {
            section.items.retain(|item| match item {
                Item::Row(row) => {
                    self.found_in_search(|found| found.settings.contains(&row.setting))
                }
                Item::Note(_) | Item::AiKeys => true,
            });
        }
        Some(sections)
    }

    /// The sections the Project tab shows for `page`, in order.
    pub(crate) fn project_section_keys(&self, page: &str, cx: &App) -> Option<Vec<&'static str>> {
        self.project_sections(page, cx)
            .map(|sections| sections.iter().map(|s| s.key).collect())
    }

    /// qt-final's Project tab: every project page stacked under its heading, in sidebar order.
    pub(crate) fn project_items(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Vec<ColumnItem>> {
        project_values(self.shell_window, cx)?;
        let mut column = Vec::new();
        for page in PROJECT_PAGE_IDS {
            let sections = self.project_sections(page, cx).unwrap_or_default();
            if sections.is_empty() {
                continue;
            }
            let title = CATALOGUE_PAGES
                .iter()
                .find(|p| p.id == page)
                .map(|p| self.tr(p.name_ftl, cx))
                .unwrap_or_else(|| SharedString::from(page));
            column.push(ColumnItem::heading(page, title, column.is_empty()));
            column.extend(sections.into_iter().enumerate().map(|(index, section)| {
                let (key, rows) = (section.key, section.items.len());
                ColumnItem::section(key, index, rows, Content::Project(index, section))
            }));
        }
        let registered = cx
            .try_global::<SettingsPageRegistry>()
            .map(|registry| registry.list_live(cx))
            .unwrap_or_default();
        for id in extra_project_pages(cx) {
            if !self.found_in_search(|found| found.pages.contains_key(id.as_str()))
                || self.ensure_external_view(&id, window, cx).is_none()
            {
                continue;
            }
            let title = registered
                .iter()
                .find(|meta| meta.id == id)
                .map(|meta| self.tr(meta.title_ftl.as_ref(), cx))
                .unwrap_or_else(|| SharedString::from(id.as_str().to_owned()));
            let first = column.is_empty();
            column.push(ColumnItem::heading(id.as_str(), title, first));
            column.push(ColumnItem::page(id));
        }
        Some(column)
    }

    pub(crate) fn render_project_section(
        &mut self,
        index: usize,
        section: ProjectSection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(values) = project_values(self.shell_window, cx) else {
            return div().into_any_element();
        };
        let c = ControlColours::active(cx);
        let title = {
            let i18n = self.i18n.read(cx);
            catalogue_section_title(section.key, &|id| i18n.runtime().get(id))
        };
        let mut card = section_card(&c);
        for (idx, item) in section.items.into_iter().enumerate() {
            if idx > 0 {
                card = card.child(card_divider(&c));
            }
            card = card.child(match item {
                Item::Note(text) => card_note_block(
                    div()
                        .text_size(px(NOTE_TEXT))
                        .line_height(line_of(NOTE_TEXT, cx))
                        .text_color(rgba(c.muted))
                        .child(text),
                ),
                Item::Row(row) => self.render_project_row(row, &values, window, cx),
                Item::AiKeys => div()
                    .p(px(ROW_PAD_X))
                    .child(
                        self.render_project_ai_keys(window, cx)
                            .unwrap_or_else(|| div().into_any_element()),
                    )
                    .into_any_element(),
            });
        }
        div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .when(index > 0, |el| el.mt(px(SECTION_TOP)))
            .child(
                div()
                    .px(px(2.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .line_height(px(label_height(window, cx)))
                    .text_color(rgba(c.text))
                    .child(title),
            )
            .child(card)
            .into_any_element()
    }

    fn render_project_row(
        &mut self,
        row: Row,
        values: &ProjectValues,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = ControlColours::active(cx);
        let dir = program_direction(cx);
        let id = row.setting.clone();
        let (label, note) = {
            let i18n = self.i18n.read(cx);
            let tr = |key: &'static str| catalogue_text(i18n.runtime(), key);
            (
                row.label
                    .clone()
                    .unwrap_or_else(|| catalogue_label(&id, &tr).into()),
                if matches!(row.control, Control::Script) {
                    String::new()
                } else {
                    catalogue_description(&id, &tr)
                },
            )
        };
        let place = elsewhere(values, &id);
        let source = values.sources.get(id.as_str()).copied();
        let changed = source == Some(ProjectValueSource::Project)
            || matches!(row.control, Control::Script)
                && values.sources.get(format!("{id}On").as_str())
                    == Some(&ProjectValueSource::Project);
        let tier = if source.is_some() || changed {
            Tier::Project
        } else {
            Tier::Mine
        };
        let enabled = !place.read_only;
        let value = Some(self.settings.read(cx).value(&id, self.shell_window));

        let reset_ids: Vec<String> = match row.control {
            Control::Script => vec![id.clone(), format!("{id}On")],
            _ => vec![id.clone()],
        };
        let changed_el = (changed && enabled).then(|| {
            let tip = self.tr("project-use-yours", cx);
            let ids = reset_ids.clone();
            div()
                .flex()
                .flex_row_for(dir)
                .items_center()
                .gap(px(4.0))
                .child(modified_badge(self.tr("options-changed", cx), cx))
                .child(
                    ToolButton::new(format!("project-reset-{id}"), "restore-default", tip)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.reset_shown(&ids, cx);
                        })),
                )
        });
        let note_el = (!note.is_empty()).then(|| {
            div()
                .text_size(px(NOTE_TEXT))
                .line_height(line_of(NOTE_TEXT, cx))
                .text_color(rgba(c.muted))
                .child(note)
        });
        let place_text = self.tr(place.ftl, cx);
        let warn_icon = place
            .warning
            .then(|| icon_element("notice-warning", 12.0, c.warning, false, window, cx))
            .flatten();
        let place_color = if place.warning {
            c.warning
        } else if place.link.is_some() {
            c.accent
        } else {
            c.muted
        };
        let place_el = div()
            .mt(px(2.0))
            .flex()
            .flex_row_for(dir)
            .items_center()
            .gap(px(6.0))
            .child(TierChip::new(
                format!("project-tier-{id}"),
                &self.i18n,
                tier,
            ))
            .child(
                div()
                    .id(SharedString::from(format!("project-elsewhere-{id}")))
                    .flex()
                    .flex_row_for(dir)
                    .items_center()
                    .gap(px(4.0))
                    .text_size(px(NOTE_TEXT))
                    .line_height(line_of(NOTE_TEXT, cx))
                    .text_color(rgba(place_color))
                    .when(place.link.is_some(), |el| {
                        el.hover(|s| s.underline()).cursor_pointer()
                    })
                    .children(warn_icon)
                    .child(place_text)
                    .when_some(place.link, |el, tab| {
                        let land = id.clone();
                        let trust = place.warning;
                        el.on_click(cx.listener(move |this, _, _, cx| {
                            this.set_tab(tab, cx);
                            if trust {
                                this.select_section("general.trustedFolders", cx);
                            } else {
                                this.go_to_setting(&land, cx);
                            }
                        }))
                    }),
            );

        let name = label.clone();
        let focus = self.row_focus(&id, cx);
        let header = |inline: AnyElement| {
            div()
                .flex()
                .flex_row_for(dir)
                .items_center()
                .flex_wrap()
                .gap(px(8.0))
                .pe_for(dir, px(28.0))
                .child(inline)
                .children(changed_el)
        };
        let body = match row.control.clone() {
            Control::Check => {
                let checked = matches!(value, Some(SettingValue::Bool(true)));
                let put_id = id.clone();
                let panel = cx.entity().downgrade();
                let check = CheckBox::new(format!("project-{id}"), label)
                    .checked(checked)
                    .disabled(!enabled)
                    .on_toggle(move |on, _, cx| {
                        let _ = panel.update(cx, |this, cx| {
                            let _ = put_project_setting(
                                this.shell_window,
                                &put_id,
                                Some(SettingValue::Bool(on)),
                                cx,
                            );
                            cx.notify();
                        });
                    });
                div()
                    .flex()
                    .flex_col()
                    .gap(px(3.0))
                    .child(header(
                        focus
                            .around_controls(div().min_w_0().child(check), cx)
                            .into_any_element(),
                    ))
                    .children(note_el)
                    .child(place_el)
            }
            control => {
                let label_el = div()
                    .line_height(px(label_height(window, cx)))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgba(c.text))
                    .child(label.clone())
                    .into_any_element();
                let control_el = self.render_project_control(
                    &id,
                    label,
                    value.as_ref(),
                    values,
                    control,
                    enabled,
                    window,
                    cx,
                );
                div()
                    .flex()
                    .flex_col()
                    .gap(px(3.0))
                    .child(header(label_el))
                    .children(note_el)
                    .child(place_el)
                    .child(
                        focus.around_controls(
                            div()
                                .mt(px(6.0))
                                .flex()
                                .flex_row_for(dir)
                                .items_center()
                                .gap(px(8.0))
                                .child(control_el),
                            cx,
                        ),
                    )
            }
        };
        let more = self.row_menu_button(&id, &reset_ids, name, changed && enabled, window, cx);
        self.render_row_around(id, body.child(more), window, cx)
    }

    /// Takes `setting` out of the project, so the value of the Yours tab counts again.
    pub(crate) fn use_yours_for(&mut self, setting: &str, cx: &mut Context<Self>) {
        self.show_stored_value(&format!("project:{setting}"));
        let _ = put_project_setting(self.shell_window, setting, None, cx);
        cx.notify();
    }

    /// The project file that sets `setting`, or their folder while there is none.
    pub(crate) fn project_settings_file(&self, setting: Option<&str>, cx: &App) -> Option<PathBuf> {
        let file = ProjectFile::open(&window_project(self.shell_window, cx)?.root);
        let kind = setting
            .and_then(find_setting)
            .and_then(|setting| file.source(setting))
            .unwrap_or(ProjectFileKind::Shared);
        let path = file.path(kind);
        if path.exists() {
            Some(path)
        } else {
            path.parent().map(Path::to_owned)
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_project_control(
        &mut self,
        id: &str,
        name: SharedString,
        value: Option<&SettingValue>,
        values: &ProjectValues,
        control: Control,
        enabled: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = ControlColours::active(cx);
        let font_px = body_text_px(cx);
        match control {
            Control::Check => div().into_any_element(),
            Control::Field(placeholder) => {
                let input = self.project_input(id, &text_of(value), placeholder, true, window, cx);
                input_frame(&input, !enabled, window, cx)
                    .flex_1()
                    .child(field_text(&input, name, enabled, font_px, cx))
                    .into_any_element()
            }
            Control::Script => {
                let on_id = format!("{id}On");
                let on = matches!(
                    Some(&self.settings.read(cx).value(&on_id, self.shell_window)),
                    Some(SettingValue::Bool(true))
                );
                let write = self.tr("options-write-84819f46", cx);
                let panel = cx.entity().downgrade();
                let check = CheckBox::new(format!("project-{on_id}"), write)
                    .aria_label(self.tr_with("options-write-414bbe13", &name, cx))
                    .checked(on)
                    .disabled(!enabled)
                    .on_toggle(move |checked, _, cx| {
                        let _ = panel.update(cx, |this, cx| {
                            let _ = put_project_setting(
                                this.shell_window,
                                &on_id,
                                Some(SettingValue::Bool(checked)),
                                cx,
                            );
                            cx.notify();
                        });
                    });
                let input = self.project_input(
                    id,
                    &text_of(value),
                    SharedString::default(),
                    false,
                    window,
                    cx,
                );
                div()
                    .flex()
                    .flex_row_for(program_direction(cx))
                    .items_center()
                    .gap(px(8.0))
                    .flex_1()
                    .child(check)
                    .child(
                        input_frame(&input, !enabled, window, cx)
                            .flex_1()
                            .child(field_text(&input, name, enabled, font_px, cx)),
                    )
                    .into_any_element()
            }
            Control::Value => {
                let shown = text_of(value);
                let open_id = id.to_owned();
                let local = values.sources.get(id) == Some(&ProjectValueSource::Local);
                div()
                    .flex()
                    .flex_row_for(program_direction(cx))
                    .items_center()
                    .gap(px(8.0))
                    .flex_1()
                    .child(
                        field_frame(FieldLook::default(), &c)
                            .flex_1()
                            .px(px(FIELD_TEXT_INSET))
                            .text_color(rgba(if enabled { c.text } else { c.disabled }))
                            .text_align_by(&shown)
                            .child(shown),
                    )
                    .child(
                        Button::new(
                            SharedString::from(format!("project-open-file-{open_id}")),
                            self.tr("options-open-settings-file", cx),
                        )
                        .icon("folder-open")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(project) = window_project(this.shell_window, cx) {
                                let name = if local {
                                    "project.local.toml"
                                } else {
                                    "project.toml"
                                };
                                let file = project.root.join(".hikari").join(name);
                                cx.open_with_system(&file);
                            }
                        })),
                    )
                    .into_any_element()
            }
            Control::Choice(items) => {
                let current = match value {
                    Some(SettingValue::Int(n)) => usize::try_from(*n).ok(),
                    _ => None,
                };
                let choices: Vec<SettingValue> = (0..items.len())
                    .map(|i| SettingValue::Int(i as i64))
                    .collect();
                self.project_combo(id, name, items, current, choices, CHOICE_WIDTH, enabled, cx)
            }
            Control::Pick(choices, width) => {
                let current_text = text_of(value);
                let current = Some(
                    choices
                        .iter()
                        .position(|(v, _)| *v == current_text)
                        .unwrap_or(0),
                );
                let items = choices.iter().map(|(_, label)| label.clone()).collect();
                let values = choices
                    .into_iter()
                    .map(|(v, _)| SettingValue::Text(v))
                    .collect();
                self.project_combo(id, name, items, current, values, width, enabled, cx)
            }
            Control::Named(choices) => {
                let current_text = text_of(value);
                let current = choices.iter().position(|(v, _)| *v == current_text);
                let enabled = enabled && !choices.is_empty();
                let items = choices.iter().map(|(_, label)| label.clone()).collect();
                let values = choices
                    .into_iter()
                    .map(|(v, _)| SettingValue::Text(v))
                    .collect();
                self.project_combo(id, name, items, current, values, CHOICE_WIDTH, enabled, cx)
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn project_combo(
        &mut self,
        id: &str,
        name: SharedString,
        items: Vec<SharedString>,
        current: Option<usize>,
        values: Vec<SettingValue>,
        width: f32,
        enabled: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let panel = cx.entity().downgrade();
        let put_id = id.to_owned();
        div()
            .w(px(width))
            .child(
                ComboBox::new(format!("project-{id}"), items, current)
                    .aria_label(name)
                    .disabled(!enabled)
                    .on_select(move |index, _window, cx| {
                        let value = values[index].clone();
                        let _ = panel.update(cx, |this, cx| {
                            let _ =
                                put_project_setting(this.shell_window, &put_id, Some(value), cx);
                            cx.notify();
                        });
                    }),
            )
            .into_any_element()
    }

    fn project_input(
        &mut self,
        setting: &str,
        current: &str,
        placeholder: SharedString,
        trim: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        let key = format!("project:{setting}");
        if let Some(existing) =
            self.row_input_with_placeholder(&key, current, &placeholder, window, cx)
        {
            return existing;
        }
        let initial = current.to_owned();
        let state = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(initial)
                .placeholder(placeholder)
        });
        let id = setting.to_owned();
        let shown_key = key.clone();
        let save: SaveTyped = Rc::new(move |this, raw, cx| {
            this.show_stored_value(&shown_key);
            let text = if trim { raw.trim() } else { raw };
            let before = project_values(this.shell_window, cx)
                .map(|v| text_of(v.values.get(id.as_str())))
                .unwrap_or_default();
            if before != text {
                let value = SettingValue::Text(text.to_owned());
                let _ = put_project_setting(this.shell_window, &id, Some(value), cx);
            }
            cx.notify();
        });
        let on_leave = Rc::clone(&save);
        let typed_key = key.clone();
        let sub = cx.subscribe_in(
            &state,
            window,
            move |this, state, event: &InputEvent, _window, cx| match event {
                InputEvent::Blur | InputEvent::PressEnter { .. } => {
                    let raw = state.read(cx).value();
                    on_leave(this, &raw, cx);
                }
                InputEvent::Change => this.save_text_soon(&typed_key, cx),
                _ => {}
            },
        );
        self.input_subscriptions.push(sub);
        self.inputs
            .insert(key, RowInput::new(&state, current, save));
        state
    }
}

/// Registered pages the Project tab lists after its project pages, such as Plugins.
pub(crate) fn extra_project_pages(cx: &App) -> Vec<SettingsPageId> {
    cx.try_global::<SettingsPageRegistry>()
        .map(|registry| registry.with_project_content(cx))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use std::fs;

    use gpui::TestAppContext;
    use hikari_settings::Defaults;
    use hikari_shell::{
        I18nEntity, OpenProject, ProjectsEntity, ProjectsHandle, SettingsEntity,
        ensure_theme_initialized,
    };

    use super::*;

    #[gpui::test]
    fn a_search_leaves_only_the_matching_project_rows(cx: &mut TestAppContext) {
        cx.update(|cx| {
            hikari_dock::init(cx);
            ensure_theme_initialized(cx);
        });
        let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
        let i18n = cx.new(|_| I18nEntity::bundled());
        let (panel, cx) =
            cx.add_window_view(move |_, cx| SettingsPanelView::new(settings, i18n, cx));

        panel.update(cx, |panel, cx| {
            panel.set_tab(SettingsTab::Project, cx);
            panel.set_search_query("language", cx);
            let left = |page: &str| -> Vec<String> {
                panel
                    .project_sections(page, cx)
                    .into_iter()
                    .flatten()
                    .flat_map(|section| section.items)
                    .filter_map(|item| match item {
                        Item::Row(row) => Some(row.setting),
                        Item::Note(_) | Item::AiKeys => None,
                    })
                    .collect()
            };
            assert_eq!(
                left("lineEditor"),
                [
                    ids::TRANSLATION_SOURCE_LANGUAGE,
                    ids::TRANSLATION_TARGET_LANGUAGE
                ]
            );
            assert!(left("conversion").is_empty());
        });
    }

    #[gpui::test]
    fn the_project_tab_writes_to_the_project_of_the_window_settings_opened_from(
        cx: &mut TestAppContext,
    ) {
        let tmp = std::env::temp_dir().join(format!("hikari-project-tab-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let windows = [WindowId(0), WindowId(1)];
        cx.update(|cx| {
            hikari_dock::init(cx);
            ensure_theme_initialized(cx);
            let projects = cx.new(|_| ProjectsEntity::new());
            cx.set_global(ProjectsHandle(projects.clone()));
            for window in windows {
                let root = tmp.join(window.0.to_string());
                fs::create_dir_all(root.join(".hikari")).expect("folder");
                fs::write(root.join(".hikari/project.toml"), "version = 1\n").expect("project");
                let project = OpenProject {
                    name: window.0.to_string(),
                    root,
                    trusted: true,
                };
                projects.update(cx, |p, cx| p.set_project(window, Some(project), cx));
            }
        });
        let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
        let i18n = cx.new(|_| I18nEntity::bundled());
        let (panel, cx) =
            cx.add_window_view(move |_, cx| SettingsPanelView::new(settings, i18n, cx));

        let setting = ids::TRANSLATION_SOURCE_LANGUAGE;
        cx.update(|window, cx| {
            let field = panel.update(cx, |panel, cx| {
                panel.set_shell_window(windows[1], cx);
                panel.project_input(setting, "", SharedString::default(), true, window, cx)
            });
            field.update(cx, |field, cx| {
                field.set_value("Japanese", window, cx);
                cx.emit(InputEvent::Blur);
            });
        });
        cx.run_until_parked();

        let written = cx.update(|_, cx| {
            windows.map(|window| {
                let values = project_values(window, cx).expect("a project");
                values.values.get(setting).cloned()
            })
        });
        let japanese = SettingValue::Text("Japanese".to_owned());
        assert_eq!(written, [None, Some(japanese)]);
        fs::remove_dir_all(&tmp).expect("clean up");
    }
}
