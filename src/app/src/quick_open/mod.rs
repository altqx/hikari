mod commands;
mod lists;

use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;

use gpui::{
    App, AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render, Subscription,
    Task, Window, div,
};
use hikari_automation_ui::{AutomationRuntimeEvent, AutomationRuntimeHandle};
use hikari_document::{DraftChange, Selection};
use hikari_i18n::FluentArgs;
use hikari_panel_explorer::{ProjectFileSearch, open_project_file};
use hikari_panel_video::video_panel_in;
use hikari_plugins_ui::run_palette_command;
use hikari_settings::{WindowId, ids};
use hikari_shell::controls::{QuickPick, QuickPickEvent, QuickPickOptions, QuickPlace};
use hikari_shell::{
    CommandRegistry, DocumentSessionEntity, I18nHandle, LayoutKind, LocaleChanged, SettingsHandle,
    WorkspaceHandle, api_open_panel, apply_layout, shell_window_of, show_line_in_grid, show_panel,
};
use hikari_subtitle::LineId;
use hikari_workspace::explorer::FileKind;
use hikari_workspace::explorer_model::ScannedFile;
use hikari_workspace::quick_pick::{QuickPickItem, QuickPickMatchField};
use serde_json::{Value, json};

const HANG_FROM: f32 = 8.0;
const RECENT_COMMANDS_KEPT: usize = 10;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Mode {
    Files,
    Commands,
    Lines,
    Time,
    Styles,
    View,
    Help,
}

const PREFIXES: [(&str, Mode, &str); 6] = [
    (">", Mode::Commands, "quick-pick-run-a-command"),
    (":", Mode::Lines, "quick-pick-go-to-a-line-by"),
    ("@", Mode::Time, "quick-pick-go-to-a-time-or"),
    ("#", Mode::Styles, "quick-pick-apply-a-style"),
    ("view ", Mode::View, "quick-pick-show-a-panel-or-switch"),
    ("?", Mode::Help, "quick-pick-list-these-searches"),
];

fn parse(text: &str) -> (Mode, &str) {
    for (prefix, mode, _) in PREFIXES {
        if let Some((typed, rest)) = text.split_at_checked(prefix.len())
            && typed.eq_ignore_ascii_case(prefix)
        {
            return (mode, rest.trim_start());
        }
    }
    (Mode::Files, text)
}

fn cuts_lone_prefix(before: &str, after: &str) -> bool {
    let (mode, rest) = parse(before);
    mode != Mode::Files
        && rest.is_empty()
        && after.len() < before.len()
        && before.starts_with(after)
}

#[derive(Clone, Debug, PartialEq)]
enum Target {
    Prefix(&'static str),
    Command(String),
    PluginCommand(String),
    RecentFile(PathBuf),
    ProjectFile(PathBuf, FileKind),
    Line(LineId),
    Frame(i64),
    Style { name: String, lines: usize },
    Panel(String),
    Layout { kind: LayoutKind, name: String },
}

#[derive(Default)]
struct Listing {
    entries: Vec<(QuickPickItem, Target)>,
    foot: String,
    empty: String,
    checking: bool,
}

fn tr(id: &str, cx: &App) -> String {
    let i18n = cx.global::<I18nHandle>().0.read(cx);
    i18n.runtime().get(id).into_owned()
}

fn tr_count(id: &str, count: usize, cx: &App) -> String {
    tr_with(id, &[], Some(count), cx)
}

fn tr_with(id: &str, values: &[&str], count: Option<usize>, cx: &App) -> String {
    let mut args = FluentArgs::new();
    for (index, value) in values.iter().enumerate() {
        args.set(format!("arg{}", index + 1), *value);
    }
    if let Some(count) = count {
        args.set("count", count as i64);
    }
    let i18n = cx.global::<I18nHandle>().0.read(cx);
    i18n.runtime().format(id, &args)
}

fn session_in(shell: WindowId, cx: &App) -> Option<Entity<DocumentSessionEntity>> {
    let workspace = cx.try_global::<WorkspaceHandle>()?.0.read(cx);
    workspace.session_entity(workspace.active_in(shell)?)
}

fn selected_count(shell: WindowId, cx: &App) -> usize {
    session_in(shell, cx).map_or(0, |session| session.read(cx).selection().selected.len())
}

/// qt-final's Quick Open and command palette: one list whose typed prefix chooses what it searches.
pub(crate) struct QuickOpen {
    shell: WindowId,
    pick: Entity<QuickPick>,
    built: Option<Mode>,
    targets: HashMap<String, Target>,
    empty: String,
    foot: String,
    project_files: Vec<ScannedFile>,
    search: Option<Task<()>>,
    checking_macros: bool,
    macro_changes: Option<Subscription>,
    _picked: Subscription,
    _language: Option<Subscription>,
}

impl QuickOpen {
    pub(crate) fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let pick = cx.new(|cx| QuickPick::new(window, cx));
        let i18n = cx.try_global::<I18nHandle>().map(|i18n| i18n.0.clone());
        let language = i18n.map(|i18n| {
            cx.subscribe_in(&i18n, window, |this, _, _: &LocaleChanged, window, cx| {
                this.built = None;
                this.refresh(window, cx);
            })
        });
        Self {
            shell: shell_window_of(window.window_handle().window_id(), cx).unwrap_or(WindowId(0)),
            _picked: cx.subscribe_in(&pick, window, Self::on_pick),
            _language: language,
            pick,
            built: None,
            targets: HashMap::new(),
            empty: String::new(),
            foot: String::new(),
            project_files: Vec::new(),
            search: None,
            checking_macros: false,
            macro_changes: None,
        }
    }

    pub(crate) fn show(
        &mut self,
        prefix: &str,
        typed: &str,
        title_height: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let open = self.pick.read(cx).is_open();
        let text = if open {
            let rest = parse(self.pick.read(cx).text()).1.to_owned();
            format!("{prefix}{rest}{typed}")
        } else {
            format!("{prefix}{typed}")
        };
        self.pick.update(cx, |pick, cx| {
            if open {
                pick.set_text(&text, window, cx);
                return;
            }
            let options = QuickPickOptions {
                own_filter: true,
                place: QuickPlace::Top {
                    hang_from: title_height + HANG_FROM,
                },
                ..QuickPickOptions::default()
            };
            pick.show(options, &text, window, cx);
        });
        if !open {
            self.built = None;
            self.find_project_files(window, cx);
            self.follow_macros(window, cx);
        }
        self.refresh(window, cx);
    }

    #[cfg(test)]
    pub(crate) fn shown_text(&self, cx: &App) -> Option<String> {
        let pick = self.pick.read(cx);
        pick.is_open().then(|| pick.text().to_owned())
    }

    fn find_project_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.project_files.clear();
        self.search = ProjectFileSearch::new(self.shell, cx).map(|search| {
            let found = cx.background_spawn(async move { search.run() });
            cx.spawn_in(window, async move |this, cx| {
                let found = found.await;
                let _ = this.update_in(cx, |this, window, cx| {
                    this.search = None;
                    this.project_files = found;
                    this.rebuild(Mode::Files, window, cx);
                    if let Some(mode) = this.built {
                        this.describe(mode, window, cx);
                    }
                });
            })
        });
    }

    fn follow_macros(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let runtime = cx.try_global::<AutomationRuntimeHandle>();
        self.macro_changes = runtime.map(|handle| handle.0.clone()).map(|runtime| {
            cx.subscribe_in(&runtime, window, |this, _, event, window, cx| {
                if matches!(event, AutomationRuntimeEvent::Changed) {
                    this.rebuild(Mode::Commands, window, cx);
                }
            })
        });
    }

    fn list(&self, mode: Mode, query: &str, cx: &mut App) -> Listing {
        match mode {
            Mode::Files => lists::files(self.shell, &self.project_files, cx),
            Mode::Commands => commands::commands(cx),
            Mode::Lines => lists::lines(self.shell, query, cx),
            Mode::Time => lists::time(self.shell, query, cx),
            Mode::Styles => lists::styles(self.shell, cx),
            Mode::View => lists::view(cx),
            Mode::Help => lists::help(cx),
        }
    }

    fn refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.pick.read(cx).is_open() {
            return;
        }
        let text = self.pick.read(cx).text().to_owned();
        let (mode, query) = parse(&text);
        let entered = self.built.replace(mode) != Some(mode);
        if entered && mode == Mode::Commands {
            commands::check_macros(cx);
        }
        self.fill(mode, query, entered, window, cx);
    }

    /// Lists `mode` again when it is the one shown.
    fn rebuild(&mut self, mode: Mode, window: &mut Window, cx: &mut Context<Self>) {
        if self.built == Some(mode) && self.pick.read(cx).is_open() {
            let text = self.pick.read(cx).text().to_owned();
            self.fill(mode, parse(&text).1, true, window, cx);
        }
    }

    fn fill(
        &mut self,
        mode: Mode,
        query: &str,
        rebuild: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let follows_query = matches!(mode, Mode::Lines | Mode::Time);
        let items = (rebuild || follows_query).then(|| {
            let listing = self.list(mode, query, cx);
            self.foot = listing.foot;
            self.empty = listing.empty;
            self.checking_macros = listing.checking;
            let (items, targets): (Vec<_>, Vec<_>) = listing.entries.into_iter().unzip();
            let ids = items.iter().map(|item| item.id.clone());
            self.targets = ids.zip(targets).collect();
            items
        });
        self.pick.update(cx, |pick, cx| {
            pick.change(
                |model| {
                    model.set_keep_order(mode == Mode::Help);
                    model.set_filtering(!follows_query);
                    model.set_match_on(match mode {
                        Mode::Files | Mode::Commands => vec![QuickPickMatchField::Description],
                        _ => Vec::new(),
                    });
                    model.set_filter(if follows_query { "" } else { query });
                    if let Some(items) = items {
                        model.set_items(items);
                    }
                },
                cx,
            );
        });
        self.describe(mode, window, cx);
    }

    fn describe(&mut self, mode: Mode, window: &mut Window, cx: &mut Context<Self>) {
        if mode == Mode::Styles {
            self.foot = self.style_foot(cx);
        }
        let (name, placeholder) = if mode == Mode::Commands {
            (
                "quick-pick-command-palette-12614ee4",
                "quick-pick-type-the-name-of-a",
            )
        } else {
            (
                "quick-pick-quick-open-d69c898b",
                "quick-pick-search-files-by-name-type",
            )
        };
        let counted = match mode {
            Mode::Commands => "quick-pick-commands",
            Mode::Files => "quick-pick-files",
            _ => "quick-pick-results",
        };
        let (name, placeholder) = (tr(name, cx), tr(placeholder, cx));
        let count_text = tr_count(counted, self.pick.read(cx).model().count(), cx);
        let busy = self.search.is_some() || (mode == Mode::Commands && self.checking_macros);
        self.pick.update(cx, |pick, cx| {
            pick.configure(
                |options| {
                    options.accessible_name = name;
                    options.placeholder = placeholder;
                    options.count_text = count_text;
                    options.foot = self.foot.clone();
                    options.empty_text = Some(self.empty.clone());
                    options.busy = busy;
                },
                window,
                cx,
            );
        });
    }

    fn style_foot(&self, cx: &App) -> String {
        let current = self.pick.read(cx).model().current_id();
        let Some(Target::Style { name, lines }) = current.and_then(|id| self.targets.get(id))
        else {
            return String::new();
        };
        let selected = Some(selected_count(self.shell, cx));
        let applies = tr_with("quick-pick-enter-applies-to-lines", &[name], selected, cx);
        let selects = tr_count("quick-pick-shift-enter-selects-its-lines", *lines, cx);
        format!("{applies} · {selects}")
    }

    fn on_pick(
        &mut self,
        _: &Entity<QuickPick>,
        event: &QuickPickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            QuickPickEvent::Edited { before, after } => {
                if cuts_lone_prefix(before, after) {
                    self.pick
                        .update(cx, |pick, cx| pick.set_text("", window, cx));
                }
                self.refresh(window, cx);
            }
            QuickPickEvent::Current(_) if self.built == Some(Mode::Styles) => {
                self.describe(Mode::Styles, window, cx);
            }
            QuickPickEvent::Accepted(id) => {
                let Some(target) = self.targets.get(id).cloned() else {
                    return;
                };
                if let Target::Prefix(prefix) = target {
                    self.pick
                        .update(cx, |pick, cx| pick.set_text(prefix, window, cx));
                    self.refresh(window, cx);
                    return;
                }
                self.finish(window, cx);
                let show_in_folder = window.modifiers().secondary(cx)
                    && window.modifiers().number_of_modifiers() == 1;
                let shell = self.shell;
                window.defer(cx, move |window, cx| {
                    run(shell, target, show_in_folder, window, cx);
                });
            }
            QuickPickEvent::Secondary(Some(id)) => {
                if let Some(Target::Style { name, .. }) = self.targets.get(id).cloned() {
                    self.finish(window, cx);
                    select_lines_with_style(self.shell, &name, cx);
                }
            }
            _ => {}
        }
    }

    fn finish(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.pick.update(cx, |pick, cx| pick.finish(window, cx));
    }
}

impl Render for QuickOpen {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().child(self.pick.clone())
    }
}

fn run(shell: WindowId, target: Target, show_in_folder: bool, window: &mut Window, cx: &mut App) {
    match target {
        Target::Prefix(_) => {}
        Target::Command(command) => {
            remember_command(&command, cx);
            dispatch(&command, &Value::Null, window, cx);
        }
        Target::PluginCommand(command) => {
            remember_command(&command, cx);
            if let Err(reason) = run_palette_command(&command, cx) {
                eprintln!("quick open: {command}: {reason}");
            }
        }
        Target::RecentFile(path) if show_in_folder => cx.reveal_path(&path),
        Target::RecentFile(path) => {
            let args = json!({ "file": path.to_string_lossy() });
            dispatch("GLOBAL_OPEN_SUBS", &args, window, cx);
        }
        Target::ProjectFile(path, kind) => open_project_file(&path, kind, window, cx),
        Target::Line(line) => {
            if let Some(session) = session_in(shell, cx) {
                session.update(cx, |session, cx| {
                    session.set_selection(Selection::single(line), cx)
                });
                let document = cx
                    .try_global::<WorkspaceHandle>()
                    .and_then(|workspace| workspace.0.read(cx).active_in(shell));
                if let Some(document) = document {
                    show_line_in_grid(document, line, cx);
                }
            }
        }
        Target::Frame(frame) => {
            if let Some(video) = video_panel_in(shell, cx) {
                video.update(cx, |video, cx| video.stop_at_frame(frame, window, cx));
            }
        }
        Target::Style { name, .. } => apply_style(shell, &name, cx),
        Target::Panel(panel) => {
            let _ = api_open_panel(&panel, cx) || show_panel(&panel, cx);
        }
        Target::Layout { kind, name } => {
            apply_layout(kind, &name, cx);
        }
    }
}

fn dispatch(command: &str, args: &Value, window: &mut Window, cx: &mut App) {
    if let Err(err) = CommandRegistry::dispatch_global(command, args, Some(window), cx) {
        eprintln!("quick open: {command}: {err}");
    }
}

pub(crate) fn store_recent_commands(commands: Vec<String>, cx: &mut App) {
    if let Some(settings) = cx.try_global::<SettingsHandle>().map(|h| h.0.clone()) {
        settings.update(cx, |settings, cx| {
            let _ = settings.set(ids::RECENT_COMMANDS, commands, cx);
        });
    }
}

fn recent_commands(cx: &App) -> Vec<String> {
    cx.try_global::<SettingsHandle>()
        .map(|settings| {
            settings
                .0
                .read(cx)
                .list(ids::RECENT_COMMANDS, WindowId::YOURS)
        })
        .unwrap_or_default()
}

fn remember_command(command: &str, cx: &mut App) {
    let mut recent = recent_commands(cx);
    recent.retain(|other| other != command);
    recent.insert(0, command.to_owned());
    recent.truncate(RECENT_COMMANDS_KEPT);
    store_recent_commands(recent, cx);
}

fn apply_style(shell: WindowId, style: &str, cx: &mut App) {
    let Some(session) = session_in(shell, cx) else {
        return;
    };
    session.update(cx, |session, cx| {
        session.update_session(cx, |session| {
            let Some(active) = session.selection().active else {
                return;
            };
            let change = DraftChange {
                style: Some(style.as_bytes().to_vec()),
                ..DraftChange::default()
            };
            if !session.edit_draft(active, &change) {
                return;
            }
            if session.selection().selected.len() > 1 {
                session.commit_draft_to_selected(b"Editing multiple lines", false, None, None);
            } else {
                session.commit_draft();
            }
        });
    });
}

fn select_lines_with_style(shell: WindowId, style: &str, cx: &mut App) {
    let Some(session) = session_in(shell, cx) else {
        return;
    };
    let shown = hikari_tools_ui::shown_lines(cx);
    session.update(cx, |session, cx| {
        let lines = session.document().lines();
        let selected: BTreeSet<LineId> = lines
            .filter(|line| line.style == style.as_bytes())
            .map(|line| line.id)
            .filter(|id| shown.as_ref().is_none_or(|shown| shown.contains(id)))
            .collect();
        let first = session
            .document()
            .lines()
            .map(|line| line.id)
            .find(|id| selected.contains(id));
        let current = session.selection().active;
        let active = match current {
            Some(line) if selected.is_empty() || selected.contains(&line) => Some(line),
            _ => first,
        };
        let selection = Selection {
            active,
            selected,
            anchor: active,
            extent: None,
        };
        session.set_selection(selection, cx);
    });
}

#[cfg(test)]
mod tests {
    use gpui::{
        BorrowAppContext as _, FocusHandle, Global, InteractiveElement as _, Styled as _,
        TestAppContext, VisualTestContext,
    };
    use hikari_ass::load_ass;
    use hikari_document::SubtitleDocument;
    use hikari_i18n::I18n;
    use hikari_settings::Defaults;
    use hikari_shell::{
        I18nEntity, SettingsEntity, WorkspaceEntity, install_shell_globals, route_shell_keys,
    };

    use super::*;

    const SCRIPT: &str = "[Script Info]\nScriptType: v4.00+\n\n[V4+ Styles]\n\
        Format: Name, Fontname, Fontsize\nStyle: Default,Arial,20\nStyle: Sign,Verdana,30\n\n\
        [Events]\n\
        Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
        Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,one\n\
        Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,two\n\
        Dialogue: 0,0:00:05.00,0:00:06.00,Sign,,0,0,0,,three\n";

    struct FocusProbe {
        editor: FocusHandle,
        ran: Vec<bool>,
    }

    impl Global for FocusProbe {}

    struct Root {
        editor: FocusHandle,
        quick_open: Entity<QuickOpen>,
    }

    impl Render for Root {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            route_shell_keys(div())
                .size_full()
                .child(div().track_focus(&self.editor).size_full())
                .child(self.quick_open.clone())
        }
    }

    fn open(cx: &mut TestAppContext) -> (Entity<Root>, &mut VisualTestContext) {
        cx.update(|cx| {
            install_shell_globals(cx);
            let i18n = cx.new(|_| I18nEntity::new(I18n::bundled()));
            cx.set_global(I18nHandle(i18n));
            let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
            cx.set_global(SettingsHandle(settings));
            let workspace = cx.new(|_| WorkspaceEntity::new());
            workspace.update(cx, |workspace, cx| {
                let parts = load_ass(SCRIPT.as_bytes()).document;
                workspace.create_unsaved(SubtitleDocument::new(parts), cx);
            });
            cx.set_global(WorkspaceHandle(workspace));
        });
        cx.add_window_view(|window, cx| {
            let editor = cx.focus_handle().tab_stop(true);
            window.focus(&editor, cx);
            Root {
                editor,
                quick_open: cx.new(|cx| QuickOpen::new(window, cx)),
            }
        })
    }

    fn show(prefix: &str, root: &Entity<Root>, cx: &mut VisualTestContext) {
        root.update_in(cx, |root, window, cx| {
            root.quick_open.update(cx, |quick_open, cx| {
                quick_open.show(prefix, "", 0.0, window, cx);
            });
        });
        cx.run_until_parked();
    }

    fn text(root: &Entity<Root>, cx: &mut VisualTestContext) -> String {
        root.read_with(cx, |root, cx| root.quick_open.read(cx).shown_text(cx))
            .expect("Quick Open is open")
    }

    fn first_label(root: &Entity<Root>, cx: &mut VisualTestContext) -> Option<String> {
        root.read_with(cx, |root, cx| {
            let pick = root.quick_open.read(cx).pick.read(cx);
            pick.model().items().first().map(|item| item.label.clone())
        })
    }

    fn current_label(root: &Entity<Root>, cx: &mut VisualTestContext) -> Option<String> {
        root.read_with(cx, |root, cx| {
            let pick = root.quick_open.read(cx).pick.read(cx);
            pick.model().current_item().map(|item| item.label.clone())
        })
    }

    fn set_language(tag: &str, cx: &mut VisualTestContext) {
        cx.update(|_, cx| {
            let i18n = cx.global::<I18nHandle>().0.clone();
            i18n.update(cx, |i18n, cx| i18n.set_language(tag, cx));
        });
        cx.run_until_parked();
    }

    fn styles_and_selection(cx: &mut VisualTestContext) -> (Vec<String>, Vec<usize>) {
        cx.update(|_, cx| {
            let session = session_in(WindowId(0), cx).unwrap();
            let session = session.read(cx);
            let styles = session.document().lines();
            let styles = styles.map(|line| String::from_utf8_lossy(&line.style).into_owned());
            let selected = session.selection().selected.iter();
            let rows = selected.filter_map(|line| session.document().row(*line));
            (styles.collect(), rows.collect())
        })
    }

    #[gpui::test]
    fn the_palette_edits_its_text_and_gives_the_focus_back_before_a_command_runs(
        cx: &mut TestAppContext,
    ) {
        let (root, cx) = open(cx);
        let editor = root.read_with(cx, |root, _| root.editor.clone());
        cx.update(|_, cx| {
            let ran = Vec::new();
            cx.set_global(FocusProbe { editor, ran });
            cx.update_global::<CommandRegistry, _>(|registry, _| {
                registry.register_handler("GLOBAL_ABOUT", |_, window, cx| {
                    let window = window.expect("a window");
                    let focused = cx.global::<FocusProbe>().editor.is_focused(window);
                    cx.global_mut::<FocusProbe>().ran.push(focused);
                    Ok(Value::Null)
                });
            });
        });

        show(">", &root, cx);
        cx.simulate_input("un");
        cx.simulate_keystrokes("tab");
        cx.simulate_input("do");
        assert_eq!(text(&root, cx), ">undo");
        show("", &root, cx);
        assert_eq!(text(&root, cx), "undo");
        cx.simulate_keystrokes("ctrl-a");
        cx.simulate_input(">");
        assert_eq!(current_label(&root, cx), first_label(&root, cx));
        cx.simulate_keystrokes("ctrl-a");
        cx.simulate_input("view ");
        cx.simulate_keystrokes("backspace");
        assert_eq!(text(&root, cx), "");
        cx.simulate_keystrokes("escape");
        assert!(cx.update(|window, cx| cx.global::<FocusProbe>().editor.is_focused(window)));

        show(">", &root, cx);
        cx.simulate_input("about");
        let english = first_label(&root, cx);
        set_language("pl", cx);
        assert_ne!(first_label(&root, cx), english);
        set_language("en", cx);
        assert_eq!(first_label(&root, cx), english);
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        cx.update(|_, cx| {
            assert_eq!(cx.global::<FocusProbe>().ran, [true]);
            assert_eq!(recent_commands(cx), ["GLOBAL_ABOUT"]);
        });
    }

    #[gpui::test]
    fn lines_times_and_styles_reach_the_document(cx: &mut TestAppContext) {
        let (root, cx) = open(cx);
        let choose = |typed: &str, key: &str, cx: &mut VisualTestContext| {
            show(typed, &root, cx);
            cx.simulate_keystrokes(key);
            cx.run_until_parked();
            styles_and_selection(cx)
        };
        assert_eq!(choose(": 2", "enter", cx).1, [1]);
        assert_eq!(choose("@0:01.5", "enter", cx).1, [0]);
        assert_eq!(choose("@0:04.5", "enter", cx).1, [2]);
        assert_eq!(choose("#default", "shift-enter", cx).1, [0, 1]);

        let (styles, selected) = choose("#sign", "enter", cx);
        assert_eq!(styles, ["Sign", "Sign", "Sign"]);
        assert_eq!(selected, [0, 1]);
        cx.update(|_, cx| {
            let session = session_in(WindowId(0), cx).unwrap();
            session.update(cx, |session, cx| session.undo(cx));
        });
        let (styles, _) = styles_and_selection(cx);
        assert_eq!(styles, ["Default", "Default", "Sign"]);
    }
}
