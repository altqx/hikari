use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyElement, App, Bounds, Context, Entity, Focusable as _, FontWeight, IntoElement,
    KeyDownEvent, Pixels, SharedString, Subscription, Window, div, prelude::*, px,
};
use gpui_component::input::{InputEvent, InputState};
use hikari_document::DocumentId;
use hikari_i18n::FluentValue;
use hikari_settings::Tier as SharedTier;
use hikari_shell::controls::{
    Button, ComboBox, ComboTier, Popover, TextField, TierChip, TierSaveButton, TierTransfer,
    ToolButton, tier_transfer_menu, with_tooltip,
};
use hikari_shell::{
    ChooseStylesEvent, ChooseStylesPopover, ClashAction as Answer, ClashReviewSpec, ClashRow,
    ClashRowResult, DialogButton, DialogButtonRole, DialogSpec, FileDialogOutcome, FileDialogRole,
    FileDialogService, FileFilter, LocaleDirectionExt as _, LogSeverity, NoticeSeverity,
    OpenFileRequest, TypeRole, active_theme, colour_to_rgba, log_notice, open_clash_review,
    program_direction, show_context_menu, show_dialog,
};
use hikari_tools::style_manager::{
    ClashAction, ClashChoice, ClashChoices, StyleClash, StyleList, Tier, document_styles,
    style_clashes, style_field, styles_in_file,
};

use crate::attachments_window::start_folder;
use crate::qt_controls::{RADIUS, icon, role_px, text_width};
use crate::shift_parts::{remember_tier, remembered_tier};
use crate::style_manager_panel::StyleManagerView;
use crate::style_manager_window::{StyleStep, measured, text};

const SAVE_TIER_LIST: &str = "styleCatalogs";
const STYLE_FILE_ROLE: FileDialogRole = FileDialogRole::Custom("styleFile");
const POPOVER_WIDTH: f32 = 240.0;
const ROW_GAP: f32 = 4.0;

const FIELD_GROUPS: [(u32, &str); 12] = [
    (style_field::FONT_NAME, "styles-font-5856859a"),
    (style_field::FONT_SIZE, "styles-size-af34d759"),
    (
        style_field::BOLD | style_field::ITALIC | style_field::UNDERLINE | style_field::STRIKE_OUT,
        "styles-bold-italic-underline-or-strikeout",
    ),
    (
        style_field::PRIMARY | style_field::SECONDARY | style_field::OUTLINE | style_field::SHADOW,
        "styles-colours",
    ),
    (
        style_field::OUTLINE_WIDTH | style_field::BORDER_STYLE,
        "styles-border-618eff31",
    ),
    (style_field::SHADOW_WIDTH, "styles-shadow-c11dee41"),
    (style_field::SCALE_X | style_field::SCALE_Y, "styles-scale"),
    (style_field::ANGLE, "styles-angle-292dd339"),
    (style_field::SPACING, "styles-spacing-2d012805"),
    (style_field::ALIGNMENT, "styles-alignment-8525a20a"),
    (
        style_field::MARGIN_LEFT | style_field::MARGIN_RIGHT | style_field::MARGIN_VERTICAL,
        "styles-margins",
    ),
    (style_field::ENCODING, "styles-encoding"),
];

/// Where copied styles go.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CopyTarget {
    Catalogue,
    Cloud,
    LocalCatalogue,
    File,
    EveryFile,
}

type ButtonBounds = Rc<Cell<Bounds<Pixels>>>;

#[derive(Default)]
pub(crate) struct CatalogueUi {
    naming: Option<NewCatalogue>,
    chooser: Option<(Entity<ChooseStylesPopover>, Subscription)>,
    choosing: Option<Choosing>,
    new_button: ButtonBounds,
    tier_button: ButtonBounds,
    from_catalogue_button: ButtonBounds,
    pub(crate) load_buttons: [ButtonBounds; 2],
}

struct NewCatalogue {
    name: Entity<InputState>,
    _changes: Subscription,
}

/// What the open style chooser is for.
enum Choosing {
    FromCatalogue,
    FromFile {
        store: bool,
        styles: StyleList,
        since: ListsKey,
    },
}

struct ReviewTarget<'a> {
    styles: &'a [hikari_subtitle::StyleValues],
    label_key: &'static str,
}

/// The file and catalogue shown and the names of their styles.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct ListsKey {
    document: Option<DocumentId>,
    catalogue: Vec<u8>,
    in_cloud: bool,
    in_file: Vec<Vec<u8>>,
    in_catalogue: Vec<Vec<u8>>,
    in_cloud_styles: Vec<Vec<u8>>,
}

fn style_file_filter() -> FileFilter {
    FileFilter::new("styles-ass-subtitle-files", ["ass"])
}

const fn shared(tier: Tier) -> SharedTier {
    match tier {
        Tier::Project => SharedTier::Project,
        Tier::Mine => SharedTier::Mine,
    }
}

const fn catalogue_tier(tier: SharedTier) -> Tier {
    match tier {
        SharedTier::Project => Tier::Project,
        SharedTier::Mine => Tier::Mine,
    }
}

fn choice_of(result: &ClashRowResult) -> ClashChoice {
    let new_name = result.new_name.trim().as_bytes().to_vec();
    let action = match result.action {
        Answer::Replace | Answer::Merge => ClashAction::Replace,
        Answer::Rename if !new_name.is_empty() => ClashAction::Rename,
        Answer::Rename | Answer::Skip => ClashAction::Skip,
    };
    ClashChoice { action, new_name }
}

fn capitalised(text: &str) -> String {
    let mut letters = text.chars();
    letters.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(letters).collect()
    })
}

impl StyleManagerView {
    pub(crate) fn lists_key(&self, cx: &App) -> ListsKey {
        let names = |styles: &StyleList| styles.iter().map(|style| style.name.clone()).collect();
        ListsKey {
            document: self.workspace.read(cx).active_document(),
            catalogue: self.catalogs.current().to_vec(),
            in_cloud: self.catalogs.in_cloud(),
            in_file: names(&self.file_styles(cx)),
            in_catalogue: names(self.catalogs.styles()),
            in_cloud_styles: self
                .catalogs
                .cloud_slots()
                .iter()
                .map(|slot| slot.style.name.clone())
                .collect(),
        }
    }

    pub(crate) fn file_styles(&self, cx: &App) -> StyleList {
        self.active_session(cx)
            .and_then(|session| document_styles(session.read(cx).session()))
            .unwrap_or_default()
    }

    /// Saves the shown catalogue, and says so when that fails.
    pub(crate) fn store_catalogue(&mut self, cx: &mut Context<Self>) {
        if !self.catalogs.save() {
            self.tell_unsaved(&self.catalog_name(), cx);
        }
    }

    pub(crate) fn tell_unsaved(&self, name: &str, cx: &mut Context<Self>) {
        let title = self.t("styles-style-catalogue", cx);
        let reason = self.tf(
            "styles-could-not-save-the-catalogue",
            &[("arg1", FluentValue::from(name.to_owned()))],
            cx,
        );
        log_notice(cx, LogSeverity::Error, title, reason);
    }

    /// Shows the first style of the catalogue chosen now, when a catalogue style was in the editor.
    fn catalogue_shown(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.editor.active && self.editor.in_store {
            let first = self.shown_of(true, &[0], cx);
            self.choose_rows(true, first, window, cx);
        } else {
            self.set_selected_rows(true, Vec::new());
        }
        cx.notify();
    }

    pub(crate) fn show_catalogue(
        &mut self,
        name: &str,
        tier: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.choose_catalog_in(name, tier, true, cx) {
            self.catalogue_shown(window, cx);
        } else if self.catalogs.unsaved() {
            self.tell_unsaved(&self.catalog_name(), cx);
        }
    }

    pub(crate) fn show_cloud_tier(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_cloud_from_handle(cx);
        if self.catalogs.choose_cloud() {
            self.refresh_cloud_styles(cx);
            let first = self.shown_of(true, &[0], cx);
            if first.is_empty() {
                self.set_selected_rows(true, Vec::new());
                if self.editor.active && self.editor.in_store {
                    self.end_edit(cx);
                }
            } else {
                self.choose_rows(true, first, window, cx);
            }
            cx.notify();
        }
    }

    pub(crate) fn copy_plugin_catalogue(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.copy_plugin_catalog_to_mine(cx).is_some() {
            self.catalogue_shown(window, cx);
        } else {
            self.tell_unsaved(&self.catalog_name(), cx);
        }
    }

    pub(crate) fn make_catalogue(
        &mut self,
        name: &str,
        tier: Tier,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.create_catalog(name, tier, cx) {
            self.catalogue_shown(window, cx);
        } else {
            self.tell_unsaved(name, cx);
        }
    }

    pub(crate) fn send_catalogue(
        &mut self,
        transfer: TierTransfer,
        choice: &ClashChoice,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (name, from) = (
            self.catalogs.current().to_vec(),
            self.catalogs.current_tier(),
        );
        let landed = match transfer {
            TierTransfer::Copy => self.catalogs.copy(&name, from, choice),
            TierTransfer::Move => self.catalogs.move_catalog(&name, from, choice),
        };
        if landed.is_some() {
            self.persist_last_catalog(cx);
            self.catalogue_shown(window, cx);
        } else if choice.action != ClashAction::Skip {
            self.tell_unsaved(&text(&name), cx);
        }
    }

    fn ask_transfer(
        &mut self,
        transfer: TierTransfer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let from = self.catalogs.current_tier();
        let Some(suggestion) = self.catalogs.catalog_clash(self.catalogs.current(), from) else {
            let choice = ClashChoice {
                action: ClashAction::Replace,
                new_name: Vec::new(),
            };
            self.leave_for(StyleStep::SendCatalogue { transfer, choice }, window, cx);
            return;
        };
        let name = self.catalog_name();
        let (title, accept) = match transfer {
            TierTransfer::Copy => ("styles-copy-catalogue", "styles-copy"),
            TierTransfer::Move => ("styles-move-catalogue", "styles-move"),
        };
        let question = match from {
            Tier::Mine => "styles-the-project-already-has-a",
            Tier::Project => "styles-you-already-have-a-catalogue",
        };
        let mut spec = ClashReviewSpec::new(
            "styleClashes",
            self.t(title, cx),
            self.tf(question, &[("arg1", FluentValue::from(name.clone()))], cx),
            vec![ClashRow {
                name: name.into(),
                suggestion: text(&suggestion).into(),
                ..ClashRow::default()
            }],
        );
        let accept = self.t(accept, cx);
        spec.accept_text = Some(Rc::new(move |_| accept.clone()));
        let view = cx.entity().downgrade();
        spec.name_taken = Some(Rc::new(move |name, _, cx| {
            view.upgrade().is_some_and(|view| {
                let taken = view.read(cx).catalogs.names_in_tier(from.other());
                taken.iter().any(|other| other == name.as_bytes())
            })
        }));
        self.review(spec, window, cx, move |this, results, window, cx| {
            if let Some(choice) = results.first().map(choice_of) {
                this.leave_for(StyleStep::SendCatalogue { transfer, choice }, window, cx);
            }
        });
    }

    fn open_tier_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let from = self.catalogs.current_tier();
        let movable = from == Tier::Project || self.catalogs.current() != b"Default";
        let bounds = self.ui.catalogue.tier_button.get();
        let view = cx.entity().downgrade();
        let menu = tier_transfer_menu(
            shared(from),
            movable,
            bounds.bottom_left(),
            &self.i18n,
            cx,
            move |transfer, window, cx| {
                let _ = view.update(cx, |this, cx| this.ask_transfer(transfer, window, cx));
            },
        );
        show_context_menu(window, cx, menu.below_right(bounds));
    }

    fn ask_delete_catalogue(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (name, tier) = (self.catalog_name(), self.catalog_tier());
        let detail = match self.catalogs.styles().len() {
            0 => self.t("styles-it-has-no-styles", cx),
            1 => self.t("styles-its-one-style-goes-with", cx),
            count => self.tf(
                "styles-its-styles-go-with-it",
                &[("count", FluentValue::from(count as i64))],
                cx,
            ),
        };
        let question = self.tf(
            "styles-delete-the-catalogue",
            &[("arg1", FluentValue::from(name.clone()))],
            cx,
        );
        let button = |id: &'static str, label: &'static str, role| DialogButton {
            id: id.into(),
            label_ftl: label.into(),
            role,
        };
        let (view, host) = (cx.entity().downgrade(), window.window_handle());
        let spec = DialogSpec::new("styleDeleteCatalogue", "styles-delete-catalogue")
            .message(question)
            .detail(detail)
            .severity(NoticeSeverity::Warning)
            .buttons(vec![
                button("delete", "styles-delete", DialogButtonRole::Danger),
                button("cancel", "styles-cancel", DialogButtonRole::Cancel),
            ])
            .default_button("cancel")
            .on_close(move |answer, cx| {
                if answer != Some("delete") {
                    return;
                }
                cx.defer(move |cx| {
                    let _ = host.update(cx, |_, window, cx| {
                        view.update(cx, |this, cx| {
                            this.drop_catalogue(&name, tier, window, cx);
                        })
                    });
                });
            });
        show_dialog(window, cx, spec);
    }

    fn drop_catalogue(
        &mut self,
        name: &str,
        tier: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let editing = self.editor.active && self.editor.in_store;
        if !self.delete_catalog(name, tier, cx) {
            let title = self.t("styles-delete-catalogue", cx);
            let reason = self.tf(
                "styles-could-not-delete-the-catalogue",
                &[("arg1", FluentValue::from(name.to_owned()))],
                cx,
            );
            log_notice(cx, LogSeverity::Error, title, reason);
            return;
        }
        if editing {
            self.end_edit(cx);
        }
        self.catalogue_shown(window, cx);
    }

    pub(crate) fn copy_rows_to_cloud(
        &mut self,
        from_store: bool,
        rows: Vec<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.catalogs.cloud_enabled() || self.catalogs.cloud_offline() {
            return;
        }
        let in_file = self.file_styles(cx);
        let from = if from_store {
            self.catalogs.styles()
        } else {
            &in_file
        };
        let styles: StyleList = rows.iter().filter_map(|&r| from.get(r).cloned()).collect();
        if styles.is_empty() {
            return;
        }
        let since = self.lists_key(cx);
        let cloud_existing: StyleList = self
            .catalogs
            .cloud_slots()
            .iter()
            .map(|slot| slot.style.clone())
            .collect();
        self.review_styles_against(
            ReviewTarget {
                styles: &cloud_existing,
                label_key: "styles-cloud",
            },
            styles,
            since,
            window,
            cx,
            move |this, styles, choices, window, cx| {
                let added = this.save_styles_to_cloud(styles, choices, cx);
                if !added.is_empty() && this.catalogs.in_cloud() {
                    this.choose_rows(true, added, window, cx);
                }
            },
        );
    }

    pub(crate) fn copy_rows(
        &mut self,
        to: CopyTarget,
        rows: Vec<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if to == CopyTarget::Cloud {
            self.copy_rows_to_cloud(false, rows, window, cx);
            return;
        }
        if to == CopyTarget::LocalCatalogue {
            if !self.catalogs.in_cloud() || self.local_catalogue_read_only() {
                return;
            }
            let styles: StyleList = rows
                .iter()
                .filter_map(|&r| self.catalogs.styles().get(r).cloned())
                .collect();
            if styles.is_empty() {
                return;
            }
            let since = self.lists_key(cx);
            let local_existing = self
                .catalogs
                .list_in(self.catalogs.current(), self.catalogs.current_tier())
                .unwrap_or_default();
            self.review_styles_against(
                ReviewTarget {
                    styles: &local_existing,
                    label_key: "styles-the-catalogue",
                },
                styles,
                since,
                window,
                cx,
                move |this, styles, choices, window, cx| {
                    let current = this.catalogs.current().to_vec();
                    let tier = this.catalogs.current_tier();
                    if this.catalogs.choose_in(&current, tier) {
                        let added = this.add_styles_to_store(styles, choices, cx);
                        this.choose_rows(true, added, window, cx);
                    }
                },
            );
            return;
        }
        let into_catalogue = to == CopyTarget::Catalogue;
        let in_file = self.file_styles(cx);
        let from = if into_catalogue {
            &in_file
        } else {
            self.catalogs.styles()
        };
        let styles: StyleList = rows.iter().filter_map(|&r| from.get(r).cloned()).collect();
        let since = self.lists_key(cx);
        self.review_styles(
            into_catalogue,
            styles,
            since,
            window,
            cx,
            move |this, styles, choices, window, cx| {
                let added = match to {
                    CopyTarget::Catalogue => this.add_styles_to_store(styles, choices, cx),
                    CopyTarget::File => this.add_styles_to_document(styles, choices, cx),
                    CopyTarget::EveryFile => {
                        this.add_styles_to_every_file(styles, choices, cx);
                        return;
                    }
                    CopyTarget::Cloud | CopyTarget::LocalCatalogue => return,
                };
                if !added.is_empty() {
                    this.choose_rows(into_catalogue, added, window, cx);
                }
            },
        );
    }

    fn add_styles_to_every_file(
        &mut self,
        styles: &StyleList,
        choices: &ClashChoices,
        cx: &mut Context<Self>,
    ) {
        let workspace = self.workspace.read(cx);
        let sessions: Vec<_> = (workspace.open_documents().iter())
            .filter_map(|&id| workspace.session_entity(id))
            .collect();
        for session in sessions {
            Self::add_styles_to(&session, styles, choices, cx);
        }
        cx.notify();
    }

    /// Asks about the styles that clash, then hands `done` the answers. Tells the user, and copies
    /// nothing, when a list changed since `since`.
    fn review_styles(
        &mut self,
        into_catalogue: bool,
        styles: StyleList,
        since: ListsKey,
        window: &mut Window,
        cx: &mut Context<Self>,
        done: impl FnOnce(&mut Self, &StyleList, &ClashChoices, &mut Window, &mut Context<Self>)
        + 'static,
    ) {
        let (destination, dest_key) = if into_catalogue {
            let key = if self.catalogs.in_cloud() {
                "styles-cloud"
            } else {
                "styles-the-catalogue"
            };
            (self.catalogs.styles().clone(), key)
        } else {
            (self.file_styles(cx), "styles-this-file-4b17f007")
        };
        self.review_styles_against(
            ReviewTarget {
                styles: &destination,
                label_key: dest_key,
            },
            styles,
            since,
            window,
            cx,
            done,
        );
    }

    fn review_styles_against(
        &mut self,
        target: ReviewTarget<'_>,
        styles: StyleList,
        since: ListsKey,
        window: &mut Window,
        cx: &mut Context<Self>,
        done: impl FnOnce(&mut Self, &StyleList, &ClashChoices, &mut Window, &mut Context<Self>)
        + 'static,
    ) {
        let clashes = style_clashes(target.styles, &styles);
        let (same, differing): (Vec<StyleClash>, Vec<StyleClash>) =
            clashes.into_iter().partition(|clash| clash.fields == 0);
        if differing.is_empty() {
            done(self, &styles, &ClashChoices::new(), window, cx);
            return;
        }
        let spec = self.style_clash_spec(target.label_key, styles.len(), &same, &differing, cx);
        self.review(spec, window, cx, move |this, results, window, cx| {
            if this.lists_key(cx) != since {
                this.tell_lists_changed(window, cx);
                return;
            }
            let choices = (results.iter())
                .map(|result| {
                    let key = (result.name.as_bytes().to_vec(), result.occurrence);
                    (key, choice_of(result))
                })
                .collect();
            done(this, &styles, &choices, window, cx);
        });
    }

    fn style_clash_spec(
        &self,
        dest_key: &'static str,
        total: usize,
        same: &[StyleClash],
        differing: &[StyleClash],
        cx: &App,
    ) -> ClashReviewSpec {
        let number = |count: usize| FluentValue::from(count as i64);
        let into = self.t(dest_key, cx);
        let message = self.tf(
            "styles-of-styles-already-exist-in",
            &[
                ("arg1", number(differing.len())),
                ("arg2", number(total)),
                ("arg3", FluentValue::from(into.to_string())),
            ],
            cx,
        );
        let rows = (differing.iter())
            .map(|clash| ClashRow {
                name: text(&clash.name).into(),
                occurrence: clash.occurrence,
                difference: self.differing_fields_text(clash.fields, cx).into(),
                suggestion: text(&clash.suggestion).into(),
            })
            .collect();
        let title = self.t("styles-copy-styles", cx);
        let mut spec = ClashReviewSpec::new("styleClashes", title, message, rows);
        if !same.is_empty() {
            let count = [("count", number(same.len()))];
            spec.detail = self.tf("styles-more-are-the-same-as", &count, cx);
        }
        spec.added = total - same.len() - differing.len();
        let accept: Vec<SharedString> = (0..=total)
            .map(|count| self.tf("styles-copy-style-s", &[("count", number(count))], cx))
            .collect();
        spec.accept_text = Some(Rc::new(move |count| {
            accept.get(count).cloned().unwrap_or_default()
        }));
        spec
    }

    fn differing_fields_text(&self, fields: u32, cx: &App) -> String {
        let names: Vec<String> = FIELD_GROUPS
            .iter()
            .filter(|(group, _)| fields & group != 0)
            .map(|(_, key)| self.t(key, cx).to_string())
            .collect();
        capitalised(&names.join(", "))
    }

    fn review(
        &self,
        spec: ClashReviewSpec,
        window: &mut Window,
        cx: &mut Context<Self>,
        done: impl FnOnce(&mut Self, Vec<ClashRowResult>, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let view = cx.entity().downgrade();
        let host = window.window_handle();
        open_clash_review(
            spec,
            self.i18n.clone(),
            window,
            cx,
            move |results, _, cx| {
                let Some(results) = results else {
                    return;
                };
                cx.defer(move |cx| {
                    let _ = host.update(cx, |_, window, cx| {
                        view.update(cx, |this, cx| done(this, results, window, cx))
                    });
                });
            },
        );
    }

    fn tell_lists_changed(&self, window: &mut Window, cx: &mut Context<Self>) {
        let reason = self.t("styles-the-styles-changed-while-this", cx);
        let notice = DialogSpec::new("styleListsChanged", "styles-copy-styles")
            .message(reason)
            .severity(NoticeSeverity::Error)
            .buttons(vec![DialogButton {
                id: "ok".into(),
                label_ftl: "styles-ok".into(),
                role: DialogButtonRole::Primary,
            }]);
        show_dialog(window, cx, notice);
    }

    fn open_chooser(&mut self, choosing: Choosing, window: &mut Window, cx: &mut Context<Self>) {
        let (anchor, styles, action) = match &choosing {
            Choosing::FromCatalogue => (
                &self.ui.catalogue.from_catalogue_button,
                self.catalogs.styles(),
                "styles-copy-to-this-file",
            ),
            Choosing::FromFile { store, styles, .. } => (
                &self.ui.catalogue.load_buttons[usize::from(*store)],
                styles,
                "styles-load",
            ),
        };
        let anchor = anchor.get();
        let names = styles.iter().map(|style| text(&style.name)).collect();
        let action = self.t(action, cx);
        self.ui.catalogue.choosing = Some(choosing);
        let i18n = self.i18n.clone();
        let (chooser, _) = self.ui.catalogue.chooser.get_or_insert_with(|| {
            let chooser = cx.new(|cx| ChooseStylesPopover::new(i18n, window, cx));
            let chosen = cx.subscribe_in(&chooser, window, |this, _, event, window, cx| {
                if let ChooseStylesEvent::Acted(names) = event {
                    this.chose_styles(names, window, cx);
                }
            });
            (chooser, chosen)
        });
        chooser.clone().update(cx, |chooser, cx| {
            chooser.open_for(
                Some(anchor),
                names,
                Vec::new(),
                Default::default(),
                Some(action),
                window,
                cx,
            );
        });
        cx.notify();
    }

    fn chose_styles(&mut self, names: &[String], window: &mut Window, cx: &mut Context<Self>) {
        match self.ui.catalogue.choosing.take() {
            Some(Choosing::FromCatalogue) => {
                let styles = self.catalogs.styles();
                let rows = (names.iter())
                    .filter_map(|name| styles.iter().position(|style| text(&style.name) == *name))
                    .collect();
                self.leave_for(StyleStep::CopyFromCatalogue(rows), window, cx);
            }
            Some(Choosing::FromFile {
                store,
                mut styles,
                since,
            }) => {
                if self.lists_key(cx) != since {
                    self.tell_lists_changed(window, cx);
                    return;
                }
                styles.retain(|style| names.contains(&text(&style.name)));
                self.review_styles(
                    store,
                    styles,
                    since,
                    window,
                    cx,
                    move |this, styles, choices, window, cx| {
                        if store {
                            this.add_styles_to_store(styles, choices, cx);
                        } else {
                            this.add_styles_to_document(styles, choices, cx);
                        }
                        let selected = this.selected_rows(store).to_vec();
                        this.follow_rows(store, selected, window, cx);
                    },
                );
            }
            None => {}
        }
    }

    pub(crate) fn pick_style_file(
        &mut self,
        store: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let shell = self.shell_window(cx);
        let folder = start_folder(STYLE_FILE_ROLE, shell, cx);
        let title = "styles-choose-ass-file";
        let request = OpenFileRequest {
            role: STYLE_FILE_ROLE,
            prompt_ftl: title.into(),
            filters: vec![style_file_filter()],
            multiple: false,
            initial_dir: Some(folder.clone()),
        };
        let since = self.lists_key(cx);
        let prompt = self.t(title, cx);
        let backend = Arc::clone(cx.default_global::<FileDialogService>().backend());
        let (view, host) = (cx.entity().downgrade(), window.window_handle());
        let chosen = move |outcome, cx: &mut App| {
            let FileDialogOutcome::Selected(paths) = outcome else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let _ = host.update(cx, |_, window, cx| {
                view.update(cx, |this, cx| {
                    this.choose_from_file(store, path, since, window, cx);
                })
            });
        };
        backend.open_files(request, folder, prompt, cx, Box::new(chosen));
    }

    fn choose_from_file(
        &mut self,
        store: bool,
        path: PathBuf,
        since: ListsKey,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let file = path.clone();
        let reading =
            cx.background_spawn(
                async move { std::fs::read(file).map(|bytes| styles_in_file(&bytes)) },
            );
        cx.spawn_in(window, async move |this, cx| {
            let read = reading.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let styles = match read {
                    Ok(styles) => styles,
                    Err(error) => {
                        let title = this.t("styles-choose-ass-file", cx);
                        let reason = this.tf(
                            "qc-notes-could-not-be-read",
                            &[
                                ("arg1", path.display().to_string().into()),
                                ("arg2", error.to_string().into()),
                            ],
                            cx,
                        );
                        log_notice(cx, LogSeverity::Error, title, reason);
                        return;
                    }
                };
                let choosing = Choosing::FromFile {
                    store,
                    styles,
                    since,
                };
                this.open_chooser(choosing, window, cx);
            });
        })
        .detach();
    }

    fn open_new_catalogue(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let placeholder = self.t("styles-catalogue-name", cx);
        let name = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
        let changes = cx.subscribe(&name, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
        self.ui.catalogue.naming = Some(NewCatalogue {
            name,
            _changes: changes,
        });
        cx.notify();
    }

    fn close_new_catalogue(&mut self, cx: &mut Context<Self>) {
        self.ui.catalogue.naming = None;
        cx.notify();
    }

    fn typed_catalogue(&self, cx: &App) -> Option<(String, Tier)> {
        let naming = self.ui.catalogue.naming.as_ref()?;
        let name = naming.name.read(cx).value().trim().to_owned();
        let tier = if self.catalogs.has_project() {
            catalogue_tier(remembered_tier(SAVE_TIER_LIST, cx))
        } else {
            Tier::Mine
        };
        Some((name, tier))
    }

    fn create_typed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((name, tier)) = self.typed_catalogue(cx) else {
            return;
        };
        if self.catalogs.can_create(name.as_bytes(), tier) {
            self.close_new_catalogue(cx);
            self.leave_for(StyleStep::NewCatalogue { name, tier }, window, cx);
        }
    }

    fn new_catalogue_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.keystroke.key == "enter" {
            self.create_typed(window, cx);
            cx.stop_propagation();
        }
    }

    fn new_catalogue_popover(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let naming = self.ui.catalogue.naming.as_ref()?;
        let (name, tier) = self.typed_catalogue(cx)?;
        let problem = self.catalogs.taken(name.as_bytes(), tier).then(|| {
            let args = [("arg1", FluentValue::from(name.clone()))];
            div()
                .w(px(POPOVER_WIDTH))
                .text_color(colour_to_rgba(active_theme(cx).roles.danger()))
                .child(self.tf("styles-a-catalogue-named-already-exists", &args, cx))
        });
        let weak = cx.entity().downgrade();
        let on = |act: fn(&mut Self, &mut Window, &mut Context<Self>)| {
            let weak = weak.clone();
            move |window: &mut Window, cx: &mut App| {
                let _ = weak.update(cx, |this, cx| act(this, window, cx));
            }
        };
        let (keep, revert) = (
            on(|this, _, cx| this.close_new_catalogue(cx)),
            on(|this, _, cx| this.close_new_catalogue(cx)),
        );
        let (create, changed) = (on(Self::create_typed), on(|_, _, cx| cx.notify()));
        let save = TierSaveButton::new(
            "newCatalogSave",
            &self.i18n,
            self.t("styles-create", cx),
            shared(tier),
            self.catalogs.has_project(),
        )
        .disabled(!self.catalogs.can_create(name.as_bytes(), tier))
        .on_save(move |_, window, cx| create(window, cx))
        .on_tier_change(move |tier, window, cx| {
            remember_tier(SAVE_TIER_LIST, tier, cx);
            changed(window, cx);
        });
        let popover = Popover::new(
            "newCatalogPopover",
            Some(self.ui.catalogue.new_button.get()),
            self.t("styles-new-catalogue", cx),
        )
        .show_title(true)
        .initial_focus(&naming.name.read(cx).focus_handle(cx))
        .on_keep(keep)
        .on_revert(revert)
        .child(
            div()
                .w(px(POPOVER_WIDTH))
                .capture_key_down(cx.listener(Self::new_catalogue_key))
                .child(
                    TextField::new("newCatalogName", &naming.name)
                        .aria_label(self.t("styles-catalogue-name", cx)),
                ),
        )
        .children(problem)
        .child(
            div()
                .flex()
                .flex_row_for(program_direction(cx))
                .justify_end_for(program_direction(cx))
                .child(save),
        );
        Some(popover.into_any_element())
    }

    /// The popovers of the catalogue row and of loading styles.
    pub(crate) fn catalogue_popovers(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let chooser = self.ui.catalogue.chooser.as_ref();
        self.new_catalogue_popover(cx)
            .into_iter()
            .chain(chooser.map(|(chooser, _)| chooser.clone().into_any_element()))
            .collect()
    }

    fn in_tiers(&self) -> bool {
        self.catalogs.has_project() && !self.catalogs.from_plugin() && !self.catalogs.in_cloud()
    }

    /// The least the catalogue row takes with everything in it.
    pub(crate) fn catalogue_row_width(&self, window: &mut Window, cx: &mut App) -> Pixels {
        const HEADING_END: f32 = 8.0;
        const BUTTON: f32 = 24.0;
        let heading = self.t("styles-catalogue", cx);
        let heading = text_width(&heading, FontWeight::SEMIBOLD, window, cx).ceil();
        let cloud_chip = if self.catalogs.cloud_enabled() {
            let label = self.cloud_pill_label(cx);
            let width = text_width(&label, FontWeight::MEDIUM, window, cx).ceil();
            f32::from(width) + 32.0 + ROW_GAP
        } else {
            0.0
        };
        let parts = if self.catalogs.in_cloud() {
            cloud_chip + BUTTON + 2.0 * ROW_GAP
        } else if self.in_tiers() {
            let chip =
                TierChip::width(&self.i18n, shared(self.catalogs.current_tier()), window, cx);
            cloud_chip + chip + 3.0 * BUTTON + 5.0 * ROW_GAP
        } else {
            cloud_chip + 2.0 * BUTTON + 3.0 * ROW_GAP
        };
        heading + px(HEADING_END + ComboBox::MIN_WIDTH + parts)
    }

    pub(crate) fn cloud_quota_text(&self, cx: &App) -> SharedString {
        self.tf(
            "styles-cloud-quota",
            &[
                (
                    "count",
                    FluentValue::from(self.catalogs.cloud_count() as i64),
                ),
                (
                    "limit",
                    FluentValue::from(self.catalogs.cloud_limit() as i64),
                ),
            ],
            cx,
        )
    }

    fn cloud_pill_label(&self, cx: &App) -> SharedString {
        format!(
            "{} · {}",
            self.t("styles-cloud", cx),
            self.cloud_quota_text(cx)
        )
        .into()
    }

    fn catalogue_box(&self, window: &mut Window, cx: &mut Context<Self>) -> ComboBox {
        let rows = self.catalog_rows();
        let (name, tier) = (self.catalog_name(), self.catalog_tier());
        let current = if self.catalogs.in_cloud() {
            None
        } else {
            rows.iter().position(|r| r.name == name && r.tier == tier)
        };
        let tiers = (rows.iter())
            .map(|row| ComboTier {
                tier: match row.tier.as_str() {
                    "project" => Some(SharedTier::Project),
                    "plugin" => None,
                    _ => Some(SharedTier::Mine),
                },
                hidden: row.hidden,
            })
            .collect();
        let items: Vec<SharedString> = rows.into_iter().map(|row| row.name.into()).collect();
        let list_width = if self.catalogs.has_project() {
            let widest = (items.iter())
                .map(|name| text_width(name, FontWeight::NORMAL, window, cx).ceil())
                .fold(px(0.0), Pixels::max);
            let chip =
                TierChip::width(&self.i18n, shared(self.catalogs.current_tier()), window, cx);
            ComboBox::MIN_WIDTH.max(f32::from(widest) + ComboBox::TEXT_MARGINS) + chip + 8.0
        } else {
            0.0
        };
        let view = cx.entity().downgrade();
        let mut combo = ComboBox::new("styleCatalog", items, current)
            .aria_label(self.t("styles-style-catalogue", cx))
            .presets(&self.i18n, tiers, self.catalogs.has_project())
            .accent_rows()
            .list_min_width(list_width)
            .on_select(move |index, window, cx| {
                let _ = view.update(cx, |this, cx| {
                    if let Some(row) = this.catalog_rows().into_iter().nth(index) {
                        let (name, tier) = (row.name, row.tier);
                        this.leave_for(StyleStep::ChooseCatalog { name, tier }, window, cx);
                    }
                });
            });
        if self.catalogs.in_cloud() {
            combo = combo.display_text(self.t("styles-cloud", cx));
        }
        combo
    }

    pub(crate) fn catalogue_row(
        &self,
        heading: AnyElement,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let dir = program_direction(cx);
        let roles = active_theme(cx).roles;
        let in_cloud = self.catalogs.in_cloud();
        let in_tiers = self.in_tiers();
        let tier = self.catalogs.current_tier();
        let deletable = !in_cloud
            && !self.catalogs.from_plugin()
            && (tier == Tier::Project || self.catalogs.current() != b"Default");
        let ui = &self.ui.catalogue;
        let cloud_chip = self.catalogs.cloud_enabled().then(|| {
            let at_limit = self.catalogs.cloud_at_limit();
            let label = self.cloud_pill_label(cx);
            let tip = self.tf(
                "styles-cloud-tier-tooltip",
                &[
                    (
                        "count",
                        FluentValue::from(self.catalogs.cloud_count() as i64),
                    ),
                    (
                        "limit",
                        FluentValue::from(self.catalogs.cloud_limit() as i64),
                    ),
                ],
                cx,
            );
            let border = if at_limit {
                roles.warning()
            } else if in_cloud {
                roles.accent()
            } else {
                roles.line()
            };
            let text_col = if at_limit {
                roles.warning()
            } else if in_cloud {
                roles.accent()
            } else {
                roles.text()
            };
            let hover = colour_to_rgba(roles.hover());
            let pill = div()
                .id("cloudTierChip")
                .flex_none()
                .h(px(22.0))
                .px(px(7.0))
                .rounded(px(11.0))
                .border_1()
                .border_color(colour_to_rgba(border))
                .when(in_cloud, |d| d.bg(colour_to_rgba(roles.select())))
                .flex()
                .flex_row_for(dir)
                .items_center()
                .gap(px(4.0))
                .text_size(role_px(TypeRole::SMALL, cx))
                .text_color(colour_to_rgba(text_col))
                .cursor_pointer()
                .hover(move |s| s.bg(hover))
                .child(icon("sync", 12.0, text_col))
                .child(label)
                .on_click(cx.listener(|this, _, window, cx| {
                    this.leave_for(StyleStep::ChooseCloud, window, cx);
                }));
            with_tooltip(pill, Some(tip))
        });
        let offline_pill = (in_cloud && self.catalogs.cloud_offline()).then(|| {
            div()
                .id("cloudOfflinePill")
                .flex_none()
                .h(px(20.0))
                .px(px(6.0))
                .rounded(px(RADIUS))
                .border_1()
                .border_color(colour_to_rgba(roles.line()))
                .text_size(role_px(TypeRole::SMALL, cx))
                .text_color(colour_to_rgba(roles.muted()))
                .flex()
                .items_center()
                .child(self.t("styles-cloud-offline", cx))
        });
        let refresh_cloud = in_cloud.then(|| {
            ToolButton::new(
                "refreshCloudStyles",
                "sync",
                self.t("styles-cloud-refresh", cx),
            )
            .tip(self.t("styles-cloud-refresh", cx))
            .on_click(cx.listener(|this, _, _, cx| this.refresh_cloud_styles(cx)))
        });
        let new = (!in_cloud).then(|| {
            let new = ToolButton::new("newCatalog", "add", self.t("styles-new-catalogue", cx))
                .on_click(cx.listener(|this, _, window, cx| this.open_new_catalogue(window, cx)));
            measured(&ui.new_button, new.into_any_element())
        });
        let delete = (!in_cloud).then(|| {
            ToolButton::new(
                "deleteCatalog",
                "delete",
                self.t("styles-delete-catalogue", cx),
            )
            .disabled(!deletable)
            .on_click(cx.listener(|this, _, window, cx| this.ask_delete_catalogue(window, cx)))
        });
        let chip = in_tiers.then(|| {
            TierChip::new("styleCatalogTier", &self.i18n, shared(tier))
                .disabled(self.catalogs.read_only())
        });
        let more = in_tiers.then(|| {
            let more = self.t("styles-more-options", cx);
            let button = ToolButton::new("catalogTierMenuButton", "panel-menu", more)
                .on_click(cx.listener(|this, _, window, cx| this.open_tier_menu(window, cx)));
            measured(&ui.tier_button, button.into_any_element())
        });
        let combo = self.catalogue_box(window, cx);
        div()
            .mt(px(8.0))
            .flex()
            .flex_row_for(dir)
            .items_center()
            .gap(px(ROW_GAP))
            .child(heading)
            .child(div().flex_1().min_w(px(0.0)).child(combo))
            .children(cloud_chip)
            .children(offline_pill)
            .children(refresh_cloud)
            .children(chip)
            .children(new)
            .children(delete)
            .children(more)
            .into_any_element()
    }

    /// Why the shown catalogue can't be changed or has a Cloud tier notice.
    pub(crate) fn catalogue_note(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let roles = active_theme(cx).roles;
        let muted = colour_to_rgba(roles.muted());
        if self.catalogs.in_cloud() {
            if self.catalogs.cloud_offline() {
                return Some(
                    div()
                        .text_size(role_px(TypeRole::SMALL, cx))
                        .text_color(muted)
                        .child(self.t("styles-cloud-offline-note", cx))
                        .into_any_element(),
                );
            }
            if self.catalogs.cloud_at_limit() {
                let text = self.tf(
                    "styles-cloud-limit-reached-note",
                    &[
                        (
                            "count",
                            FluentValue::from(self.catalogs.cloud_count() as i64),
                        ),
                        (
                            "limit",
                            FluentValue::from(self.catalogs.cloud_limit() as i64),
                        ),
                    ],
                    cx,
                );
                return Some(
                    div()
                        .flex()
                        .flex_row_for(program_direction(cx))
                        .items_center()
                        .gap(px(4.0))
                        .text_size(role_px(TypeRole::SMALL, cx))
                        .text_color(colour_to_rgba(roles.warning()))
                        .child(icon("notice-warning", 14.0, roles.warning()))
                        .child(text)
                        .into_any_element(),
                );
            }
            return None;
        }
        if !self.catalogs.read_only() {
            return None;
        }
        let note = |key: &str| div().text_color(muted).child(self.t(key, cx));
        if self.catalogs.unreadable() {
            return Some(note("styles-this-catalogue-could-not-be-read").into_any_element());
        }
        if !self.catalogs.from_plugin() {
            return Some(note("styles-hidden-by-the-project-s-3e498633").into_any_element());
        }
        let copy = self.t("styles-copy-to-my-catalogues", cx);
        let note = note("styles-this-catalogue-comes-with-a");
        Some(
            div()
                .flex()
                .flex_row_for(program_direction(cx))
                .items_center()
                .gap(px(8.0))
                .child(note.flex_1().min_w(px(0.0)))
                .child(Button::new("copyPluginCatalog", copy).on_click(cx.listener(
                    |this, _, window, cx| {
                        this.leave_for(StyleStep::CopyPluginCatalogue, window, cx);
                    },
                )))
                .into_any_element(),
        )
    }

    pub(crate) fn choose_from_catalogue_button(&self, cx: &mut Context<Self>) -> AnyElement {
        let usable = self.active_session(cx).is_some() && !self.catalogs.styles().is_empty();
        let button = Button::new(
            "styleNoneFromCatalog",
            self.t("styles-from-the-catalogue", cx),
        )
        .flat()
        .disabled(!usable)
        .on_click(cx.listener(|this, _, window, cx| {
            this.open_chooser(Choosing::FromCatalogue, window, cx);
        }));
        let bounds = &self.ui.catalogue.from_catalogue_button;
        measured(bounds, button.into_any_element()).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use hikari_shell::filter_matching_paths;

    use super::style_file_filter;

    #[test]
    fn a_chosen_ass_file_reaches_the_chooser() {
        let chosen = ["Episode 1.ass", "OLD.ASS", "notes.txt"].map(PathBuf::from);
        let kept = filter_matching_paths(chosen.to_vec(), &[style_file_filter()]);
        assert_eq!(kept, &chosen[..2]);
    }
}
