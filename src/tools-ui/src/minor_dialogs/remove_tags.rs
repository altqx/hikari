use std::cell::Cell;
use std::collections::BTreeSet;
use std::rc::Rc;
use std::time::Duration;

use gpui::accesskit::Role;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, AppContext as _, Context, ElementId, Entity, EventEmitter, FocusHandle,
    Focusable, InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, Render,
    ScrollHandle, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Task,
    Window, div, px, size,
};
use hikari_dock::{
    BasePanel, DockPanelEntry, DockPlacement, Panel, PanelEvent, PanelInfo, PanelState,
};
use hikari_document::LineId;
use hikari_editor_core::tag_cleanup::{
    BlockScope, CleanupOptions, TagCleanupOptions, TagFamilies, TagFamily, apply,
};
use hikari_i18n::FluentValue;
use hikari_settings::{WindowId, ids};
use hikari_shell::controls::{CheckBox, ScrollBar};
use hikari_shell::{
    I18nEntity, I18nHandle, LocaleChanged, LocaleDirectionExt as _, PanelAction, PanelDescriptor,
    PanelRegistration, ShownLines, WorkspaceHandle, panel_padding_px, post_undo_notice,
    program_direction, request_panel_in, set_setting,
};
use hikari_theme::{TypeRole, UiFont, UiFontStyled as _};
use hikari_tools::tag_removal::{
    TagRemovalChange, TagRemovalLines, remove_tags_with, tag_removal_changes_with,
};
use serde_json::{Map, Value, json};

use super::kit::{
    self, Palette, body_column, button, checkbox, combo, flat_button, heading, label, list_bar,
    list_frame, mirrored_row, tr, tr_args,
};
use super::{active_session, setting_text};
use crate::shift_parts::measure_width;
use crate::shift_times_panel::focus_grid;
use crate::timing_assistant::text_width;
use crate::timing_postprocessor_panel::settings_window;

pub const REMOVE_TAGS_PANEL_NAME: &str = "RemoveTags";
const TITLE: &str = "tags-remove-tags-a50d96fa";
const PREVIEW_ROWS: usize = 200;
const REFRESH_DELAY: Duration = Duration::from_millis(120);
const GAP: f32 = 8.0;
const COLUMN_GAP: f32 = 12.0;
const MOST_COLUMNS: usize = 4;
const WIDE: f32 = 640.0;
const WIDE_FORM: f32 = 420.0;
const LEAST_FORM: f32 = 160.0;
const LEAST_PREVIEW: f32 = 120.0;

const FAMILIES: [(TagFamily, &str, &str); 22] = [
    (TagFamily::Colour, "tags-colour", "\\c \\1c \\2c \\3c \\4c"),
    (
        TagFamily::Alpha,
        "tags-alpha",
        "\\alpha \\1a \\2a \\3a \\4a",
    ),
    (TagFamily::Border, "tags-border", "\\bord \\xbord \\ybord"),
    (TagFamily::Shadow, "tags-shadow", "\\shad \\xshad \\yshad"),
    (TagFamily::Blur, "tags-blur", "\\blur \\be"),
    (TagFamily::Font, "tags-font", "\\fn \\fs \\fe"),
    (TagFamily::Scale, "tags-scale", "\\fscx \\fscy"),
    (TagFamily::Spacing, "tags-spacing", "\\fsp"),
    (TagFamily::Rotation, "tags-rotation", "\\frz \\frx \\fry"),
    (TagFamily::Shear, "tags-shear", "\\fax \\fay"),
    (
        TagFamily::FontStyle,
        "tags-bold-italic-underline-strikeout",
        "\\b \\i \\u \\s",
    ),
    (TagFamily::Position, "tags-position", "\\pos \\move"),
    (TagFamily::Origin, "tags-origin", "\\org"),
    (TagFamily::Alignment, "tags-alignment", "\\an \\a"),
    (TagFamily::Clip, "tags-clip", "\\clip \\iclip"),
    (TagFamily::Fade, "tags-fade", "\\fad \\fade"),
    (TagFamily::Transform, "tags-transforms", "\\t"),
    (TagFamily::Karaoke, "tags-karaoke", "\\k \\K \\kf \\ko \\kt"),
    (TagFamily::Reset, "tags-reset", "\\r"),
    (TagFamily::WrapStyle, "tags-wrap-style", "\\q"),
    (TagFamily::Drawing, "tags-drawing", "\\p \\pbo"),
    (TagFamily::Other, "tags-other-tags", ""),
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Cleanup {
    RemoveComments,
    MergeBlocks,
    DropRedundant,
    CleanTags,
    DeleteEmptyLines,
}

const CLEANUPS: [(Cleanup, &str, &str); 5] = [
    (
        Cleanup::RemoveComments,
        "removeComments",
        "tags-remove-comments",
    ),
    (
        Cleanup::MergeBlocks,
        "mergeBlocks",
        "tags-merge-adjacent-tag-blocks",
    ),
    (
        Cleanup::DropRedundant,
        "dropRedundant",
        "tags-drop-overridden-tags",
    ),
    (Cleanup::CleanTags, "cleanTags", "tags-clean-tags-rules"),
    (
        Cleanup::DeleteEmptyLines,
        "deleteEmptyLines",
        "tags-delete-lines-left-empty",
    ),
];

const SCOPES: [&str; 3] = ["all", "start", "inline"];

pub(super) fn show(shell: WindowId, cx: &mut App) {
    request_panel_in(shell, REMOVE_TAGS_PANEL_NAME, PanelAction::Show, cx);
}

#[derive(Default)]
struct Preview {
    changed: usize,
    deleted: usize,
    rows: Vec<TagRemovalChange>,
    more: usize,
}

struct RemoveTagsPanel {
    shell: WindowId,
    focus: FocusHandle,
    form_scroll: ScrollHandle,
    preview_scroll: ScrollHandle,
    width: Rc<Cell<f32>>,
    families: BTreeSet<usize>,
    cleanup: BTreeSet<&'static str>,
    whole_file: bool,
    scope: usize,
    preview: Preview,
    stale: bool,
    refreshing: Option<Task<()>>,
    session: Option<Subscription>,
    _subs: Vec<Subscription>,
}

impl RemoveTagsPanel {
    fn new(shell: WindowId, cx: &mut Context<Self>) -> Self {
        let remembered: Map<String, Value> =
            serde_json::from_str(&setting_text(ids::TAGS_REMOVE_OPTIONS, shell, cx))
                .unwrap_or_default();
        let families = remembered
            .get("families")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_u64)
                    .map(|f| f as usize)
                    .filter(|f| *f < FAMILIES.len())
                    .collect()
            })
            .unwrap_or_default();
        let cleanup = remembered
            .get("cleanup")
            .and_then(Value::as_object)
            .map(|o| {
                CLEANUPS
                    .iter()
                    .filter(|(_, key, _)| o.get(*key).and_then(Value::as_bool) == Some(true))
                    .map(|(_, key, _)| *key)
                    .collect()
            })
            .unwrap_or_default();
        let whole_file = remembered.get("lines").and_then(Value::as_str) == Some("file");
        let scope = remembered
            .get("scope")
            .and_then(Value::as_str)
            .and_then(|s| SCOPES.iter().position(|x| *x == s))
            .unwrap_or(0);
        let mut subs = vec![cx.observe_global::<ShownLines>(Self::schedule)];
        if let Some(i18n) = cx.try_global::<I18nHandle>().map(|h| h.0.clone()) {
            subs.push(cx.subscribe(&i18n, |_, _, _: &LocaleChanged, cx| cx.notify()));
        }
        if let Some(workspace) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) {
            subs.push(cx.observe(&workspace, |this, _, cx| {
                this.watch_session(cx);
                this.schedule(cx);
            }));
        }
        let mut this = Self {
            shell,
            focus: cx.focus_handle(),
            form_scroll: ScrollHandle::new(),
            preview_scroll: ScrollHandle::new(),
            width: Rc::default(),
            families,
            cleanup,
            whole_file,
            scope,
            preview: Preview::default(),
            stale: true,
            refreshing: None,
            session: None,
            _subs: subs,
        };
        this.watch_session(cx);
        this
    }

    fn watch_session(&mut self, cx: &mut Context<Self>) {
        let session = active_session(self.shell, cx);
        self.session =
            session.map(|(_, session)| cx.observe(&session, |this, _, cx| this.schedule(cx)));
    }

    fn schedule(&mut self, cx: &mut Context<Self>) {
        self.stale = true;
        self.refreshing = None;
        cx.notify();
    }

    fn refresh_when_shown(&mut self, cx: &mut Context<Self>) {
        if !self.stale || self.refreshing.is_some() {
            return;
        }
        self.refreshing = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(REFRESH_DELAY).await;
            let _ = this.update(cx, |this, cx| this.refresh(cx));
        }));
    }

    fn options_changed(&mut self, cx: &mut Context<Self>) {
        self.remember(cx);
        self.refresh(cx);
    }

    fn options(&self) -> TagCleanupOptions {
        let has = |c: Cleanup| {
            CLEANUPS
                .iter()
                .any(|(k, key, _)| *k == c && self.cleanup.contains(key))
        };
        TagCleanupOptions {
            families: TagFamilies::from_iter_families(self.families.iter().map(|i| FAMILIES[*i].0)),
            scope: match self.scope {
                1 => BlockScope::Start,
                2 => BlockScope::Inline,
                _ => BlockScope::All,
            },
            cleanup: CleanupOptions {
                remove_comments: has(Cleanup::RemoveComments),
                merge_blocks: has(Cleanup::MergeBlocks),
                drop_redundant: has(Cleanup::DropRedundant),
                clean_tags: has(Cleanup::CleanTags),
                delete_empty_lines: has(Cleanup::DeleteEmptyLines),
            },
        }
    }

    fn lines(&self) -> TagRemovalLines {
        if self.whole_file {
            TagRemovalLines::File
        } else {
            TagRemovalLines::Selected
        }
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        self.stale = false;
        self.refreshing = None;
        let options = self.options();
        let lines = self.lines();
        let shown = crate::shown_lines(cx).map(|lines| move |id: LineId| lines.contains(&id));
        let changes = active_session(self.shell, cx)
            .map(|(_, entity)| {
                tag_removal_changes_with(
                    entity.read(cx).session(),
                    lines,
                    options.cleanup.delete_empty_lines,
                    shown.as_ref().map(|shown| shown as &dyn Fn(LineId) -> bool),
                    |text| clean(text, options),
                )
            })
            .unwrap_or_default();
        let deleted = changes.iter().filter(|c| c.deleted).count();
        let total = changes.len();
        let rows: Vec<_> = changes.into_iter().take(PREVIEW_ROWS).collect();
        self.preview = Preview {
            changed: total - deleted,
            deleted,
            more: total - rows.len(),
            rows,
        };
        cx.notify();
    }

    fn changes(&self) -> usize {
        self.preview.changed + self.preview.deleted
    }

    fn remember(&self, cx: &mut App) {
        let cleanup: Map<String, Value> = CLEANUPS
            .iter()
            .filter(|(_, key, _)| self.cleanup.contains(key))
            .map(|(_, key, _)| ((*key).to_owned(), Value::Bool(true)))
            .collect();
        set_setting(
            ids::TAGS_REMOVE_OPTIONS,
            json!({
                "families": self.families.iter().collect::<Vec<_>>(),
                "cleanup": cleanup,
                "lines": if self.whole_file { "file" } else { "selected" },
                "scope": SCOPES[self.scope],
            })
            .to_string(),
            cx,
        );
    }

    fn apply(&mut self, cx: &mut Context<Self>) {
        self.refresh(cx);
        let Some((_, session)) = active_session(self.shell, cx) else {
            return;
        };
        if self.changes() == 0 {
            return;
        }
        let told = self.counts("tags-lines-changed", cx).join(" · ");
        let options = self.options();
        let lines = self.lines();
        let shown = crate::shown_lines(cx).map(|lines| move |id: LineId| lines.contains(&id));
        let done = kit::run_edit(TITLE, kit::NOTHING_CHANGED, &session, cx, |session| {
            remove_tags_with(
                session,
                lines,
                options.cleanup.delete_empty_lines,
                shown.as_ref().map(|shown| shown as &dyn Fn(LineId) -> bool),
                |text| clean(text, options),
            )
            .map(|_| ())
        });
        if done {
            post_undo_notice(&session, tr(cx, TITLE), told, cx);
        }
        self.refresh(cx);
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let held = &event.keystroke.modifiers;
        match event.keystroke.key.as_str() {
            "enter" if held.control && !held.shift && !held.alt => self.apply(cx),
            "escape" if !held.modified() => focus_grid(window, cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    fn counts(&self, changed: &str, cx: &App) -> Vec<String> {
        [
            (changed, self.preview.changed),
            ("tags-deleted-e9409ff6", self.preview.deleted),
        ]
        .into_iter()
        .filter(|(_, count)| *count > 0)
        .map(|(id, count)| tr_args(cx, id, &[("count", FluentValue::from(count))]))
        .collect()
    }

    fn summary(&self, cx: &App) -> String {
        let mut parts = self.counts("tags-line-s-change", cx);
        if self.preview.more > 0 {
            parts.push(tr_args(
                cx,
                "tags-first-shown",
                &[("count", FluentValue::from(self.preview.rows.len()))],
            ));
        }
        parts.join(" · ")
    }

    fn columns<'a>(
        &self,
        labels: impl Iterator<Item = &'a str>,
        window: &Window,
        cx: &App,
    ) -> Vec<Vec<AnyElement>> {
        let widest = labels
            .map(|label| CheckBox::natural_width(&tr(cx, label), window))
            .fold(1.0, f32::max);
        let width = self.form_width() - 2.0 * f32::from(panel_padding_px());
        let fitting = ((width + COLUMN_GAP) / (widest + COLUMN_GAP)) as usize;
        let count = fitting.clamp(1, MOST_COLUMNS);
        (0..count).map(|_| Vec::new()).collect()
    }

    fn is_wide(&self) -> bool {
        self.width.get() >= WIDE
    }

    fn form_width(&self) -> f32 {
        if self.is_wide() {
            WIDE_FORM
        } else {
            self.width.get()
        }
    }

    fn family_grid(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let labels = FAMILIES.iter().map(|(_, label, _)| *label);
        let mut columns = self.columns(labels, window, cx);
        let count = columns.len();
        for (i, (_, name_id, tags)) in FAMILIES.iter().enumerate() {
            let tags: SharedString = if tags.is_empty() {
                tr(cx, "tags-any-tag-not-listed")
            } else {
                SharedString::new_static(tags)
            };
            let on = self.families.contains(&i);
            let box_ = checkbox(
                ("removeTagsFamily", i),
                Some(tr(cx, name_id)),
                on,
                cx.listener(move |this, checked: &bool, _, cx| {
                    if *checked {
                        this.families.insert(i);
                    } else {
                        this.families.remove(&i);
                    }
                    this.options_changed(cx);
                }),
            )
            .tooltip(tags);
            columns[i % count].push(box_.into_any_element());
        }
        mirrored_row(cx)
            .gap(px(COLUMN_GAP))
            .children(
                columns
                    .into_iter()
                    .map(|col| div().flex().flex_col().children(col)),
            )
            .into_any_element()
    }

    fn cleanup_grid(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let labels = CLEANUPS.iter().map(|(_, _, label)| *label);
        let mut columns = self.columns(labels, window, cx);
        let count = columns.len();
        for (i, (_, key, name_id)) in CLEANUPS.iter().enumerate() {
            let key: &'static str = key;
            let help: Option<String> = match key {
                "removeComments" => Some(tr(cx, "tags-blocks-with-no-tag-such").to_string()),
                "mergeBlocks" => Some(tr_args(
                    cx,
                    "tags-becomes",
                    &[
                        ("arg1", FluentValue::from("{\\b1}{\\i1}")),
                        ("arg2", FluentValue::from("{\\b1\\i1}")),
                    ],
                )),
                "dropRedundant" => Some(tr_args(
                    cx,
                    "tags-a-tag-a-later-one",
                    &[
                        ("arg1", FluentValue::from("\\pos")),
                        ("arg2", FluentValue::from("\\org")),
                        ("arg3", FluentValue::from("\\an")),
                        ("arg4", FluentValue::from("\\fad")),
                    ],
                )),
                "cleanTags" => Some(tr(cx, "tags-what-the-bundled-clean-tags").to_string()),
                _ => None,
            };
            let on = self.cleanup.contains(key);
            let box_ = checkbox(
                ElementId::from((ElementId::from("removeTagsCleanup"), key)),
                Some(tr(cx, name_id)),
                on,
                cx.listener(move |this, checked: &bool, _, cx| {
                    if *checked {
                        this.cleanup.insert(key);
                    } else {
                        this.cleanup.remove(key);
                    }
                    this.options_changed(cx);
                }),
            )
            .when_some(help, |d, help| d.tooltip(help));
            columns[i % count].push(box_.into_any_element());
        }
        mirrored_row(cx)
            .gap(px(COLUMN_GAP))
            .children(
                columns
                    .into_iter()
                    .map(|col| div().flex().flex_col().children(col)),
            )
            .into_any_element()
    }

    fn preview_list(&self, cx: &App) -> AnyElement {
        let p = Palette::of(cx);
        let rows = self.preview.rows.iter().enumerate().map(|(i, change)| {
            let before = String::from_utf8_lossy(&change.before).into_owned();
            let after: SharedString = if change.deleted {
                tr(cx, "tags-line-deleted")
            } else {
                String::from_utf8_lossy(&change.after).into_owned().into()
            };
            let spoken = if change.deleted {
                tr(cx, "tags-deleted-e92cda6b")
            } else {
                after.clone()
            };
            let name = tr_args(
                cx,
                "tags-line",
                &[
                    ("arg1", FluentValue::from(change.row.to_string())),
                    ("arg2", FluentValue::from(spoken.to_string())),
                ],
            );
            div()
                .id(("removeTagsPreviewRow", i))
                .role(Role::ListItem)
                .aria_label(name)
                .flex()
                .flex_row_for(program_direction(cx))
                .px(px(8.0))
                .py(px(4.0))
                .gap(px(10.0))
                .child(
                    div()
                        .w(px(44.0))
                        .flex_none()
                        .text_align_for(program_direction(cx).flipped())
                        .text_color(p.muted)
                        .type_role(TypeRole::SMALL, cx)
                        .child(change.row.to_string()),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(1.0))
                        .type_role(TypeRole::SMALL, cx)
                        .child(
                            div()
                                .font_family(UiFont::mono_family(cx))
                                .text_color(p.muted)
                                .line_through()
                                .whitespace_nowrap()
                                .overflow_hidden()
                                .text_ellipsis()
                                .text_align_by(&before)
                                .child(before),
                        )
                        .child(
                            div()
                                .when(!change.deleted, |d| d.font_family(UiFont::mono_family(cx)))
                                .text_color(if change.deleted { p.danger } else { p.text })
                                .whitespace_nowrap()
                                .overflow_hidden()
                                .text_ellipsis()
                                .text_align_by(&after)
                                .child(after),
                        ),
                )
        });
        list_frame(cx)
            .rounded(px(4.0))
            .flex_1()
            .min_h_0()
            .relative()
            .child(
                div()
                    .id("removeTagsPreview")
                    .role(Role::List)
                    .aria_label(tr(cx, "tags-preview"))
                    .size_full()
                    .track_scroll(&self.preview_scroll)
                    .overflow_y_scroll()
                    .children(rows),
            )
            .child(list_bar("removeTagsPreviewBar", &self.preview_scroll, cx))
            .when(self.preview.rows.is_empty(), |d| {
                d.child(
                    div()
                        .absolute()
                        .inset_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_color(p.muted)
                        .child(tr(cx, "tags-no-line-changes-2e08c4d7")),
                )
            })
            .into_any_element()
    }
}

fn clean(text: &[u8], options: TagCleanupOptions) -> Vec<u8> {
    apply(&String::from_utf8_lossy(text), options).into_bytes()
}

impl EventEmitter<PanelEvent> for RemoveTagsPanel {}

impl Focusable for RemoveTagsPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl BasePanel for RemoveTagsPanel {
    fn panel_name(&self) -> &'static str {
        REMOVE_TAGS_PANEL_NAME
    }

    fn dump(&self, _: &App) -> PanelState {
        let mut state = PanelState::new(REMOVE_TAGS_PANEL_NAME);
        state.info = PanelInfo::panel(Value::Null);
        state
    }
}

impl Panel for RemoveTagsPanel {
    fn title(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        tr(cx, TITLE)
    }
}

impl RemoveTagsPanel {
    fn choices(&self, window: &Window, cx: &mut Context<Self>) -> gpui::Div {
        let captions = ["tags-lines", "tags-blocks"].map(|key| tr(cx, key));
        let caption_width = captions
            .iter()
            .map(|caption| f32::from(text_width(window, caption, false, cx)))
            .fold(0.0, f32::max);
        let [lines, blocks] = captions;
        let lines_items = [
            tr(cx, "tags-selected-lines"),
            tr(cx, "tags-whole-file-without-comment-lines"),
        ];
        let block_items = [
            tr(cx, "tags-all-blocks"),
            tr(cx, "tags-start-block"),
            tr(cx, "tags-inline-blocks"),
        ];
        let lines_box = combo(
            "removeTagsLines",
            lines.clone(),
            &lines_items,
            Some(usize::from(self.whole_file)),
            None,
            cx.listener(|this, index: &usize, _, cx| {
                this.whole_file = *index == 1;
                this.options_changed(cx);
            }),
        );
        let blocks_box = combo(
            "removeTagsBlocks",
            blocks.clone(),
            &block_items,
            Some(self.scope),
            None,
            cx.listener(|this, index: &usize, _, cx| {
                this.scope = *index;
                this.options_changed(cx);
            }),
        );
        let row = |caption: SharedString, field: gpui::Div| {
            mirrored_row(cx)
                .items_center()
                .gap(px(GAP))
                .child(label(caption).w(px(caption_width)))
                .child(field)
        };
        div()
            .flex()
            .flex_col()
            .gap(px(GAP))
            .child(row(lines, lines_box))
            .child(row(blocks, blocks_box))
    }

    fn tags_heading(&self, cx: &mut Context<Self>) -> gpui::Div {
        let all_on = self.families.len() == FAMILIES.len();
        let toggle = if all_on {
            "tags-clear"
        } else {
            "tags-select-all"
        };
        mirrored_row(cx)
            .items_center()
            .gap(px(GAP))
            .child(heading(tr(cx, "tags-tags")))
            .child(div().flex_1())
            .child(flat_button(
                "removeTagsAll",
                tr(cx, toggle),
                cx.listener(move |this, _, _, cx| {
                    this.families = if all_on {
                        BTreeSet::new()
                    } else {
                        (0..FAMILIES.len()).collect()
                    };
                    this.options_changed(cx);
                }),
            ))
    }

    fn form(&self, window: &Window, cx: &mut Context<Self>) -> gpui::Div {
        let content = body_column(cx)
            .p(panel_padding_px())
            .child(self.choices(window, cx))
            .child(self.tags_heading(cx))
            .child(self.family_grid(window, cx))
            .child(heading(tr(cx, "tags-clean-up")))
            .child(self.cleanup_grid(window, cx));
        div()
            .relative()
            .flex()
            .flex_col()
            .child(
                div()
                    .id("removeTagsForm")
                    .min_h_0()
                    .overflow_x_hidden()
                    .overflow_y_scroll()
                    .track_scroll(&self.form_scroll)
                    .child(content),
            )
            .child(ScrollBar::vertical("removeTagsFormBar", &self.form_scroll).at_edge())
    }

    fn footer(&self, cx: &mut Context<Self>) -> gpui::Div {
        let changes = self.changes();
        let count = [("count", FluentValue::from(changes))];
        mirrored_row(cx)
            .flex_none()
            .items_center()
            .gap(px(GAP))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_color(Palette::of(cx).muted)
                    .type_role(TypeRole::SMALL, cx)
                    .child(self.summary(cx)),
            )
            .child(button(
                "removeTagsApply",
                tr_args(cx, "tags-change-line-s", &count),
                true,
                changes > 0,
                cx.listener(|this, _, _, cx| this.apply(cx)),
            ))
    }
}

impl Render for RemoveTagsPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.refresh_when_shown(cx);
        let p = Palette::of(cx);
        let dir = program_direction(cx);
        let form = self.form(window, cx);
        let preview = div()
            .flex_1()
            .min_w_0()
            .min_h(px(LEAST_PREVIEW))
            .flex()
            .flex_col()
            .gap(px(GAP))
            .p(panel_padding_px())
            .child(self.preview_list(cx))
            .child(self.footer(cx));
        let body = div().size_full().flex().text_align_for(dir);
        let body = if self.is_wide() {
            body.flex_row_for(dir)
                .child(form.w(px(WIDE_FORM)).h_full().flex_shrink_0())
                .child(div().w(px(1.0)).h_full().flex_shrink_0().bg(p.line))
                .child(preview.h_full())
        } else {
            body.flex_col()
                .child(form.w_full().min_h(px(LEAST_FORM)))
                .child(preview.w_full())
        };
        div()
            .id("remove-tags")
            .key_context("RemoveTags")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .relative()
            .size_full()
            .text_color(p.text)
            .child(measure_width(&self.width, cx))
            .child(body)
    }
}

pub struct RemoveTagsPanelRegistration;

impl PanelRegistration for RemoveTagsPanelRegistration {
    fn descriptor(&self) -> PanelDescriptor {
        PanelDescriptor {
            icon: Some("remove-tags".into()),
            preferred_placement: DockPlacement::Right,
            minimum_body_hint: size(px(280.0), px(280.0)),
            ..PanelDescriptor::new(REMOVE_TAGS_PANEL_NAME, TITLE)
        }
    }

    fn build_entry(
        &self,
        i18n: &Entity<I18nEntity>,
        window: &mut Window,
        cx: &mut App,
    ) -> DockPanelEntry {
        let shell = settings_window(window, cx);
        let meta = self.descriptor().to_dock_meta(i18n.read(cx).runtime());
        let panel = cx.new(|cx| RemoveTagsPanel::new(shell, cx));
        DockPanelEntry::new(meta, panel)
    }
}

#[cfg(test)]
mod tests {
    use gpui::{Empty, TestAppContext};
    use hikari_ass::load_ass;
    use hikari_document::{Selection, SubtitleDocument};
    use hikari_shell::{WorkspaceEntity, install_shell_globals};

    use super::*;

    const LINES: &[u8] = b"[Events]\n\
        Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\b1}one\n\
        Dialogue: 0,0:00:02.00,0:00:03.00,Default,,0,0,0,,{\\b1}two\n";

    #[gpui::test]
    fn each_press_changes_the_lines_selected_by_then_in_one_step(cx: &mut TestAppContext) {
        const SHELL: WindowId = WindowId(0);
        let session = cx.update(|cx| {
            install_shell_globals(cx);
            let workspace = cx.new(|_| WorkspaceEntity::new());
            cx.set_global(WorkspaceHandle(workspace.clone()));
            let document = SubtitleDocument::new(load_ass(LINES).document);
            workspace.update(cx, |ws, cx| {
                let id = ws.create_unsaved_in(SHELL, document, cx);
                ws.session_entity(id).expect("open")
            })
        });
        let window = cx.add_window(|_, _| Empty);
        let panel = window
            .update(cx, |_, _, cx| cx.new(|cx| RemoveTagsPanel::new(SHELL, cx)))
            .expect("window");
        let lines: Vec<LineId> = session.read_with(cx, |session, _| {
            session.document().lines().map(|line| line.id).collect()
        });
        let select = |line: LineId, cx: &mut TestAppContext| {
            let selection = Selection {
                selected: [line].into(),
                active: Some(line),
                ..Selection::default()
            };
            session.update(cx, |session, cx| session.set_selection(selection, cx));
        };
        let texts = |cx: &mut TestAppContext| -> Vec<String> {
            session.read_with(cx, |session, _| {
                let lines = session.document().lines();
                lines
                    .map(|line| String::from_utf8_lossy(&line.text).into_owned())
                    .collect()
            })
        };
        panel.update(cx, |panel, _| {
            panel.families = (0..FAMILIES.len()).collect()
        });

        select(lines[1], cx);
        panel.update(cx, |panel, cx| panel.apply(cx));
        assert_eq!(texts(cx), ["{\\b1}one", "two"]);

        select(lines[0], cx);
        panel.update(cx, |panel, cx| panel.apply(cx));
        assert_eq!(texts(cx), ["one", "two"]);

        session.update(cx, |session, cx| session.undo(cx));
        assert_eq!(texts(cx), ["{\\b1}one", "two"]);
    }
}
