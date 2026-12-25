use std::collections::HashSet;
use std::path::{Path, PathBuf};

use gpui::{
    AnyElement, App, Context, Div, FontWeight, InteractiveElement as _, IntoElement as _,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Task, Window,
    accesskit, div, prelude::FluentBuilder as _, px,
};
use hikari_api::folder_skills::{SkillOrigin, SkillReport, SkillTiers};
use hikari_api::skill_check::{SkillProblem, check_skill};
use hikari_i18n::FluentArgs;
use hikari_settings::Tier;
use hikari_shell::I18nHandle;
use hikari_shell::controls::{
    Button, ControlColours, ICON, LinkButton, TierChip, ToolButton, icon_element, rgba,
};
use hikari_theme::UiFont;

use super::AiSettingsPageView;
use super::parts::{BOX_RADIUS, indented, muted_text, row, section, tr_count};
use crate::{tr_cx, tr_fmt_cx};

const GUIDE_URL: &str = "https://hikarisub.org/en/docs/ai/skills";
const NAME_WIDTH: f32 = 150.0;
const CHIP_WIDTH: f32 = 86.0;
const SMALL_TEXT: f32 = 11.0;
const EMPTY_INSET: f32 = 34.0;

struct BuiltInSkill {
    name: &'static str,
    text: &'static str,
    files: usize,
}

const BUILT_IN: [BuiltInSkill; 9] = [
    BuiltInSkill {
        name: "bulk-code-edit",
        text: include_str!("../../../ai-sidecar/skills/bulk-code-edit/SKILL.md"),
        files: 2,
    },
    BuiltInSkill {
        name: "episode-swarm",
        text: include_str!("../../../ai-sidecar/skills/episode-swarm/SKILL.md"),
        files: 4,
    },
    BuiltInSkill {
        name: "fonts-and-typography",
        text: include_str!("../../../ai-sidecar/skills/fonts-and-typography/SKILL.md"),
        files: 2,
    },
    BuiltInSkill {
        name: "hss-authoring",
        text: include_str!("../../../ai-sidecar/skills/hss-authoring/SKILL.md"),
        files: 2,
    },
    BuiltInSkill {
        name: "karaoke-templater",
        text: include_str!("../../../ai-sidecar/skills/karaoke-templater/SKILL.md"),
        files: 2,
    },
    BuiltInSkill {
        name: "node-editor",
        text: include_str!("../../../ai-sidecar/skills/node-editor/SKILL.md"),
        files: 2,
    },
    BuiltInSkill {
        name: "translation",
        text: include_str!("../../../ai-sidecar/skills/translation/SKILL.md"),
        files: 2,
    },
    BuiltInSkill {
        name: "typesetting",
        text: include_str!("../../../ai-sidecar/skills/typesetting/SKILL.md"),
        files: 3,
    },
    BuiltInSkill {
        name: "video-cut-mux-burn",
        text: include_str!("../../../ai-sidecar/skills/video-cut-mux-burn/SKILL.md"),
        files: 2,
    },
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Group {
    Project,
    Mine,
    BuiltIn,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HiddenBy {
    Project,
    Mine,
}

struct SkillRow {
    report: SkillReport,
    hidden: Option<HiddenBy>,
}

struct SkillGroup {
    group: Group,
    folder: String,
    rows: Vec<SkillRow>,
}

/// The skills this window's threads get, and the folders they come from.
#[derive(Default)]
pub(super) struct SkillsList {
    mine: Option<PathBuf>,
    project: Option<PathBuf>,
    groups: Vec<SkillGroup>,
    reading: Option<Task<()>>,
}

impl SkillsList {
    pub(super) fn of_project(project: Option<PathBuf>) -> Self {
        Self {
            project,
            ..Self::default()
        }
    }

    fn broken(&self) -> usize {
        self.groups
            .iter()
            .flat_map(|group| &group.rows)
            .filter(|row| row.report.check.problem != SkillProblem::None)
            .count()
    }
}

fn shown_folder(folder: &Path) -> String {
    let home = std::env::home_dir().filter(|home| !cfg!(windows) && !home.as_os_str().is_empty());
    match home.and_then(|home| folder.strip_prefix(home).ok().map(Path::to_path_buf)) {
        Some(below) => Path::new("~").join(below).display().to_string(),
        None => folder.display().to_string(),
    }
}

fn shown_project_folder(project: &Path) -> String {
    let name = PathBuf::from(project.file_name().unwrap_or_default());
    SkillTiers::project_folder(&name).display().to_string()
}

fn built_in_report(skill: &BuiltInSkill) -> SkillReport {
    SkillReport {
        folder: skill.name.to_owned(),
        origin: SkillOrigin::Mine,
        check: check_skill(skill.name, skill.text),
        files: skill.files,
        found: skill.files,
    }
}

fn read_skills(mine: Option<&Path>, project: Option<&Path>) -> Vec<SkillGroup> {
    let tiers = SkillTiers::new(mine.unwrap_or(Path::new("")).to_path_buf());
    let (ours, yours): (Vec<_>, Vec<_>) = tiers
        .report(project.unwrap_or(Path::new("")))
        .into_iter()
        .partition(|report| report.origin == SkillOrigin::Project);
    let offered = |reports: &[SkillReport]| -> HashSet<String> {
        reports
            .iter()
            .filter(|report| report.check.problem == SkillProblem::None)
            .map(|report| report.folder.clone())
            .collect()
    };
    let (in_project, in_mine) = (offered(&ours), offered(&yours));
    let hidden_mine = |report: &SkillReport| {
        (report.check.problem == SkillProblem::None && in_project.contains(&report.folder))
            .then_some(HiddenBy::Project)
    };
    let hidden_built_in = |report: &SkillReport| {
        if in_project.contains(&report.folder) {
            Some(HiddenBy::Project)
        } else {
            in_mine.contains(&report.folder).then_some(HiddenBy::Mine)
        }
    };
    let rows = |reports: Vec<SkillReport>, hidden: &dyn Fn(&SkillReport) -> Option<HiddenBy>| {
        reports
            .into_iter()
            .map(|report| SkillRow {
                hidden: hidden(&report),
                report,
            })
            .collect()
    };
    let mut groups = Vec::new();
    if let Some(project) = project {
        groups.push(SkillGroup {
            group: Group::Project,
            folder: shown_project_folder(project),
            rows: rows(ours, &|_| None),
        });
    }
    groups.push(SkillGroup {
        group: Group::Mine,
        folder: mine.map(shown_folder).unwrap_or_default(),
        rows: rows(yours, &hidden_mine),
    });
    groups.push(SkillGroup {
        group: Group::BuiltIn,
        folder: String::new(),
        rows: rows(
            BUILT_IN.iter().map(built_in_report).collect(),
            &hidden_built_in,
        ),
    });
    groups
}

fn problem_text(report: &SkillReport, cx: &App) -> Option<SharedString> {
    let id = match report.check.problem {
        SkillProblem::None => return None,
        SkillProblem::NotASkillName => "skills-the-folder-s-name-isn",
        SkillProblem::NoSkillFile => "skills-the-folder-has-no-skill",
        SkillProblem::NotText => "skills-skill-md-isn-t-utf",
        SkillProblem::NoFrontmatter => "skills-skill-md-doesn-t-start",
        SkillProblem::NoDescription => "skills-skill-md-has-no-description",
        SkillProblem::NameMismatch => {
            let mut args = FluentArgs::new();
            args.set("arg1", report.check.named_as.clone());
            args.set("arg2", report.folder.clone());
            return Some(tr_fmt_cx(cx, "skills-skill-md-says-name-but", &args));
        }
    };
    Some(tr_cx(cx, id))
}

fn first_files_text(report: &SkillReport, cx: &App) -> SharedString {
    let mut args = FluentArgs::new();
    args.set("arg1", report.files.to_string());
    args.set("arg2", report.found.to_string());
    tr_fmt_cx(cx, "options-only-the-first-of-its", &args)
}

fn origin_name(group: Group, cx: &App) -> SharedString {
    tr_cx(
        cx,
        match group {
            Group::Project => "options-project",
            Group::Mine => "options-yours",
            Group::BuiltIn => "options-built-in-5ab392f7",
        },
    )
}

fn origin_chip(id: String, group: Group, hidden: bool, cx: &App) -> Option<AnyElement> {
    let i18n = &cx.try_global::<I18nHandle>()?.0;
    let id = SharedString::from(id);
    let chip = match group {
        Group::Project => TierChip::new(id, i18n, Tier::Project),
        Group::Mine => TierChip::new(id, i18n, Tier::Mine),
        Group::BuiltIn => TierChip::built_in(id, i18n),
    };
    Some(chip.disabled(hidden).into_any_element())
}

fn skill_row(group: Group, skill: &SkillRow, window: &Window, cx: &App) -> AnyElement {
    let c = ControlColours::active(cx);
    let report = &skill.report;
    let problem = problem_text(report, cx);
    let broken = problem.is_some();
    let hidden = skill.hidden.is_some();
    let (detail, colour) = if let Some(problem) = problem {
        (problem, c.danger)
    } else if let Some(hidden_by) = skill.hidden {
        let id = match hidden_by {
            HiddenBy::Project => "skills-hidden-by-this-project-s",
            HiddenBy::Mine => "skills-replaced-by-yours",
        };
        (tr_cx(cx, id), c.muted)
    } else if report.files < report.found {
        (first_files_text(report, cx), c.warning)
    } else {
        (
            SharedString::from(report.check.description.clone()),
            c.muted,
        )
    };
    let id = format!("aiSkill_{group:?}_{}", report.folder);
    let warning = broken
        .then(|| icon_element("notice-warning", ICON, c.text, false, window, cx))
        .flatten();
    let about = SharedString::from(format!("{} · {detail}", origin_name(group, cx)));
    let name = SharedString::from(report.folder.clone());
    row(cx)
        .id(SharedString::from(id.clone()))
        .role(accesskit::Role::ListItem)
        .aria_label(name.clone())
        .aria_description(about)
        .px(px(10.0))
        .py(px(4.0))
        .child(div().size(px(ICON)).flex_shrink_0().children(warning))
        .child(
            div()
                .w(px(NAME_WIDTH))
                .flex_shrink_0()
                .truncate()
                .map(|label| {
                    if hidden {
                        label.line_through().text_color(rgba(c.disabled))
                    } else {
                        label.font_weight(FontWeight::BOLD)
                    }
                })
                .child(name),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .min_w(px(CHIP_WIDTH))
                .flex_shrink_0()
                .children(origin_chip(format!("{id}_tier"), group, hidden, cx)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(rgba(colour))
                .child(detail),
        )
        .when(!hidden && !broken, |row| {
            row.child(
                div()
                    .flex_shrink_0()
                    .text_color(rgba(c.muted))
                    .child(tr_count(cx, "options-file-s", report.files)),
            )
        })
        .into_any_element()
}

fn group_header(group: &SkillGroup, cx: &App) -> Div {
    let c = ControlColours::active(cx);
    let title = match group.group {
        Group::Project => tr_cx(cx, "options-this-project"),
        Group::Mine | Group::BuiltIn => origin_name(group.group, cx),
    };
    row(cx)
        .px(px(10.0))
        .py(px(4.0))
        .bg(rgba(c.raised))
        .text_size(px(SMALL_TEXT))
        .text_color(rgba(c.muted))
        .child(
            div()
                .flex_shrink_0()
                .font_weight(FontWeight::BOLD)
                .child(title),
        )
        .child(
            row(cx).flex_1().min_w_0().justify_end().child(
                div()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis_middle()
                    .font_family(UiFont::mono_family(cx))
                    .child(SharedString::from(group.folder.clone())),
            ),
        )
}

fn group_rows(group: &SkillGroup, window: &Window, cx: &App) -> Div {
    let rows = div().flex().flex_col().w_full();
    if !group.rows.is_empty() {
        let skills = group.rows.iter();
        return rows.children(skills.map(|skill| skill_row(group.group, skill, window, cx)));
    }
    let id = if group.group == Group::Project {
        "options-no-skills-in-this-project"
    } else {
        "options-no-skills-of-yours-yet"
    };
    rows.child(
        indented(EMPTY_INSET, cx)
            .py(px(6.0))
            .text_color(rgba(ControlColours::active(cx).muted))
            .child(tr_cx(cx, id)),
    )
}

fn open_made(folder: &Path, cx: &mut App) -> bool {
    let made = std::fs::create_dir_all(folder).is_ok();
    if made {
        cx.open_with_system(folder);
    }
    made
}

impl AiSettingsPageView {
    pub(super) fn set_skills_folder(&mut self, mine: Option<PathBuf>, cx: &mut Context<Self>) {
        self.skills.mine = mine;
        self.read_skill_folders(cx);
    }

    pub(super) fn set_skills_project(&mut self, project: Option<PathBuf>, cx: &mut Context<Self>) {
        if self.skills.project != project {
            self.skills.project = project;
            self.read_skill_folders(cx);
        }
    }

    pub(super) fn read_skill_folders(&mut self, cx: &mut Context<Self>) {
        let (mine, project) = (self.skills.mine.clone(), self.skills.project.clone());
        let read = cx
            .background_executor()
            .spawn(async move { read_skills(mine.as_deref(), project.as_deref()) });
        self.skills.reading = Some(cx.spawn(async move |this, cx| {
            let groups = read.await;
            let _ = this.update(cx, |this, cx| {
                this.skills.groups = groups;
                cx.notify();
            });
        }));
    }

    fn open_skill_folder(&mut self, folder: &Path, cx: &mut Context<Self>) {
        if open_made(folder, cx) {
            self.read_skill_folders(cx);
        }
    }

    pub(super) fn skills_section(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let line = rgba(ControlColours::active(cx).line);
        let guide = LinkButton::new("aiSkillsGuide", tr_cx(cx, "options-about-skills"))
            .icon("help")
            .on_click(|_, _, cx| cx.open_url(GUIDE_URL))
            .into_any_element();
        let groups = self.skills.groups.iter().enumerate().map(|(index, group)| {
            div()
                .flex()
                .flex_col()
                .w_full()
                .when(index > 0, |group| group.border_t_1().border_color(line))
                .child(group_header(group, cx))
                .child(group_rows(group, window, cx))
        });
        let list = div()
            .flex()
            .flex_col()
            .w_full()
            .border_1()
            .border_color(line)
            .rounded(px(BOX_RADIUS))
            .children(groups);
        let note = match self.skills.broken() {
            0 if self.skills.project.is_some() => {
                tr_cx(cx, "options-threads-started-in-this-window")
            }
            0 => tr_cx(cx, "options-hikari-ai-reads-a-skill"),
            broken => tr_count(cx, "options-skill-s-can-t-be", broken),
        };
        let rows = div()
            .child(list)
            .child(self.skill_buttons(cx))
            .child(muted_text(0.0, note, cx));
        section(tr_cx(cx, "options-skills"), true, Some(guide), rows, cx)
    }

    fn skill_buttons(&self, cx: &mut Context<Self>) -> Div {
        let mut buttons = row(cx);
        if let Some(mine) = self.skills.mine.clone() {
            buttons = buttons.child(
                Button::new("aiSkillsOpenFolder", tr_cx(cx, "options-open-folder"))
                    .icon("folder-open")
                    .on_click(cx.listener(move |this, _, _, cx| this.open_skill_folder(&mine, cx))),
            );
        }
        if let Some(project) = &self.skills.project {
            let folder = SkillTiers::project_folder(project);
            buttons = buttons.child(
                Button::new(
                    "aiSkillsOpenProjectFolder",
                    tr_cx(cx, "options-open-project-folder"),
                )
                .icon("project")
                .on_click(cx.listener(move |this, _, _, cx| this.open_skill_folder(&folder, cx))),
            );
        }
        buttons.child(
            ToolButton::new(
                "aiSkillsRefresh",
                "refresh",
                tr_cx(cx, "options-read-the-folders-again"),
            )
            .on_click(cx.listener(|this, _, _, cx| this.read_skill_folders(cx))),
        )
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::{env, fs, process};

    use hikari_api::skill_check::SkillProblem;

    use super::{BUILT_IN, Group, HiddenBy, SkillGroup, read_skills};

    fn files_below(folder: &Path) -> usize {
        fs::read_dir(folder)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .map(|path| if path.is_dir() { files_below(&path) } else { 1 })
            .sum()
    }

    fn add_skill(folder: &Path, name: &str) {
        let folder = folder.join(name);
        fs::create_dir_all(&folder).unwrap();
        let text = format!("---\nname: {name}\ndescription: Test.\n---\nText\n");
        fs::write(folder.join("SKILL.md"), text).unwrap();
    }

    fn hidden(groups: &[SkillGroup], group: Group) -> Vec<(&str, Option<HiddenBy>)> {
        let group = groups.iter().find(|found| found.group == group).unwrap();
        let rows = group.rows.iter();
        rows.map(|row| (row.report.folder.as_str(), row.hidden))
            .collect()
    }

    #[test]
    fn built_in_skills_are_the_ones_the_ai_component_ships() {
        let shipped = Path::new(env!("CARGO_MANIFEST_DIR")).join("../ai-sidecar/skills");
        assert_eq!(fs::read_dir(&shipped).unwrap().count(), BUILT_IN.len());
        for row in &read_skills(None, None).last().unwrap().rows {
            assert_eq!(row.report.check.problem, SkillProblem::None);
            let files = files_below(&shipped.join(&row.report.folder));
            assert_eq!(row.report.files, files, "{}", row.report.folder);
        }
    }

    #[test]
    fn a_project_skill_hides_yours_and_yours_replaces_a_built_in_one() {
        let folder = env::temp_dir().join(format!("hikari-skills-page-{}", process::id()));
        let mine = folder.join("mine");
        let project = folder.join("show");
        add_skill(&mine, "notes");
        add_skill(&mine, "typesetting");
        add_skill(&project.join(".hikari/skills"), "notes");
        add_skill(&project.join(".hikari/skills"), "translation");

        let groups = read_skills(Some(&mine), Some(&project));
        fs::remove_dir_all(&folder).unwrap();

        assert_eq!(
            hidden(&groups, Group::Project),
            [("notes", None), ("translation", None)]
        );
        assert_eq!(
            hidden(&groups, Group::Mine),
            [("notes", Some(HiddenBy::Project)), ("typesetting", None)]
        );
        assert_eq!(
            hidden(&groups, Group::BuiltIn),
            [
                ("bulk-code-edit", None),
                ("episode-swarm", None),
                ("fonts-and-typography", None),
                ("hss-authoring", None),
                ("karaoke-templater", None),
                ("node-editor", None),
                ("translation", Some(HiddenBy::Project)),
                ("typesetting", Some(HiddenBy::Mine)),
                ("video-cut-mux-burn", None),
            ]
        );
    }
}
