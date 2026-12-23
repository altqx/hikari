use std::collections::BTreeSet;

use gpui::accesskit::Role;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Context, ElementId, FocusHandle, Focusable, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, ScrollHandle, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, div, px,
};
use hikari_document::{DocumentId, LineId};
use hikari_editor_core::tag_cleanup::{
    BlockScope, CleanupOptions, TagCleanupOptions, TagFamilies, TagFamily, apply,
};
use hikari_i18n::FluentValue;
use hikari_settings::{WindowId, ids};
use hikari_shell::controls::ComboBox;
use hikari_shell::{
    DialogContent, DocumentSessionChanged, LocaleDirectionExt as _, program_direction,
};
use hikari_theme::{TypeRole, UiFont, UiFontStyled as _};
use hikari_tools::tag_removal::{
    TagRemovalChange, TagRemovalLines, remove_tags_with, tag_removal_changes_with,
};
use serde_json::{Map, Value, json};

use super::kit::{
    self, DialogBody, Palette, body_column, button, checkbox, combo, flat_button, heading, label,
    list_bar, list_frame, mirrored_row, tr, tr_args,
};
use super::{active_session, set_setting_text, setting_text};

const DIALOG_ID: &str = "removeTags";
const PREVIEW_ROWS: usize = 200;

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

pub(super) fn open(shell: WindowId, cx: &mut App) {
    kit::open_dialog(DIALOG_ID, true, shell, cx, move |_, cx| {
        RemoveTagsDialog::new(shell, cx)
    });
}

#[derive(Default)]
struct Preview {
    changed: usize,
    deleted: usize,
    rows: Vec<TagRemovalChange>,
    more: usize,
}

struct RemoveTagsDialog {
    shell: WindowId,
    focus: FocusHandle,
    preview_scroll: ScrollHandle,
    lines_focus: FocusHandle,
    document: Option<DocumentId>,
    families: BTreeSet<usize>,
    cleanup: BTreeSet<&'static str>,
    whole_file: bool,
    scope: usize,
    preview: Preview,
    _session_sub: Option<Subscription>,
}

impl RemoveTagsDialog {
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
        let active = active_session(shell, cx);
        let sub = active.as_ref().map(|(_, entity)| {
            cx.subscribe(entity, |this, _, _: &DocumentSessionChanged, cx| {
                this.refresh(cx);
            })
        });
        let mut this = Self {
            shell,
            focus: cx.focus_handle(),
            preview_scroll: ScrollHandle::new(),
            lines_focus: cx.focus_handle().tab_stop(true),
            document: active.map(|(id, _)| id),
            families,
            cleanup,
            whole_file,
            scope,
            preview: Preview::default(),
            _session_sub: sub,
        };
        this.refresh(cx);
        this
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
        let options = self.options();
        let lines = self.lines();
        let shown = crate::shown_lines(cx).map(|lines| move |id: LineId| lines.contains(&id));
        let changes = active_session(self.shell, cx)
            .filter(|(id, _)| Some(*id) == self.document)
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
        set_setting_text(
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
        if self.changes() == 0 {
            return;
        }
        let Some((id, entity)) = active_session(self.shell, cx) else {
            return;
        };
        if Some(id) != self.document {
            return;
        }
        let options = self.options();
        let lines = self.lines();
        let shown = crate::shown_lines(cx).map(|lines| move |id: LineId| lines.contains(&id));
        let done = entity.update(cx, |s, cx| {
            s.update_session(cx, |session| {
                remove_tags_with(
                    session,
                    lines,
                    options.cleanup.delete_empty_lines,
                    shown.as_ref().map(|shown| shown as &dyn Fn(LineId) -> bool),
                    |text| clean(text, options),
                )
            })
        });
        self.remember(cx);
        if done.is_ok() {
            kit::finish(DIALOG_ID, self.shell, true, cx);
        }
    }

    fn summary(&self, cx: &App) -> String {
        let mut parts = Vec::new();
        if self.preview.changed > 0 {
            parts.push(tr_args(
                cx,
                "tags-line-s-change",
                &[("count", FluentValue::from(self.preview.changed))],
            ));
        }
        if self.preview.deleted > 0 {
            parts.push(tr_args(
                cx,
                "tags-deleted-e9409ff6",
                &[("count", FluentValue::from(self.preview.deleted))],
            ));
        }
        if self.preview.more > 0 {
            parts.push(tr_args(
                cx,
                "tags-first-shown",
                &[("count", FluentValue::from(self.preview.rows.len()))],
            ));
        }
        parts.join(" · ")
    }

    fn family_grid(&self, cx: &mut Context<Self>) -> AnyElement {
        let mut columns: Vec<Vec<AnyElement>> = (0..4).map(|_| Vec::new()).collect();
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
                true,
                cx.listener(move |this, checked: &bool, _, cx| {
                    if *checked {
                        this.families.insert(i);
                    } else {
                        this.families.remove(&i);
                    }
                    this.refresh(cx);
                }),
            )
            .tooltip(tags);
            columns[i % 4].push(box_.into_any_element());
        }
        mirrored_row(cx)
            .gap(px(12.0))
            .children(
                columns
                    .into_iter()
                    .map(|col| div().flex().flex_col().children(col)),
            )
            .into_any_element()
    }

    fn cleanup_grid(&self, cx: &mut Context<Self>) -> AnyElement {
        let mut columns: Vec<Vec<AnyElement>> = (0..3).map(|_| Vec::new()).collect();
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
                true,
                cx.listener(move |this, checked: &bool, _, cx| {
                    if *checked {
                        this.cleanup.insert(key);
                    } else {
                        this.cleanup.remove(key);
                    }
                    this.refresh(cx);
                }),
            )
            .when_some(help, |d, help| d.tooltip(help));
            columns[i % 3].push(box_.into_any_element());
        }
        mirrored_row(cx)
            .gap(px(12.0))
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
            .h(px(150.0))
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

impl Focusable for RemoveTagsDialog {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl DialogBody for RemoveTagsDialog {
    fn title(&self, cx: &App) -> SharedString {
        tr(cx, "tags-remove-tags-a50d96fa")
    }

    fn natural_width(&self) -> f32 {
        688.0
    }

    fn initial_focus(&self, _cx: &App) -> Option<FocusHandle> {
        Some(self.lines_focus.clone())
    }

    fn press_enter(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.apply(cx);
    }
}

impl DialogContent for RemoveTagsDialog {
    fn leading_actions(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let p = Palette::of(cx);
        vec![
            div()
                .text_color(p.muted)
                .type_role(TypeRole::SMALL, cx)
                .child(self.summary(cx))
                .into_any_element(),
        ]
    }

    fn buttons(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let shell = self.shell;
        let changes = self.changes();
        vec![
            button(
                "removeTagsApply",
                tr(cx, "tags-remove"),
                true,
                changes > 0,
                cx.listener(|this, _, _, cx| this.apply(cx)),
            )
            .into_any_element(),
            button(
                "removeTagsCancel",
                tr(cx, "tags-cancel"),
                false,
                true,
                move |_, _, cx| kit::finish(DIALOG_ID, shell, false, cx),
            )
            .into_any_element(),
        ]
    }
}

impl Render for RemoveTagsDialog {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let lines_items = [
            tr(cx, "tags-selected-lines"),
            tr(cx, "tags-whole-file-without-comment-lines"),
        ];
        let block_items = [
            tr(cx, "tags-all-blocks"),
            tr(cx, "tags-start-block"),
            tr(cx, "tags-inline-blocks"),
        ];
        let all_on = self.families.len() == FAMILIES.len();
        let lines_dialog = cx.entity().downgrade();
        let selectors = mirrored_row(cx)
            .items_center()
            .gap(px(8.0))
            .child(label(tr(cx, "tags-lines")))
            .child(
                div().w(px(250.0)).flex_none().child(
                    ComboBox::new(
                        "removeTagsLines",
                        lines_items.to_vec(),
                        Some(usize::from(self.whole_file)),
                    )
                    .aria_label(tr(cx, "tags-lines"))
                    .track_focus(&self.lines_focus)
                    .on_select(move |index, _, cx| {
                        let _ = lines_dialog.update(cx, |this, cx| {
                            this.whole_file = index == 1;
                            this.refresh(cx);
                        });
                    }),
                ),
            )
            .child(div().w(px(8.0)))
            .child(label(tr(cx, "tags-blocks")))
            .child(combo(
                "removeTagsBlocks",
                tr(cx, "tags-blocks"),
                &block_items,
                Some(self.scope),
                Some(160.0),
                cx.listener(|this, index: &usize, _, cx| {
                    this.scope = *index;
                    this.refresh(cx);
                }),
            ));
        let tags_heading = mirrored_row(cx)
            .items_center()
            .gap(px(8.0))
            .child(heading(tr(cx, "tags-tags")))
            .child(div().flex_1())
            .child(flat_button(
                "removeTagsAll",
                if all_on {
                    tr(cx, "tags-clear")
                } else {
                    tr(cx, "tags-select-all")
                },
                cx.listener(move |this, _, _, cx| {
                    this.families = if all_on {
                        BTreeSet::new()
                    } else {
                        (0..FAMILIES.len()).collect()
                    };
                    this.refresh(cx);
                }),
            ));
        let body = body_column(cx)
            .child(selectors)
            .child(tags_heading)
            .child(self.family_grid(cx))
            .child(heading(tr(cx, "tags-clean-up")))
            .child(self.cleanup_grid(cx))
            .child(self.preview_list(cx));
        div()
            .track_focus(&self.focus)
            .w(px(self.body_width()))
            .flex()
            .flex_col()
            .child(body)
    }
}
