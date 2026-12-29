use std::borrow::Cow;
use std::collections::HashMap;

use gpui::{
    AnyView, AnyWindowHandle, App, Bounds, Context, Entity, EventEmitter, FocusHandle, Focusable,
    Global, KeyContext, KeyDownEvent, Keystroke, KeystrokeEvent, Modifiers, Pixels, Point, Render,
    SharedString, Size, Subscription, WeakEntity, Window, canvas, div, prelude::*, px, size,
};
use hikari_a11y::AnnouncementHostHandle;
use hikari_dock::{
    BasePanel, DockPanelEntry, DockPlacement, DockWorkspace, Panel, PanelEvent, PanelInfo,
    PanelState,
};
use hikari_document::{DocumentId, DocumentSession, SaveOptions};
use hikari_editor_core::{
    CycleTagKind, CycleValuesConfig, EditorOptions, EditorTextRole, LegacyTimebase,
    LineEditorState, MarginSlot, PluginSnippet, ReadingLimits, STATUS_CHOICES, SplitTimeMode,
    TagButton, TagButtonType, TagListOptions, TagRunInfo, TimeFieldRole, status_message,
    step_text_editor_font_size, text_editor_preferences_from_hub, utf16_range_to_utf8,
};
use hikari_seams::{EditorField, EditorFocusRequest, SpellMark, TextOffsetSpace};
use hikari_settings::{WindowId, ids};
use hikari_shell::controls::{completion, mark_focused_as_tab, next_starting_with, tab_focused};
use hikari_shell::line_advance::note_line_advanced;
use hikari_shell::{
    CommandRegistry, ContextMenuSpec, DocumentSessionChanged, DocumentSessionEntity,
    EDITOR_AI_SUBMENU, EditedCaret, EditedText, EditorFocusHandle, HotkeyWindow, I18nEntity,
    InlineAiHandle, KeymapChanged, KeymapHandle, LineSelection, LineSpan, LineText,
    LiteralMenuItem, LocaleChanged, MediaSessionChanged, MediaSessionHandle, PanelDescriptor,
    PanelRegistration, PanelRegistrationStore, PluginContent, ProblemsChanged, ProblemsHandle,
    QuickActionContext, QuickActionsHandle, SettingsChanged, SettingsEntity, SettingsHandle,
    ShellPreferences, TextMenuAction, TextMenuCapabilities, TypingStep, UiFont,
    WindowDocumentChanged, WindowGrammar, WindowSpelling, WorkspaceHandle, active_theme,
    build_text_menu_rows, clipboard_has_text, colour_to_rgba, line_suggestions, menu_is_open,
    menu_took_press, plugin_content, register_typing_history, shared_session, shell_window_of,
    show_context_menu, window_spell_checker,
};
use hikari_subtitle::{DetailsChange, LineId, SubtitleFormat};
use serde_json::json;

use crate::ass_input::{AssInputKind, AssTextInput, AssTextInputEvent, MaskedKey};
use crate::colour_popover::{ColourPickerOptions, ColourPopover, ColourPopoverEvent};
use crate::fields::{
    AlignmentPopoverState, DraggedField, EditorFocusField, INSPECTOR_CHROME_X, InspectorHeights,
    InspectorLayout, InspectorSlot, MaskedTimeFieldState, NumberFieldState, alignment_icon_role,
    alignment_tooltip, editor_problem_text, editor_tab_order, field_base_tooltip, margin_hint_text,
    pending_field_text,
};
use crate::grammar::ShownGrammar;
use crate::problem_marks::ProblemMark;
use crate::remove_tags_options::{
    RememberedRemoveTagsOptions, load_remove_tags_options,
    save_remove_tags_options as persist_remove_tags_options,
};
use crate::suggestions::PointerRested;
use crate::tag_buttons::{
    TagButtonEditorEvent, TagButtonEditorPopover, TagButtonsModel, can_move_visual,
    visual_button_indices,
};
use crate::tag_popup::{TagListPopup, TagListPopupEvent, TagListView, selected_announcement};
use crate::text_menu::{EditorContextMenuState, FixSuggestions, check_spelling_label};

mod tag_button_menu;
mod view;

pub const EDITOR_PANEL_NAME: &str = "Editor";
pub const TAG_LIST_OVERLAY_ID: &str = "editor.tag_list";
const TAG_LIST_OPTION: &str = "editor.tag_list.option";

fn editor_options_from_entity(settings: &SettingsEntity, window: WindowId) -> EditorOptions {
    let clamp = |id: &str| settings.integer(id, window).clamp(1, 1000) as i32;
    EditorOptions {
        live_editing: !settings.boolean(ids::VIDEO_DISABLE_LIVE_EDITING, window),
        dont_advance_on_times: settings
            .boolean(ids::EDITOR_DONT_GO_TO_NEXT_LINE_ON_TIMES_EDIT, window),
        all_chars_for_cps: settings.boolean(ids::GRID_CALC_SPACES_AND_PUNCTUATION_FOR_CPS, window),
        all_chars_for_wraps: settings
            .boolean(ids::GRID_CALC_SPACES_AND_PUNCTUATION_FOR_WRAPS, window),
        limits: ReadingLimits {
            cps_warning: clamp(ids::GRID_CPS_WARNING),
            cps_error: clamp(ids::GRID_CPS_ERROR),
            line_length: clamp(ids::GRID_LINE_LENGTH),
            max_lines: clamp(ids::GRID_MAX_LINES),
        },
        soft_line_break: settings.boolean(ids::EDITOR_SOFT_LINE_BREAK, window),
        save_after_character_count: settings
            .integer(ids::EDITOR_SAVE_AFTER_CHARACTER_COUNT, window)
            .clamp(0, 10_000) as u32,
    }
}

fn caret_after_change(before: &str, after: &str) -> usize {
    let a: Vec<u16> = before.encode_utf16().collect();
    let b: Vec<u16> = after.encode_utf16().collect();
    let mut prefix = 0;
    while prefix < a.len() && prefix < b.len() && a[prefix] == b[prefix] {
        prefix += 1;
    }
    let mut suffix = 0;
    while prefix + suffix < a.len()
        && prefix + suffix < b.len()
        && a[a.len() - 1 - suffix] == b[b.len() - 1 - suffix]
    {
        suffix += 1;
    }
    b.len() - suffix
}

fn typed_letter(ks: &Keystroke) -> Option<&str> {
    ks.key_char
        .as_deref()
        .filter(|typed| !typed.chars().any(char::is_control))
}

const TYPING_COMMIT_DELAY: std::time::Duration = std::time::Duration::from_millis(300);

fn status_names(i18n: &Entity<I18nEntity>, cx: &App) -> Vec<String> {
    let i18n = i18n.read(cx);
    STATUS_CHOICES
        .iter()
        .map(|status| i18n.get(status_message(*status)).into_owned())
        .collect()
}

/// Whether typing in the line text is written shortly after the last key, as the Karaoke layout does.
pub struct WritesWhileTyping(pub Box<dyn Fn(&App) -> bool>);

impl Global for WritesWhileTyping {}

/// L3 GPUI subtitle line editor panel wired to `hikari-editor-core` and `hikari-shell` seams.
pub struct EditorPanel {
    focus_handle: FocusHandle,
    controls_focus: FocusHandle,
    tab_entry: FocusHandle,
    pub(crate) i18n: Entity<I18nEntity>,
    settings: Entity<SettingsEntity>,
    pub(crate) settings_window: WindowId,
    pub(crate) active_session: Option<Entity<DocumentSessionEntity>>,
    pub(crate) state: LineEditorState,
    show_tags_pref: bool,
    show_frames_pref: bool,
    cycle_values: CycleValuesConfig,
    remove_tags_options: RememberedRemoveTagsOptions,
    translation_source_language: String,
    translation_target_language: String,
    active_role: EditorTextRole,
    original_panel_shown: bool,
    host_window: AnyWindowHandle,
    hide_original_on_video: bool,
    translation_glossary: String,
    original_input: Entity<AssTextInput>,
    translation_input: Entity<AssTextInput>,
    review_strip: Option<AnyView>,
    tag_buttons: TagButtonsModel,
    tag_button_popover: Entity<TagButtonEditorPopover>,
    colour_popover: Entity<ColourPopover>,
    tag_list_popup: Entity<TagListPopup>,
    spell_marks: [Vec<SpellMark>; 2],
    pub(crate) shown_grammar: ShownGrammar,
    last_active_line: Option<LineId>,
    context_menu: EditorContextMenuState,
    fix_suggestions: Option<FixSuggestions>,
    fix_suggestions_focus: FocusHandle,
    time_fields: [MaskedTimeFieldState; 3],
    number_fields: [NumberFieldState; 4],
    alignment_popover: AlignmentPopoverState,
    focused_field: EditorFocusField,
    actor_edit_text: String,
    speaker_edit_text: String,
    status_names: Vec<String>,
    effect_edit_text: String,
    actor_dropdown_open: bool,
    effect_dropdown_open: bool,
    folded_groups: [bool; 4],
    time_inputs: [Entity<AssTextInput>; 3],
    number_inputs: [Entity<AssTextInput>; 4],
    actor_input: Entity<AssTextInput>,
    speaker_input: Entity<AssTextInput>,
    effect_input: Entity<AssTextInput>,
    anchors: view::Anchors,
    tag_list_at: Option<Bounds<Pixels>>,
    announced_tag: String,
    open_dropdown: Option<EditorFocusField>,
    alignment_button_hovered: bool,
    alignment_grid_hovered: bool,
    alignment_hover_task: Option<gpui::Task<()>>,
    typing_commit: Option<gpui::Task<()>>,
    wheel_rest: f32,
    layout_dir: hikari_shell::LayoutDirection,
    reported_minimum: Option<Size<Pixels>>,
    slot_minimums: Vec<(InspectorSlot, f32)>,
    inspector_heights: InspectorHeights,
    panel_width: f32,
    panel_height: f32,
    last_focus_seq: u64,
    _session_sub: Option<Subscription>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<PanelEvent> for EditorPanel {}

impl Focusable for EditorPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl BasePanel for EditorPanel {
    fn panel_name(&self) -> &'static str {
        EDITOR_PANEL_NAME
    }

    fn dump(&self, _: &App) -> PanelState {
        let mut state = PanelState::new(EDITOR_PANEL_NAME);
        state.info = PanelInfo::panel(json!({
            "show_tags": self.state.show_tags(),
            "show_frames": self.state.show_frames(),
            "show_as_it_was": self.state.show_as_it_was(),
        }));
        state
    }
}

impl Panel for EditorPanel {
    fn title(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let i18n = self.i18n.read(cx);
        let key = if self.original_shown() {
            "editor-line-editor-translated"
        } else {
            "editor-line-editor-e316c392"
        };
        SharedString::from(i18n.get(key).into_owned())
    }
}

impl EditorPanel {
    pub fn new(i18n: Entity<I18nEntity>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let settings = cx.global::<SettingsHandle>().0.clone();
        let workspace = cx.global::<WorkspaceHandle>().0.clone();
        let media = cx.global::<MediaSessionHandle>().0.clone();
        let editor_focus = cx.global::<EditorFocusHandle>().0.clone();
        let settings_window =
            shell_window_of(window.window_handle().window_id(), cx).unwrap_or(WindowId(0));
        let shared = shared_session(settings_window, cx).expect("the workspace is installed");

        let original_label = SharedString::from(i18n.read(cx).get("editor-line-text").into_owned());
        let translation_label =
            SharedString::from(i18n.read(cx).get("editor-translated-text").into_owned());
        let original_input = cx.new(|cx| AssTextInput::new(original_label, "", cx));
        let translation_input = cx.new(|cx| AssTextInput::new(translation_label, "", cx));
        let tag_button_popover = cx.new(|_| TagButtonEditorPopover::new(i18n.clone()));
        let colour_popover = cx.new(|cx| {
            ColourPopover::installed(i18n.clone(), settings.clone(), settings_window, cx)
        });
        let tag_list_popup = cx.new(|_| TagListPopup::new(i18n.clone()));
        let line_input = |key: &str, kind: AssInputKind, cx: &mut Context<Self>| {
            let label = SharedString::from(i18n.read(cx).get(key).into_owned());
            cx.new(|cx| AssTextInput::new(label, "", cx).with_kind(kind))
        };
        let time_inputs = [
            line_input("editor-duration", AssInputKind::Masked, cx),
            line_input("editor-start", AssInputKind::Masked, cx),
            line_input("editor-end", AssInputKind::Masked, cx),
        ];
        let layer_kind = AssInputKind::Line {
            accepts: |c| c.is_ascii_digit() || matches!(c, '-' | '.' | ','),
            max_chars: 10,
        };
        let margin_kind = AssInputKind::Line {
            accepts: |c| c.is_ascii_digit() || matches!(c, '-' | '.' | ','),
            max_chars: 32767,
        };
        let value_kind = AssInputKind::Line {
            accepts: |c| c != ',',
            max_chars: 32767,
        };
        let speaker_kind = AssInputKind::Line {
            accepts: |c| !c.is_control(),
            max_chars: 32767,
        };
        let number_inputs = [
            line_input("editor-layer", layer_kind, cx),
            line_input("editor-left-margin", margin_kind, cx),
            line_input("editor-right-margin", margin_kind, cx),
            line_input("editor-vertical-margin", margin_kind, cx),
        ];
        let actor_input = line_input("editor-actor", value_kind, cx);
        let effect_input = line_input("editor-effect", value_kind, cx);
        let speaker_input = line_input("grid-speaker", speaker_kind, cx);

        let mut panel = Self {
            focus_handle: cx.focus_handle(),
            controls_focus: cx.focus_handle(),
            tab_entry: cx.focus_handle().tab_stop(true),
            i18n: i18n.clone(),
            settings: settings.clone(),
            settings_window,
            active_session: None,
            state: LineEditorState::new(),
            show_tags_pref: true,
            show_frames_pref: false,
            cycle_values: CycleValuesConfig::default(),
            remove_tags_options: RememberedRemoveTagsOptions::default(),
            translation_source_language: String::new(),
            translation_target_language: String::new(),
            active_role: EditorTextRole::Original,
            original_panel_shown: false,
            host_window: window.window_handle(),
            hide_original_on_video: false,
            translation_glossary: String::new(),
            original_input: original_input.clone(),
            translation_input: translation_input.clone(),
            review_strip: None,
            tag_buttons: TagButtonsModel::new(),
            tag_button_popover: tag_button_popover.clone(),
            colour_popover: colour_popover.clone(),
            tag_list_popup: tag_list_popup.clone(),
            spell_marks: [Vec::new(), Vec::new()],
            shown_grammar: ShownGrammar::default(),
            last_active_line: None,
            context_menu: EditorContextMenuState::default(),
            fix_suggestions: None,
            fix_suggestions_focus: cx.focus_handle(),
            time_fields: [
                MaskedTimeFieldState::new(TimeFieldRole::Duration),
                MaskedTimeFieldState::new(TimeFieldRole::Start),
                MaskedTimeFieldState::new(TimeFieldRole::End),
            ],
            number_fields: [
                NumberFieldState::layer(),
                NumberFieldState::margin(MarginSlot::Left),
                NumberFieldState::margin(MarginSlot::Right),
                NumberFieldState::margin(MarginSlot::Vertical),
            ],
            alignment_popover: AlignmentPopoverState::default(),
            focused_field: EditorFocusField::LineText,
            actor_edit_text: String::new(),
            speaker_edit_text: String::new(),
            status_names: status_names(&i18n, cx),
            effect_edit_text: String::new(),
            actor_dropdown_open: false,
            effect_dropdown_open: false,
            folded_groups: [false; 4],
            time_inputs: time_inputs.clone(),
            number_inputs: number_inputs.clone(),
            actor_input: actor_input.clone(),
            speaker_input: speaker_input.clone(),
            effect_input: effect_input.clone(),
            anchors: view::Anchors::default(),
            tag_list_at: None,
            announced_tag: String::new(),
            open_dropdown: None,
            alignment_button_hovered: false,
            alignment_grid_hovered: false,
            alignment_hover_task: None,
            typing_commit: None,
            wheel_rest: 0.0,
            layout_dir: hikari_shell::LayoutDirection::Ltr,
            reported_minimum: None,
            slot_minimums: Vec::new(),
            inspector_heights: InspectorHeights::default(),
            panel_width: 900.0,
            panel_height: 220.0,
            last_focus_seq: 0,
            _session_sub: None,
            _subscriptions: Vec::new(),
        };

        let initial_session = workspace.read(cx).active_session_in(settings_window);
        panel.attach_session(initial_session, cx);
        panel.load_settings(cx);
        panel.sync_timebase_from_media(cx);

        let sub_ws = cx.subscribe(&workspace, |this, _, event: &WindowDocumentChanged, cx| {
            if event.window == this.settings_window {
                this.attach_session(event.session.clone(), cx);
            }
        });
        let sub_shared = cx.subscribe(&shared, |this, _, _diff, cx| {
            this.reload_from_active(cx);
        });
        let sub_settings = cx.subscribe(&settings, |this, _, event: &SettingsChanged, cx| {
            if event.is_only_about("audio.") {
                return;
            }
            if event.is_only_about(ids::TEXT_EDITOR_FONT_SIZE) {
                this.load_settings(cx);
                cx.notify();
                return;
            }
            this.load_settings(cx);
            this.reload_from_active(cx);
        });
        let sub_media = cx.subscribe(&media, |this, _, event: &MediaSessionChanged, cx| {
            if event.timeline_changed {
                this.sync_timebase_from_media(cx);
                this.reload_from_active(cx);
            }
        });
        let sub_focus = cx.subscribe_in(
            &editor_focus,
            window,
            |this, _, req: &EditorFocusRequest, window, cx| {
                this.apply_focus_request(req, window, cx);
            },
        );
        let line_text_focus = original_input.focus_handle(cx);
        hikari_dock::set_panel_initial_focus(&panel.focus_handle, &line_text_focus, cx);
        let sub_orig = cx.subscribe_in(
            &original_input,
            window,
            |this, _, event: &AssTextInputEvent, window, cx| {
                this.handle_input_event(EditorTextRole::Original, event, window, cx);
            },
        );
        let sub_trans = cx.subscribe_in(
            &translation_input,
            window,
            |this, _, event: &AssTextInputEvent, window, cx| {
                this.handle_input_event(EditorTextRole::Translation, event, window, cx);
            },
        );
        let sub_orig_hover =
            cx.subscribe(&original_input, |this, _, rested: &PointerRested, cx| {
                this.ask_hover_text(EditorTextRole::Original, rested.at_utf16, cx);
            });
        let sub_trans_hover =
            cx.subscribe(&translation_input, |this, _, rested: &PointerRested, cx| {
                this.ask_hover_text(EditorTextRole::Translation, rested.at_utf16, cx);
            });
        let sub_tag_pop = cx.subscribe(
            &tag_button_popover,
            |this, _, event: &TagButtonEditorEvent, cx| {
                if let TagButtonEditorEvent::Saved {
                    editing_index,
                    button,
                } = event
                {
                    let _ = match editing_index {
                        Some(idx) => this.tag_buttons.replace(
                            *idx,
                            button.name.clone(),
                            button.tag.clone(),
                            button.kind,
                            button.icon.clone(),
                            &this.settings,
                            cx,
                        ),
                        None => this
                            .tag_buttons
                            .add(
                                button.name.clone(),
                                button.tag.clone(),
                                button.kind,
                                button.icon.clone(),
                                &this.settings,
                                cx,
                            )
                            .map(|_| ()),
                    };
                    cx.notify();
                }
            },
        );
        let sub_colour = cx.subscribe_in(
            &colour_popover,
            window,
            |this, _, event: &ColourPopoverEvent, window, cx| match event {
                ColourPopoverEvent::Preview(c) => {
                    this.preview_colour(*c, cx);
                }
                ColourPopoverEvent::Accept(_) => {
                    this.end_dialog(true, cx);
                    if !this.colour_popover.read(cx).is_open() {
                        this.input_for(this.active_role)
                            .update(cx, |view, cx| view.focus(window, cx));
                    }
                }
                ColourPopoverEvent::Cancel => {
                    this.end_dialog(false, cx);
                    if !this.colour_popover.read(cx).is_open() {
                        this.input_for(this.active_role)
                            .update(cx, |view, cx| view.focus(window, cx));
                    }
                }
                ColourPopoverEvent::Clear | ColourPopoverEvent::StartScreenSample => {}
            },
        );
        let sub_tag_list = cx.subscribe_in(
            &tag_list_popup,
            window,
            |this, _, event: &TagListPopupEvent, window, cx| {
                this.handle_tag_list_event(event, window, cx);
            },
        );

        let sub_i18n = cx.subscribe(&i18n, |this, i18n, _: &LocaleChanged, cx| {
            this.refresh_input_aria_labels(cx);
            this.status_names = status_names(&i18n, cx);
            cx.notify();
        });

        let mut field_subs = Vec::new();
        let field_inputs = [
            (EditorFocusField::Duration, time_inputs[0].clone()),
            (EditorFocusField::Start, time_inputs[1].clone()),
            (EditorFocusField::End, time_inputs[2].clone()),
            (EditorFocusField::Layer, number_inputs[0].clone()),
            (EditorFocusField::MarginLeft, number_inputs[1].clone()),
            (EditorFocusField::MarginRight, number_inputs[2].clone()),
            (EditorFocusField::MarginVertical, number_inputs[3].clone()),
            (EditorFocusField::Actor, actor_input.clone()),
            (EditorFocusField::Effect, effect_input.clone()),
            (EditorFocusField::Speaker, speaker_input.clone()),
        ];
        for (field, input) in field_inputs {
            field_subs.push(cx.subscribe_in(
                &input,
                window,
                move |this, _, event: &AssTextInputEvent, window, cx| {
                    this.handle_field_event(field, event, window, cx);
                },
            ));
            let handle = input.read(cx).focus_handle_ref().clone();
            field_subs.push(cx.on_focus(&handle, window, move |this, _, cx| {
                if this.focused_field != field {
                    this.focus_field(field, None, cx);
                }
            }));
            field_subs.push(cx.on_blur(&handle, window, move |this, window, cx| {
                if this.focused_field == field {
                    this.flush_field_on_blur(field, cx);
                    this.mirror_field_inputs(window, cx);
                    cx.notify();
                }
            }));
        }
        let panel_handle = panel.focus_handle.clone();
        field_subs.push(cx.on_focus(&panel_handle, window, |this, window, cx| {
            let field = if this.original_shown() {
                EditorFocusField::TranslationText
            } else {
                EditorFocusField::LineText
            };
            this.focus_field(field, Some(window), cx);
        }));
        let entry = panel.tab_entry.clone();
        field_subs.push(cx.on_focus(&entry, window, |this, window, cx| {
            if let Some(&first) = this.tab_order().first() {
                this.focus_field(first, Some(window), cx);
                mark_focused_as_tab(window, cx);
            }
        }));
        let original_handle = original_input.read(cx).focus_handle_ref().clone();
        field_subs.push(cx.on_focus(&original_handle, window, |this, _, cx| {
            if this.focused_field != EditorFocusField::LineText {
                this.focus_field(EditorFocusField::LineText, None, cx);
            }
        }));
        let translation_handle = translation_input.read(cx).focus_handle_ref().clone();
        field_subs.push(cx.on_focus(&translation_handle, window, |this, _, cx| {
            if this.focused_field != EditorFocusField::TranslationText {
                this.focus_field(EditorFocusField::TranslationText, None, cx);
            }
        }));

        for handle in [&original_handle, &translation_handle] {
            field_subs.push(cx.on_blur(handle, window, |this, _, cx| {
                if this.typing_commit.is_some() {
                    this.commit_typing(cx);
                }
            }));
        }

        panel._subscriptions = vec![
            cx.observe_global::<WindowSpelling>(Self::refresh_spelling),
            cx.observe_global::<WindowGrammar>(Self::refresh_grammar),
            cx.observe_global::<PluginContent>(Self::follow_plugin_snippets),
            sub_ws,
            sub_shared,
            sub_settings,
            sub_media,
            sub_focus,
            sub_orig,
            sub_trans,
            sub_orig_hover,
            sub_trans_hover,
            sub_tag_pop,
            sub_colour,
            sub_tag_list,
            sub_i18n,
        ];
        panel._subscriptions.extend(field_subs);
        panel.follow_plugin_snippets(cx);

        let this = cx.weak_entity();
        let sub_keys = cx.intercept_keystrokes(move |event, window, cx| {
            let taken = this.update(cx, |panel, cx| panel.take_shortcut(event, window, cx));
            if taken.unwrap_or(false) {
                cx.stop_propagation();
            }
        });
        panel._subscriptions.push(sub_keys);
        if let Some(keymap) = cx.try_global::<KeymapHandle>().map(|h| h.0.clone()) {
            let sub_keymap = cx.subscribe(&keymap, |this, _, _: &KeymapChanged, cx| {
                this.sync_inputs(cx);
                cx.notify();
            });
            panel._subscriptions.push(sub_keymap);
        }
        let this = cx.weak_entity();
        register_typing_history(
            move |session, step, window, cx| {
                let step = |panel: &mut Self, cx: &mut Context<Self>| {
                    panel.active_session.as_ref() == Some(session)
                        && panel.step_typing(step, window, cx)
                };
                this.update(cx, step).ok()
            },
            cx,
        );
        if let Some(problems) = cx.try_global::<ProblemsHandle>().map(|h| h.0.clone()) {
            let sub_problems = cx.subscribe(&problems, |this, _, event: &ProblemsChanged, cx| {
                if event.problems_changed {
                    this.refresh_problem_marks(cx);
                }
            });
            panel._subscriptions.push(sub_problems);
        }

        panel
    }

    fn step_typing(
        &mut self,
        step: TypingStep,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(session) = self.active_session.clone() else {
            return false;
        };
        let session = session.read(cx).session();
        match step {
            TypingStep::Undo => {
                self.state.can_undo_typing(session) && self.undo_in_editor(window, cx)
            }
            TypingStep::Redo => {
                self.state.can_redo_typing(session) && self.redo_in_editor(window, cx)
            }
        }
    }

    pub fn state(&self) -> &LineEditorState {
        &self.state
    }

    pub fn original_input(&self) -> &Entity<AssTextInput> {
        &self.original_input
    }

    pub fn translation_input(&self) -> &Entity<AssTextInput> {
        &self.translation_input
    }

    pub fn tag_buttons(&self) -> &TagButtonsModel {
        &self.tag_buttons
    }

    pub fn tag_button_popover(&self) -> &Entity<TagButtonEditorPopover> {
        &self.tag_button_popover
    }

    pub fn colour_popover(&self) -> &Entity<ColourPopover> {
        &self.colour_popover
    }

    pub fn tag_list_popup(&self) -> &Entity<TagListPopup> {
        &self.tag_list_popup
    }

    pub fn context_menu(&self) -> &EditorContextMenuState {
        &self.context_menu
    }

    pub fn close_context_menu(&mut self, cx: &mut Context<Self>) {
        self.context_menu.close();
        cx.notify();
    }

    pub fn fix_suggestions(&self) -> Option<&FixSuggestions> {
        self.fix_suggestions.as_ref()
    }

    pub fn spell_marks(&self, role: EditorTextRole) -> &[SpellMark] {
        &self.spell_marks[role.index()]
    }

    fn follow_plugin_snippets(&mut self, cx: &mut Context<Self>) {
        let snippets = plugin_content(cx).snippets.into_iter();
        let snippets = snippets.map(|snippet| PluginSnippet {
            plugin_id: snippet.plugin,
            plugin_name: snippet.plugin_name,
            title: snippet.title,
            prefix: snippet.prefix,
            insert: snippet.insert,
            description: snippet.description,
        });
        self.state
            .tag_list_mut()
            .set_plugin_snippets(snippets.collect());
        cx.notify();
    }

    fn show_tag_list_options(
        &mut self,
        spec: ContextMenuSpec,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let options = self.state.tag_list().options();
        let i18n = self.i18n.read(cx);
        let items = [
            (
                TagListOptions::SHOW_DESCRIPTION,
                "tag-list-show-description",
            ),
            (TagListOptions::SHOW_ALL_TAGS, "tag-list-show-all-tags"),
            (
                TagListOptions::SHOW_VSFILTER_MOD,
                "tag-list-show-vsfiltermod-tags",
            ),
        ]
        .map(|(option, key)| {
            LiteralMenuItem::new(TAG_LIST_OPTION, i18n.get(key).into_owned())
                .args(json!({ "option": option.bits() }))
                .enabled(true)
                .checked(options.contains(option))
                .into()
        });
        let weak = cx.entity().downgrade();
        let spec = ContextMenuSpec {
            items: items.into(),
            ..spec
        }
        .on_activate(move |id, args, window, cx| {
            let Some(option) = args.get("option").and_then(serde_json::Value::as_u64) else {
                return false;
            };
            id == TAG_LIST_OPTION
                && weak
                    .update(cx, |editor, cx| {
                        editor.toggle_tag_list_option(
                            TagListOptions::from_bits(option as u8),
                            window,
                            cx,
                        );
                    })
                    .is_ok()
        });
        show_context_menu(window, cx, spec);
    }

    fn handle_tag_list_event(
        &mut self,
        event: &TagListPopupEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let list = self.state.tag_list_mut();
        match event {
            TagListPopupEvent::Point(row) => {
                list.pointer_at(*row as isize);
            }
            TagListPopupEvent::Take(row) => {
                if list.pointer_at(*row as isize) {
                    self.accept_tag_list_row(window, cx);
                    return;
                }
            }
            TagListPopupEvent::Wheel(notches) => list.wheel(*notches),
            TagListPopupEvent::ScrollTo(row) => list.scroll_by(row - list.scroll_position()),
            TagListPopupEvent::OptionsBelow(bounds) => {
                let spec = ContextMenuSpec::new(bounds.origin, Vec::new()).below(*bounds);
                self.show_tag_list_options(spec, window, cx);
            }
            TagListPopupEvent::OptionsAt { row, position } => {
                if list.pointer_at(*row as isize) {
                    let spec = ContextMenuSpec::new(*position, Vec::new());
                    self.show_tag_list_options(spec, window, cx);
                }
            }
        }
        if self.state.tag_list().popup_shown() {
            self.refresh_tag_list(cx);
        }
    }

    fn refresh_tag_list(&mut self, cx: &mut Context<Self>) {
        let view = TagListView::new(self.state.tag_list(), self.i18n.read(cx));
        self.tag_list_popup
            .update(cx, |popup, cx| popup.show(view, cx));
        let said = selected_announcement(self.state.tag_list(), self.i18n.read(cx));
        if !said.is_empty() && said != self.announced_tag {
            self.announced_tag.clone_from(&said);
            if let Some(host) = cx.try_global::<AnnouncementHostHandle>() {
                host.0
                    .clone()
                    .update(cx, |host, cx| host.announce_polite(said, cx));
            }
        }
    }

    fn toggle_tag_list_option(
        &mut self,
        flag: TagListOptions,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(next) = self.state.tag_list_mut().toggle_option(flag) else {
            return;
        };
        let _ = self.settings.update(cx, |s, cx| {
            s.set(
                ids::TEXT_EDITOR_TAG_LIST_OPTIONS,
                i64::from(next.bits()),
                cx,
            )
        });
        let input = self.input_for(self.active_role).clone();
        let anchor = input.read(cx).caret_bounds().unwrap_or_default();
        self.sync_tag_list_overlay(anchor, cx);
        input.update(cx, |view, cx| view.focus(window, cx));
    }

    pub fn discard(&mut self, cx: &mut Context<Self>) {
        self.state.clear_typing_steps();
        self.close_tag_list(cx);
        self.state.snippet_walk_mut().end();
        for field in &mut self.time_fields {
            field.clear_modified();
        }
        for field in &mut self.number_fields {
            field.clear_modified();
        }
        if let Some(session_entity) = self.active_session.clone() {
            let state = &mut self.state;
            session_entity.update(cx, |doc, cx| {
                doc.update_session(cx, |session| state.discard(session));
            });
        }
        self.refresh_spell_marks(EditorTextRole::Original, cx);
        if self.state.translation_mode() {
            self.refresh_spell_marks(EditorTextRole::Translation, cx);
        }
        self.sync_inputs(cx);
        cx.notify();
    }

    pub fn insert_hard_space(
        &mut self,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) -> bool {
        let role = self.active_role;
        let sel = self.input_for(role).read(cx).selected_range_utf16();
        let Some(session_entity) = self.active_session.clone() else {
            return false;
        };
        let state = &mut self.state;
        let ok = session_entity.update(cx, |doc, cx| {
            doc.update_session(cx, |session| {
                state.edit_as_step(session, |state, session| {
                    state.insert_hard_space(session, role, sel.start, sel.end)
                })
            })
        });
        if ok {
            self.sync_inputs(cx);
            let win_ref = window.as_deref();
            self.apply_pending_selection(win_ref, cx);
            if let Some(win) = window {
                self.input_for(role)
                    .update(cx, |view, cx| view.focus(win, cx));
            }
            cx.notify();
        }
        ok
    }

    pub fn insert_time_difference(
        &mut self,
        from_end: bool,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) -> bool {
        let video_ms = {
            let media = cx.global::<MediaSessionHandle>().0.read(cx);
            media
                .current_frame()
                .and_then(|frame| media.timeline().ms_at_frame(frame))
        };
        let Some(video_ms) = video_ms else {
            return false;
        };
        let target = self.line_text_role(LineText::Edited);
        let sel = self.input_for(target).read(cx).selected_range_utf16();
        let Some(session_entity) = self.active_session.clone() else {
            return false;
        };
        let state = &mut self.state;
        let ok = session_entity.update(cx, |doc, cx| {
            doc.update_session(cx, |session| {
                state.edit_as_step(session, |state, session| {
                    state.insert_time_difference(session, from_end, video_ms, sel.start, sel.end)
                })
            })
        });
        if ok {
            self.sync_inputs(cx);
            self.apply_pending_selection(window.as_deref(), cx);
            cx.notify();
        }
        ok
    }

    fn can_step_typing(
        &self,
        can_step: fn(&LineEditorState, &DocumentSession) -> bool,
        cx: &App,
    ) -> bool {
        self.active_session
            .as_ref()
            .is_some_and(|session| can_step(&self.state, session.read(cx).session()))
    }

    pub fn undo_in_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.step_in_editor(TypingStep::Undo, window, cx)
    }

    pub fn redo_in_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.step_in_editor(TypingStep::Redo, window, cx)
    }

    fn step_in_editor(
        &mut self,
        step: TypingStep,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(session) = self.active_session.clone() else {
            return false;
        };
        let shown =
            |panel: &Self, role, cx: &App| panel.input_for(role).read(cx).content().to_owned();
        let other = match self.active_role {
            EditorTextRole::Original => EditorTextRole::Translation,
            EditorTextRole::Translation => EditorTextRole::Original,
        };
        let before = [self.active_role, other].map(|role| (role, shown(self, role, cx)));
        let state = &mut self.state;
        let typing = session.update(cx, |doc, cx| {
            doc.update_session(cx, |session| match step {
                TypingStep::Undo => state.undo_typing(session),
                TypingStep::Redo => state.redo_typing(session),
            })
        });
        if typing {
            self.sync_inputs(cx);
        } else {
            let stepped = session.update(cx, |doc, cx| match step {
                TypingStep::Undo => doc.undo(cx),
                TypingStep::Redo => doc.redo(cx),
            });
            if !stepped {
                return false;
            }
            self.reload_from_active(cx);
        }
        let changed = before.into_iter().find_map(|(role, before)| {
            let after = shown(self, role, cx);
            (after != before).then(|| {
                let caret = caret_after_change(&before, &after);
                (role, caret)
            })
        });
        if let Some((role, caret)) = changed {
            self.input_for(role).update(cx, |view, cx| {
                view.select_utf16(caret, caret, Some(window), cx);
            });
        }
        cx.notify();
        true
    }

    pub fn open_context_menu_for(
        &mut self,
        role: EditorTextRole,
        offset_utf8: usize,
        from_keyboard: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if from_keyboard && self.state.tag_list().open() {
            self.context_menu.open = false;
            let below = self.tag_list_popup.read(cx).options_button();
            let spec = ContextMenuSpec::new(below.origin, Vec::new()).below(below);
            self.show_tag_list_options(spec, window, cx);
            return;
        }
        self.active_role = role;
        let input = self.input_for(role).read(cx);
        let read_only = input.is_read_only();
        let has_selection = !input.selected_range_utf8().is_empty();
        let has_text = !input.content().is_empty();
        let can_undo = self.can_step_typing(LineEditorState::can_undo_typing, cx)
            || self
                .active_session
                .as_ref()
                .is_some_and(|s| s.read(cx).session().can_undo());
        let can_redo = self.can_step_typing(LineEditorState::can_redo_typing, cx)
            || self
                .active_session
                .as_ref()
                .is_some_and(|s| s.read(cx).session().can_redo());
        let can_paste = clipboard_has_text(cx);

        let grammar = self.shown_grammar.at(role, offset_utf8);
        let (suggestions, word_range_utf16) = match &grammar {
            Some(fix) => (fix.mark.suggestions.clone(), None),
            None => self.spelling_suggestions_at(role, offset_utf8, cx),
        };
        let spelling_toggle_visible = if self.state.translation_mode() {
            role == EditorTextRole::Translation
        } else {
            role == EditorTextRole::Original
        };
        let spelling_toggle_checked = self
            .settings
            .read(cx)
            .boolean(ids::EDITOR_SPELLCHECKER, self.settings_window);
        let i18n = self.i18n.read(cx);
        let text_rows = build_text_menu_rows(
            i18n,
            TextMenuCapabilities {
                read_only,
                has_selection,
                has_text,
                can_undo,
                can_redo,
                can_paste,
            },
        );
        self.context_menu = EditorContextMenuState {
            open: true,
            role,
            field: None,
            spelling_suggestions: suggestions,
            spelling_word_range_utf16: word_range_utf16,
            grammar,
            spelling_toggle_visible,
            spelling_toggle_label: check_spelling_label(i18n),
            spelling_toggle_checked,
            has_installed_languages_submenu: false,
            text_rows_separator_visible: true,
            text_rows,
        };
        cx.notify();
    }

    pub fn trigger_spelling_suggestion(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(replacement) = self.context_menu.spelling_suggestions.get(index).cloned() else {
            return false;
        };
        let role = self.context_menu.role;
        self.context_menu.close();
        if let Some(fix) = self.context_menu.grammar.clone() {
            return self.apply_grammar_fix(role, &fix, &replacement, window, cx);
        }
        let Some(range) = self.context_menu.spelling_word_range_utf16.clone() else {
            return false;
        };
        self.apply_spelling_fix(role, range.start, range.end, &replacement, window, cx)
    }

    pub fn take_fix_suggestion(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(FixSuggestions {
            role,
            word_utf16,
            rows,
            ..
        }) = self.fix_suggestions.take()
        else {
            return false;
        };
        self.input_for(role)
            .update(cx, |input, cx| input.focus(window, cx));
        cx.notify();
        rows.get(index).is_some_and(|word| {
            self.apply_spelling_fix(role, word_utf16.start, word_utf16.end, word, window, cx)
        })
    }

    fn apply_spelling_fix(
        &mut self,
        role: EditorTextRole,
        start_utf16: usize,
        end_utf16: usize,
        replacement: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(session_entity) = self.active_session.clone() else {
            return false;
        };
        let state = &mut self.state;
        let ok = session_entity.update(cx, |doc, cx| {
            doc.update_session(cx, |session| {
                state.replace_spelling_word(session, role, start_utf16, end_utf16, replacement)
            })
        });
        if ok {
            self.show_fixed_text(role, cx);
            self.apply_pending_selection(Some(window), cx);
        }
        ok
    }

    pub(crate) fn show_fixed_text(&mut self, role: EditorTextRole, cx: &mut Context<Self>) {
        self.state.clear_typing_steps();
        self.refresh_spell_marks(role, cx);
        self.sync_inputs(cx);
        cx.notify();
    }

    pub fn trigger_text_menu_action(
        &mut self,
        action: TextMenuAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let field = self.context_menu.field;
        let input = field
            .and_then(|field| self.field_input(field))
            .unwrap_or_else(|| self.input_for(self.context_menu.role).clone());
        input.update(cx, |input, cx| input.run_menu_action(action, window, cx));
    }

    fn spelling_suggestions_at(
        &self,
        role: EditorTextRole,
        offset_utf8: usize,
        cx: &mut App,
    ) -> (Vec<String>, Option<std::ops::Range<usize>>) {
        if !self.state.text_state().is_spell_checked() {
            return (Vec::new(), None);
        }
        let marks = &self.spell_marks[role.index()];
        let Some(mark) = marks
            .iter()
            .find(|m| offset_utf8 >= m.range.start && offset_utf8 <= m.range.end)
        else {
            return (Vec::new(), None);
        };
        let text = match role {
            EditorTextRole::Original => self.state.text(),
            EditorTextRole::Translation => self.state.translation_text(),
        };
        let Some(word) = text.get(mark.range.clone()) else {
            return (Vec::new(), None);
        };
        let checker = window_spell_checker(self.settings_window, cx);
        if checker.is_noop() || !checker.ready() {
            return (Vec::new(), None);
        }
        let suggestions = checker.suggestions(word, &[], 8);
        let start_u16 = text[..mark.range.start].encode_utf16().count();
        let end_u16 = text[..mark.range.end].encode_utf16().count();
        (suggestions, Some(start_u16..end_u16))
    }

    pub fn show_tags(&self) -> bool {
        self.show_tags_pref
    }

    pub fn show_frames(&self) -> bool {
        self.show_frames_pref
    }

    pub fn set_show_tags(&mut self, show: bool, cx: &mut Context<Self>) {
        self.show_tags_pref = show;
        let hide = !show;
        let _ = self
            .settings
            .update(cx, |s, cx| s.set(ids::EDITOR_HIDE_TAGS, hide, cx));
        if let Some(session_entity) = self.active_session.clone() {
            let session = session_entity.read(cx).session();
            self.state.set_show_tags(show, session);
        }
        self.sync_inputs(cx);
        cx.notify();
    }

    pub fn toggle_show_tags(&mut self, cx: &mut Context<Self>) {
        self.set_show_tags(!self.show_tags_pref, cx);
    }

    pub fn set_show_frames(&mut self, show: bool, cx: &mut Context<Self>) {
        self.show_frames_pref = show;
        let _ = self.settings.update(cx, |s, cx| {
            s.set(ids::EDITOR_TIMES_TO_FRAMES_SWITCH, show, cx)
        });
        if let Some(session_entity) = self.active_session.clone() {
            let session = session_entity.read(cx).session();
            self.state.set_show_frames(show, session);
        }
        self.sync_fields_from_state();
        cx.notify();
    }

    pub fn set_show_as_it_was(&mut self, show: bool, cx: &mut Context<Self>) {
        self.state.set_show_as_it_was(show);
        let _ = self
            .settings
            .update(cx, |s, cx| s.set(ids::EDITOR_SHOW_AS_IT_WAS, show, cx));
        cx.notify();
    }

    pub fn set_move_tags(&mut self, on: bool, window: Option<&mut Window>, cx: &mut Context<Self>) {
        let _ = self.settings.update(cx, |s, cx| {
            s.set(ids::TRANSLATION_AUTO_MOVE_TAGS_FROM_ORIGINAL, on, cx)
        });
        let cur_caret = self.translation_input.read(cx).cursor_utf16();
        let next_caret = if let Some(session_entity) = self.active_session.clone() {
            let session = session_entity.read(cx).session();
            self.state.set_move_tags_in(session, on, cur_caret)
        } else {
            self.state.set_move_tags(on);
            cur_caret
        };
        self.sync_inputs(cx);
        self.translation_input.update(cx, |view, cx| {
            view.select_utf16(next_caret, next_caret, window.as_deref(), cx);
        });
        cx.notify();
    }

    pub fn video_text(&self) -> &str {
        self.state.video_text()
    }

    pub fn tag_runs(&self, cx: &App) -> Vec<TagRunInfo> {
        let Some(entity) = self.active_session.as_ref() else {
            return Vec::new();
        };
        self.state.tag_runs(entity.read(cx).session())
    }

    pub fn accept_suggested_runs(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(session_entity) = self.active_session.clone() else {
            return false;
        };
        let state = &mut self.state;
        let ok = session_entity.update(cx, |doc, cx| {
            doc.update_session(cx, |session| state.accept_suggested_runs(session))
        });
        if ok {
            self.sync_inputs(cx);
            cx.notify();
        }
        ok
    }

    pub fn dismiss_suggested_runs(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(session_entity) = self.active_session.clone() else {
            return false;
        };
        let ok = self
            .state
            .dismiss_suggested_runs(session_entity.read(cx).session());
        if ok {
            cx.notify();
        }
        ok
    }

    pub fn paste_selection_to_translation(
        &mut self,
        window: Option<&Window>,
        cx: &mut Context<Self>,
    ) -> bool {
        let orig_sel = self.original_input.read(cx).selected_range_utf16();
        let trans_caret = self.translation_input.read(cx).cursor_utf16();
        let Some(session_entity) = self.active_session.clone() else {
            return false;
        };
        let state = &mut self.state;
        let ok = session_entity.update(cx, |doc, cx| {
            doc.update_session(cx, |session| {
                state.paste_selection_to_translation(
                    session,
                    orig_sel.start,
                    orig_sel.end,
                    trans_caret,
                )
            })
        });
        if ok {
            self.sync_inputs(cx);
            self.apply_pending_selection(window, cx);
            cx.notify();
        }
        ok
    }

    pub fn comment_out_original(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(session_entity) = self.active_session.clone() else {
            return false;
        };
        let state = &mut self.state;
        let ok = session_entity.update(cx, |doc, cx| {
            doc.update_session(cx, |session| state.comment_out_original(session))
        });
        if ok {
            self.sync_inputs(cx);
            cx.notify();
        }
        ok
    }

    pub fn insert_as_it_was(
        &mut self,
        role: EditorTextRole,
        window: Option<&Window>,
        cx: &mut Context<Self>,
    ) -> bool {
        let sel = self.input_for(role).read(cx).selected_range_utf16();
        let Some(session_entity) = self.active_session.clone() else {
            return false;
        };
        let state = &mut self.state;
        let ok = session_entity.update(cx, |doc, cx| {
            doc.update_session(cx, |session| {
                state.insert_as_it_was(session, role, sel.start, sel.end)
            })
        });
        if ok {
            self.sync_inputs(cx);
            self.apply_pending_selection(window, cx);
            cx.notify();
        }
        ok
    }

    pub fn can_split_here(&self, role: EditorTextRole, cx: &App) -> bool {
        let caret = self.input_for(role).read(cx).cursor_utf16();
        self.state.can_split_here(role, caret)
    }

    pub fn split_line_here(
        &mut self,
        role: EditorTextRole,
        mode: SplitTimeMode,
        cx: &mut Context<Self>,
    ) -> bool {
        let caret = self.input_for(role).read(cx).cursor_utf16();
        let Some(session_entity) = self.active_session.clone() else {
            return false;
        };
        let state = &mut self.state;
        let ok = session_entity.update(cx, |doc, cx| {
            doc.update_session(cx, |session| {
                state.split_line_here(session, role, caret, mode)
            })
        });
        self.sync_inputs(cx);
        cx.notify();
        ok
    }

    /// Tells the editor whether the Original panel is shown. In translation mode it then hosts
    /// the original text field and the editor keeps only the translation.
    pub fn set_original_panel_shown(&mut self, shown: bool, cx: &mut Context<Self>) {
        if self.original_panel_shown != shown {
            self.original_panel_shown = shown;
            self.sync_inputs(cx);
            cx.notify();
        }
    }

    pub fn original_shown(&self) -> bool {
        self.state.translation_mode() && self.original_panel_shown
    }

    pub fn hide_original_on_video(&self) -> bool {
        self.hide_original_on_video
    }

    pub fn translation_glossary(&self) -> &str {
        &self.translation_glossary
    }

    pub fn cycle_values(&self) -> &CycleValuesConfig {
        &self.cycle_values
    }

    pub fn cycle_values_for(&self, tag: CycleTagKind) -> &[Vec<u8>] {
        self.cycle_values.values(tag)
    }

    pub fn remove_tags_options(&self) -> RememberedRemoveTagsOptions {
        self.remove_tags_options
    }

    pub fn save_remove_tags_options(
        &mut self,
        value: RememberedRemoveTagsOptions,
        cx: &mut Context<Self>,
    ) -> bool {
        self.remove_tags_options = value;
        let saved = persist_remove_tags_options(&self.settings, &value, cx);
        cx.notify();
        saved
    }

    pub fn translation_source_language(&self) -> &str {
        &self.translation_source_language
    }

    pub fn translation_target_language(&self) -> &str {
        &self.translation_target_language
    }

    pub fn add_tag_button(
        &mut self,
        name: String,
        tag: String,
        kind: TagButtonType,
        icon: String,
        cx: &mut Context<Self>,
    ) -> Result<usize, hikari_editor_core::TagButtonProblem> {
        let res = self
            .tag_buttons
            .add(name, tag, kind, icon, &self.settings, cx);
        cx.notify();
        res
    }

    pub fn edit_tag_button(
        &mut self,
        index: usize,
        name: String,
        tag: String,
        kind: TagButtonType,
        icon: String,
        cx: &mut Context<Self>,
    ) -> Result<(), hikari_editor_core::TagButtonProblem> {
        let res = self
            .tag_buttons
            .replace(index, name, tag, kind, icon, &self.settings, cx);
        cx.notify();
        res
    }

    pub fn remove_tag_button(&mut self, index: usize, cx: &mut Context<Self>) -> bool {
        let ok = self.tag_buttons.remove(index, &self.settings, cx);
        cx.notify();
        ok
    }

    pub fn move_tag_button_visual(
        &mut self,
        index: usize,
        move_right: bool,
        cx: &mut Context<Self>,
    ) -> Option<usize> {
        let rtl = self.i18n.read(cx).right_to_left();
        let moved = self
            .tag_buttons
            .move_visual(index, move_right, rtl, &self.settings, cx);
        cx.notify();
        moved
    }

    pub fn can_move_tag_button_visual(&self, index: usize, cx: &App) -> (bool, bool) {
        let rtl = self.i18n.read(cx).right_to_left();
        can_move_visual(index, self.tag_buttons.count(), rtl)
    }

    pub fn visual_tag_button_order(&self, cx: &App) -> Vec<usize> {
        let rtl = self.i18n.read(cx).right_to_left();
        visual_button_indices(self.tag_buttons.count(), rtl)
    }

    pub fn open_add_tag_button_popover(
        &mut self,
        anchor: Option<Bounds<Pixels>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.tag_buttons.is_full() {
            self.tag_button_popover
                .update(cx, |pop, cx| pop.open(anchor, None, window, cx));
        }
    }

    pub fn open_edit_tag_button_popover(
        &mut self,
        index: usize,
        anchor: Option<Bounds<Pixels>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(button) = self.tag_buttons.button(index) {
            self.tag_button_popover.update(cx, |pop, cx| {
                pop.open(anchor, Some((index, button)), window, cx);
            });
        }
    }

    pub fn trigger_tag_button(
        &mut self,
        index: usize,
        window: Option<&Window>,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(button) = self.tag_buttons.button(index).cloned() else {
            return false;
        };
        self.apply_tag_button(&button, window, cx)
    }

    pub fn apply_tag_button(
        &mut self,
        button: &TagButton,
        window: Option<&Window>,
        cx: &mut Context<Self>,
    ) -> bool {
        let role = self.active_role;
        let sel = self.input_for(role).read(cx).selected_range_utf16();
        let Some(session_entity) = self.active_session.clone() else {
            return false;
        };
        let state = &mut self.state;
        let ok = session_entity.update(cx, |doc, cx| {
            doc.update_session(cx, |session| {
                state.apply_tag_button_in(
                    session,
                    role,
                    &button.tag,
                    button.kind,
                    sel.start,
                    sel.end,
                )
            })
        });
        if ok {
            self.sync_inputs(cx);
            self.apply_pending_selection(window, cx);
            cx.notify();
        }
        ok
    }

    pub fn toggle_format_tag(
        &mut self,
        tag: char,
        window: Option<&Window>,
        cx: &mut Context<Self>,
    ) -> bool {
        let role = self.active_role;
        let sel = self.input_for(role).read(cx).selected_range_utf16();
        let Some(session_entity) = self.active_session.clone() else {
            return false;
        };
        let state = &mut self.state;
        let ok = session_entity.update(cx, |doc, cx| {
            doc.update_session(cx, |session| {
                state.edit_as_step(session, |state, session| {
                    state.toggle_tag_in(session, role, tag, sel.start, sel.end)
                })
            })
        });
        if ok {
            self.sync_inputs(cx);
            self.apply_pending_selection(window, cx);
            cx.notify();
        }
        ok
    }

    fn colour_title(&self, slot: i32, cx: &gpui::App) -> SharedString {
        let key = match slot {
            1 => "editor-primary-colour",
            2 => "editor-secondary-colour-for-karaoke",
            3 => "editor-border-colour",
            _ => "editor-shadow-colour",
        };
        self.i18n.read(cx).get(key).into_owned().into()
    }

    pub fn open_colour_dialog(&mut self, slot: i32, cx: &mut Context<Self>) -> bool {
        self.open_colour_dialog_with_click(slot, false, cx)
    }

    pub fn open_colour_dialog_with_click(
        &mut self,
        slot: i32,
        right_click: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.colour_popover.read(cx).is_open() {
            let unreported = self
                .colour_popover
                .update(cx, |pop, cx| pop.accept_for_reopen(cx));
            if let Some(colour) = unreported {
                self.preview_colour(colour, cx);
            }
            self.end_dialog(true, cx);
        }
        let role = self.active_role;
        let sel = self.input_for(role).read(cx).selected_range_utf16();
        let Some(session_entity) = self.active_session.clone() else {
            return false;
        };
        let initial = {
            let doc = session_entity.read(cx);
            self.state
                .begin_colour(doc.session(), slot, role, sel.start, sel.end)
        };
        if let Some(colour) = initial {
            let switch_clicks = self
                .settings
                .read(cx)
                .boolean(ids::COLOUR_PICKER_SWITCH_CLICKS, self.settings_window);
            let options = ColourPickerOptions {
                slot,
                title: self.colour_title(slot, cx),
                start_dropper: right_click != switch_clicks,
                anchor: self.colour_anchor(slot),
                ..ColourPickerOptions::default()
            };
            self.colour_popover
                .update(cx, |pop, cx| pop.open_with(colour, options, cx));
            cx.notify();
            true
        } else {
            false
        }
    }

    pub fn preview_colour(
        &mut self,
        colour: hikari_editor_core::TagColour,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(session_entity) = self.active_session.clone() else {
            return false;
        };
        let state = &mut self.state;
        let ok = session_entity.update(cx, |doc, cx| {
            doc.update_session(cx, |session| state.change_colour(session, colour))
        });
        if ok {
            self.sync_inputs(cx);
            cx.notify();
        }
        ok
    }

    pub fn end_dialog(&mut self, accepted: bool, cx: &mut Context<Self>) {
        let Some(session_entity) = self.active_session.clone() else {
            return;
        };
        let state = &mut self.state;
        session_entity.update(cx, |doc, cx| {
            doc.update_session(cx, |session| state.end_dialog(session, accepted));
        });
        self.sync_inputs(cx);
        self.apply_pending_selection(None, cx);
        cx.notify();
    }

    pub fn commit(&mut self, advance: bool, cx: &mut Context<Self>) -> bool {
        let Some(session_entity) = self.active_session.clone() else {
            return false;
        };
        self.state.clear_typing_steps();
        let state = &mut self.state;
        let ok = session_entity.update(cx, |doc, cx| {
            doc.update_session(cx, |session| {
                if advance {
                    state.next_line(session, true)
                } else {
                    state.commit(session)
                }
            })
        });
        if ok && advance {
            note_line_advanced(cx);
        }
        self.refresh_spell_marks(EditorTextRole::Original, cx);
        if self.state.translation_mode() {
            self.refresh_spell_marks(EditorTextRole::Translation, cx);
        }
        self.sync_inputs(cx);
        cx.notify();
        ok
    }

    fn commit_typing_later(&mut self, cx: &mut Context<Self>) {
        let writes = cx
            .try_global::<WritesWhileTyping>()
            .is_some_and(|writes| (writes.0)(cx));
        if !writes {
            return;
        }
        self.typing_commit = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(TYPING_COMMIT_DELAY).await;
            this.update(cx, |this, cx| {
                let inputs = [&this.original_input, &this.translation_input];
                if inputs.iter().any(|input| input.read(cx).is_composing()) {
                    this.commit_typing_later(cx);
                } else {
                    this.commit_typing(cx);
                }
            })
            .ok();
        }));
    }

    fn commit_typing(&mut self, cx: &mut Context<Self>) {
        self.typing_commit = None;
        let Some(session) = self.active_session.clone() else {
            return;
        };
        self.state.clear_typing_steps();
        let state = &mut self.state;
        session.update(cx, |doc, cx| {
            doc.update_session(cx, |session| state.commit_typing(session))
        });
        self.sync_inputs(cx);
        cx.notify();
    }

    pub fn revert_line(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(session_entity) = self.active_session.clone() else {
            return false;
        };
        let state = &mut self.state;
        let ok = session_entity.update(cx, |doc, cx| {
            doc.update_session(cx, |session| state.revert_line(session))
        });
        if ok {
            self.state.clear_typing_steps();
            self.sync_inputs(cx);
            cx.notify();
        }
        ok
    }

    pub fn toggle_comment(&mut self, cx: &mut Context<Self>) -> bool {
        let next = !self.state.comment();
        let Some(session_entity) = self.active_session.clone() else {
            return false;
        };
        let state = &mut self.state;
        let ok = session_entity.update(cx, |doc, cx| {
            doc.update_session(cx, |session| state.set_comment(session, next))
        });
        if ok {
            self.state.clear_typing_steps();
        }
        self.refresh_spell_marks(EditorTextRole::Original, cx);
        if self.state.translation_mode() {
            self.refresh_spell_marks(EditorTextRole::Translation, cx);
        }
        self.sync_inputs(cx);
        cx.notify();
        ok
    }

    pub fn toggle_unconfirmed(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(session_entity) = self.active_session.clone() else {
            return false;
        };
        let state = &mut self.state;
        let ok = session_entity.update(cx, |doc, cx| {
            doc.update_session(cx, |session| state.toggle_unconfirmed(session))
        });
        if ok {
            self.state.clear_typing_steps();
        }
        cx.notify();
        ok
    }

    pub fn toggle_unconfirmed_and_advance(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(session_entity) = self.active_session.clone() else {
            return false;
        };
        let state = &mut self.state;
        let ok = session_entity.update(cx, |doc, cx| {
            doc.update_session(cx, |s| state.toggle_unconfirmed_and_advance(s))
        });
        if ok {
            self.state.clear_typing_steps();
        }
        self.sync_inputs(cx);
        cx.notify();
        ok
    }

    pub fn find_next_untranslated(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(session_entity) = self.active_session.clone() else {
            return false;
        };
        let state = &mut self.state;
        let ok = session_entity.update(cx, |doc, cx| {
            doc.update_session(cx, |s| state.find_next_untranslated(s))
        });
        self.sync_inputs(cx);
        cx.notify();
        ok
    }

    pub fn find_next_unconfirmed(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(session_entity) = self.active_session.clone() else {
            return false;
        };
        let state = &mut self.state;
        let ok = session_entity.update(cx, |doc, cx| {
            doc.update_session(cx, |s| state.find_next_unconfirmed(s))
        });
        self.sync_inputs(cx);
        cx.notify();
        ok
    }

    pub fn split_line(&mut self, window: Option<&Window>, cx: &mut Context<Self>) -> bool {
        let role = self.active_role;
        let sel = self.input_for(role).read(cx).selected_range_utf16();
        let Some(session_entity) = self.active_session.clone() else {
            return false;
        };
        let state = &mut self.state;
        let ok = session_entity.update(cx, |doc, cx| {
            doc.update_session(cx, |session| {
                state.edit_as_step(session, |state, session| {
                    state.split_line(session, role, sel.start, sel.end)
                })
            })
        });
        if ok {
            self.sync_inputs(cx);
            self.apply_pending_selection(window, cx);
            cx.notify();
        }
        ok
    }

    fn shortcut_action(
        &self,
        keystroke: &Keystroke,
        in_line_text: bool,
        cx: &App,
    ) -> Option<String> {
        let allow_numpad = cx
            .try_global::<ShellPreferences>()
            .is_some_and(|prefs| prefs.allow_numpad_hotkeys);
        cx.try_global::<KeymapHandle>()?
            .0
            .read(cx)
            .keymap()
            .resolve_keystroke(HotkeyWindow::Editor, keystroke, in_line_text, allow_numpad)
            .map(str::to_owned)
    }

    fn take_shortcut(
        &mut self,
        event: &KeystrokeEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if menu_is_open(window.window_handle().window_id(), cx) || menu_took_press(cx) {
            return false;
        }
        let keystroke = &event.keystroke;
        let line_text = self.input_for(self.active_role).read(cx);
        if line_text.focus_handle(cx).is_focused(window) {
            let popup_or_snippet =
                self.state.tag_list().open() || self.state.snippet_walk().active();
            if line_text.in_composition_guard()
                || popup_or_snippet && matches!(keystroke.key.as_str(), "tab" | "escape")
            {
                return false;
            }
            let ctrl_num_enter = event.numpad
                && keystroke.key == "enter"
                && keystroke.modifiers == Modifiers::control();
            let action = if ctrl_num_enter {
                Some("EDITBOX_COMMIT".to_owned())
            } else {
                self.shortcut_action(keystroke, true, cx)
                    .filter(|action| !action.starts_with("GLOBAL_"))
            };
            return action.is_some_and(|action| {
                self.state.snippet_walk_mut().end();
                self.run_shortcut(&action, window, cx)
            });
        }
        let field = self.focused_field;
        let Some(input) = self.field_input(field) else {
            return false;
        };
        let input = input.read(cx);
        if !input.focus_handle(cx).is_focused(window) || input.in_composition_guard() {
            return false;
        }
        match self.shortcut_action(keystroke, false, cx).as_deref() {
            Some("EDITBOX_COMMIT_GO_NEXT_LINE") => {
                self.commit_from_field(field.time_role().is_some(), cx);
            }
            Some("EDITBOX_COMMIT") => {
                self.apply_changes(cx);
            }
            _ => return false,
        }
        self.mirror_field_inputs(window, cx);
        true
    }

    fn handle_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !event.keystroke.is_modifier_key() {
            hikari_shell::note_manual_user_input(hikari_shell::ManualInputSurface::Editor, cx);
        }
        let ks = &event.keystroke;
        let m = ks.modifiers;
        #[cfg(target_os = "macos")]
        let is_quick_action_key = m.platform && !m.control && !m.shift && !m.alt && ks.key == "k";
        #[cfg(not(target_os = "macos"))]
        let is_quick_action_key = m.control && !m.platform && !m.shift && !m.alt && ks.key == "k";
        if is_quick_action_key
            && let Some(host) = QuickActionsHandle::when_on(cx)
            && self.shortcut_action(ks, true, cx).is_none()
        {
            let context = self.build_quick_action_context(cx);
            host.open(context, window, cx);
            cx.stop_propagation();
            return;
        }
        if self.controls_focus.is_focused(window) && self.control_key(event, window, cx) {
            cx.stop_propagation();
            return;
        }
        let handled = self
            .shortcut_action(&event.keystroke, true, cx)
            .is_some_and(|action| self.run_shortcut(&action, window, cx));
        if handled {
            cx.stop_propagation();
        }
    }

    fn run_shortcut(&mut self, action: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        match action {
            "EDITBOX_SPLIT_LINE" => {
                self.split_line(Some(window), cx);
                true
            }
            "EDITBOX_FIND_NEXT_UNTRANSLATED" => {
                self.find_next_untranslated(cx);
                true
            }
            "EDITBOX_SET_DOUBTFUL" => {
                self.toggle_unconfirmed_and_advance(cx);
                true
            }
            "EDITBOX_FIND_NEXT_DOUBTFUL" => {
                self.find_next_unconfirmed(cx);
                true
            }
            "EDITBOX_COMMIT" => {
                self.commit(false, cx);
                true
            }
            "EDITBOX_COMMIT_GO_NEXT_LINE" => {
                self.commit(true, cx);
                true
            }
            "EDITBOX_INSERT_BOLD" => {
                self.toggle_format_tag('b', Some(window), cx);
                true
            }
            "EDITBOX_INSERT_ITALIC" => {
                self.toggle_format_tag('i', Some(window), cx);
                true
            }
            "EDITBOX_CHANGE_UNDERLINE" => {
                self.toggle_format_tag('u', Some(window), cx);
                true
            }
            "EDITBOX_CHANGE_STRIKEOUT" => {
                self.toggle_format_tag('s', Some(window), cx);
                true
            }
            "EDITBOX_CHANGE_COLOR_PRIMARY" => {
                self.open_colour_dialog(1, cx);
                true
            }
            "EDITBOX_CHANGE_COLOR_SECONDARY" => {
                self.open_colour_dialog(2, cx);
                true
            }
            "EDITBOX_CHANGE_COLOR_OUTLINE" => {
                self.open_colour_dialog(3, cx);
                true
            }
            "EDITBOX_CHANGE_COLOR_SHADOW" => {
                self.open_colour_dialog(4, cx);
                true
            }
            "EDITBOX_REVERT_LINE" => {
                self.revert_line(cx);
                true
            }
            "EDITBOX_SHOW_AS_IT_WAS" => {
                let next = !self.state.show_as_it_was();
                self.set_show_as_it_was(next, cx);
                true
            }
            "EDITBOX_PASTE_ALL_TO_TRANSLATION" => {
                self.paste_all_to_translation(cx);
                true
            }
            "EDITBOX_TRIGGER_COMPLETION" => {
                self.trigger_completion(cx);
                true
            }
            "EDITBOX_TEXT_SIZE_INCREASE" => {
                self.step_text_size(1, cx);
                true
            }
            "EDITBOX_TEXT_SIZE_DECREASE" => {
                self.step_text_size(-1, cx);
                true
            }
            "EDITBOX_TEXT_SIZE_RESET" => {
                self.reset_text_size(cx);
                true
            }
            "EDITBOX_START_DIFFERENCE" | "EDITBOX_END_DIFFERENCE" => {
                self.insert_time_difference(action == "EDITBOX_END_DIFFERENCE", Some(window), cx);
                true
            }
            "EDITBOX_PLACE_NEXT_RUN" => {
                self.place_run_in_translation(0, Some(window), cx);
                true
            }
            other => {
                if let Some(num) = other.strip_prefix("EDITBOX_PLACE_RUN_")
                    && let Ok(n) = num.parse::<usize>()
                {
                    self.place_run_in_translation(n, Some(window), cx);
                    true
                } else if let Some(num) = other.strip_prefix("EDITBOX_TAG_BUTTON")
                    && let Ok(one_based) = num.parse::<usize>()
                    && one_based >= 1
                {
                    self.trigger_tag_button(one_based - 1, Some(window), cx);
                    true
                } else if cx
                    .try_global::<CommandRegistry>()
                    .is_some_and(|registry| registry.has_handler(other))
                {
                    let command = other.to_owned();
                    window.defer(cx, move |window, cx| {
                        let _ = CommandRegistry::dispatch_global(
                            &command,
                            &serde_json::Value::Null,
                            Some(window),
                            cx,
                        );
                    });
                    true
                } else {
                    false
                }
            }
        }
    }

    fn control_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let ks = &event.keystroke;
        let plain = !ks.modifiers.control && !ks.modifiers.alt && !ks.modifiers.platform;
        if plain
            && self.focused_field == EditorFocusField::Alignment
            && (ks.key != "tab" || self.alignment_popover.takes_keys())
        {
            return self.alignment_popover_key(&ks.key, window, cx);
        }
        match (self.focused_field, ks.key.as_str()) {
            (_, "tab") if plain => {
                self.move_tab(!ks.modifiers.shift, window, cx);
                true
            }
            (
                field @ (EditorFocusField::Comment
                | EditorFocusField::Forced
                | EditorFocusField::Sound),
                "space",
            ) if plain => {
                self.toggle_box(field, cx);
                true
            }
            (field @ (EditorFocusField::StyleChoice | EditorFocusField::Status), "space")
                if plain =>
            {
                self.open_list(field, cx);
                true
            }
            (field @ (EditorFocusField::StyleChoice | EditorFocusField::Status), "down")
                if ks.modifiers.alt && !ks.modifiers.control && !ks.modifiers.platform =>
            {
                self.open_list(field, cx);
                true
            }
            (
                field @ (EditorFocusField::StyleChoice | EditorFocusField::Status),
                "up" | "down" | "home" | "end",
            ) if plain => {
                let count = self.list_items(field).len();
                let current = self.list_current(field);
                let next = match (ks.key.as_str(), current) {
                    ("end", _) | ("up", None) => count.saturating_sub(1),
                    ("up", Some(i)) => i.saturating_sub(1),
                    ("down", Some(i)) => (i + 1).min(count.saturating_sub(1)),
                    _ => 0,
                };
                if count > 0 && Some(next) != current {
                    self.choose_from_list(field, next, cx);
                }
                true
            }
            (field @ (EditorFocusField::StyleChoice | EditorFocusField::Status), _)
                if plain && typed_letter(ks).is_some() =>
            {
                let next = next_starting_with(
                    self.list_items(field),
                    self.list_current(field),
                    typed_letter(ks).unwrap_or_default(),
                );
                if let Some(next) = next {
                    self.choose_from_list(field, next, cx);
                }
                true
            }
            (EditorFocusField::TagButton(index), "space") if plain => {
                self.trigger_tag_button(index, Some(window), cx);
                true
            }
            (EditorFocusField::MoreOptions, "space") if plain => {
                self.show_folded_menu(window, cx);
                true
            }
            (EditorFocusField::StyleEdit, "space") if plain => {
                self.request_edit_style(Some(window), cx);
                true
            }
            (_, "enter") if plain => true,
            _ => false,
        }
    }

    pub fn choose_style(&mut self, style: &str, cx: &mut Context<Self>) -> bool {
        let Some(session_entity) = self.active_session.clone() else {
            return false;
        };
        let state = &mut self.state;
        let ok = session_entity.update(cx, |doc, cx| {
            doc.update_session(cx, |session| state.choose_style(session, style))
        });
        cx.notify();
        ok
    }

    /// Dispatches `"style.edit"` for the active line's style without coupling to B6b Style Editor.
    pub fn request_edit_style(&self, window: Option<&mut Window>, cx: &mut Context<Self>) -> bool {
        if !self.state.has_line() {
            return false;
        }
        let args = json!({ "style": self.state.style() });
        CommandRegistry::dispatch_global("style.edit", &args, window, cx).is_ok()
    }

    pub fn set_time_field(
        &mut self,
        role: TimeFieldRole,
        text: &str,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(session_entity) = self.active_session.clone() else {
            return false;
        };
        let state = &mut self.state;
        let ok = session_entity.update(cx, |doc, cx| {
            doc.update_session(cx, |session| state.set_time(session, role, text))
        });
        cx.notify();
        ok
    }

    pub fn set_layer(&mut self, text: &str, cx: &mut Context<Self>) -> bool {
        let Some(session_entity) = self.active_session.clone() else {
            return false;
        };
        let state = &mut self.state;
        let ok = session_entity.update(cx, |doc, cx| {
            doc.update_session(cx, |session| state.set_layer(session, text))
        });
        cx.notify();
        ok
    }

    pub fn set_margin(&mut self, slot: MarginSlot, text: &str, cx: &mut Context<Self>) -> bool {
        let Some(session_entity) = self.active_session.clone() else {
            return false;
        };
        let state = &mut self.state;
        let ok = session_entity.update(cx, |doc, cx| {
            doc.update_session(cx, |session| state.set_margin(session, slot, text))
        });
        cx.notify();
        ok
    }

    pub fn set_actor(&mut self, actor: &str, cx: &mut Context<Self>) -> bool {
        let Some(session_entity) = self.active_session.clone() else {
            return false;
        };
        let state = &mut self.state;
        let ok = session_entity.update(cx, |doc, cx| {
            doc.update_session(cx, |session| state.set_actor(session, actor))
        });
        cx.notify();
        ok
    }

    /// Changes the pending edit's details, or writes them to every selected Line with `commit`.
    pub fn change_details(
        &mut self,
        change: DetailsChange,
        commit: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(session_entity) = self.active_session.clone() else {
            return false;
        };
        let state = &mut self.state;
        let ok = session_entity.update(cx, |doc, cx| {
            doc.update_session(cx, |session| {
                if commit {
                    state.choose_details(session, change)
                } else {
                    state.set_details(session, change)
                }
            })
        });
        self.sync_fields_from_state();
        cx.notify();
        ok
    }

    fn toggle_box(&mut self, field: EditorFocusField, cx: &mut Context<Self>) {
        let details = self.state.details();
        let change = match field {
            EditorFocusField::Forced => DetailsChange {
                forced: Some(!details.forced),
                ..DetailsChange::default()
            },
            EditorFocusField::Sound => DetailsChange {
                sound: Some(!details.sound),
                ..DetailsChange::default()
            },
            _ => {
                self.toggle_comment(cx);
                return;
            }
        };
        self.change_details(change, true, cx);
    }

    pub fn set_effect(&mut self, effect: &str, cx: &mut Context<Self>) -> bool {
        let Some(session_entity) = self.active_session.clone() else {
            return false;
        };
        let state = &mut self.state;
        let ok = session_entity.update(cx, |doc, cx| {
            doc.update_session(cx, |session| state.set_effect(session, effect))
        });
        self.sync_fields_from_state();
        cx.notify();
        ok
    }

    pub fn choose_actor(&mut self, actor: &str, cx: &mut Context<Self>) -> bool {
        let Some(session_entity) = self.active_session.clone() else {
            return false;
        };
        let state = &mut self.state;
        let ok = session_entity.update(cx, |doc, cx| {
            doc.update_session(cx, |session| state.choose_actor(session, actor))
        });
        self.sync_fields_from_state();
        cx.notify();
        ok
    }

    pub fn choose_effect(&mut self, effect: &str, cx: &mut Context<Self>) -> bool {
        let Some(session_entity) = self.active_session.clone() else {
            return false;
        };
        let state = &mut self.state;
        let ok = session_entity.update(cx, |doc, cx| {
            doc.update_session(cx, |session| state.choose_effect(session, effect))
        });
        self.sync_fields_from_state();
        cx.notify();
        ok
    }

    pub fn time_field(&self, role: TimeFieldRole) -> &MaskedTimeFieldState {
        &self.time_fields[role as usize]
    }

    pub fn time_field_mut(&mut self, role: TimeFieldRole) -> &mut MaskedTimeFieldState {
        &mut self.time_fields[role as usize]
    }

    pub fn number_field(&self, role: usize) -> &NumberFieldState {
        &self.number_fields[role.min(3)]
    }

    pub fn number_field_mut(&mut self, role: usize) -> &mut NumberFieldState {
        &mut self.number_fields[role.min(3)]
    }

    pub fn alignment_popover(&self) -> AlignmentPopoverState {
        self.alignment_popover
    }

    pub fn alignment_icon_role(&self) -> String {
        alignment_icon_role(self.state.alignment(), self.state.alignment_mixed())
    }

    pub fn alignment_tooltip(&self, cx: &App) -> String {
        alignment_tooltip(
            self.i18n.read(cx).runtime(),
            self.state.alignment(),
            self.state.alignment_mixed(),
        )
    }

    pub fn focused_field(&self) -> EditorFocusField {
        self.focused_field
    }

    pub fn focus_field(
        &mut self,
        field: EditorFocusField,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        let prev = self.focused_field;
        if prev != field {
            self.flush_field_on_blur(prev, cx);
        }
        self.focused_field = field;
        match field {
            EditorFocusField::LineText => {
                self.active_role = EditorTextRole::Original;
                if let Some(win) = window {
                    self.original_input.update(cx, |v, cx| v.focus(win, cx));
                }
            }
            EditorFocusField::TranslationText => {
                self.active_role = EditorTextRole::Translation;
                if let Some(win) = window {
                    self.translation_input.update(cx, |v, cx| v.focus(win, cx));
                }
            }
            EditorFocusField::Duration => {
                if let Some(entity) = self.active_session.as_ref() {
                    let dur = self.state.edited_duration_text(entity.read(cx).session());
                    self.time_fields[TimeFieldRole::Duration as usize].sync_from_value(
                        &dur,
                        self.state.time_form(),
                        self.state.time_ctrl_form(),
                        self.state.frames_shown(),
                    );
                }
                if let Some(win) = window {
                    self.time_inputs[TimeFieldRole::Duration as usize]
                        .update(cx, |v, cx| v.focus(win, cx));
                }
            }
            other => {
                if let Some(win) = window {
                    match self.field_input(other) {
                        Some(input) => input.update(cx, |v, cx| v.focus(win, cx)),
                        None => win.focus(&self.controls_focus, cx),
                    }
                }
            }
        }
        cx.notify();
    }

    fn pane_name(&self, cx: &App) -> SharedString {
        let workspace = cx.global::<WorkspaceHandle>().0.read(cx);
        let i18n = self.i18n.read(cx);
        let Some(doc) = workspace.active_in(self.settings_window) else {
            return SharedString::from(i18n.get("editor-line-editor-e316c392").into_owned());
        };
        let name = workspace
            .destination(doc)
            .and_then(|p| p.file_name())
            .and_then(|n| n.to_str())
            .map(str::to_owned)
            .unwrap_or_else(|| i18n.get("documents-untitled").into_owned());
        let mut args = hikari_i18n::FluentArgs::new();
        args.set("arg1", name);
        SharedString::from(i18n.runtime().format("editor-line-editor-fcf3625c", &args))
    }

    /// The edited field's selection as UTF-16 offsets into the shown text.
    pub fn edited_selection_utf16(&self, cx: &App) -> (usize, usize) {
        let range = self
            .input_for(self.active_role)
            .read(cx)
            .selected_range_utf16();
        (range.start, range.end)
    }

    pub fn edited_caret(&self, window: &Window, cx: &App) -> Option<EditedCaret> {
        if !self.state.has_line() {
            return None;
        }
        let workspace = cx.global::<WorkspaceHandle>().0.read(cx);
        let document = workspace.active_in(self.settings_window)?;
        if workspace.session_entity(document) != self.active_session {
            return None;
        }
        let text_focused = self.original_input.read(cx).is_focused(window)
            || self.translation_input.read(cx).is_focused(window);
        let translation_edited = self.original_shown()
            || (self.state.translation_mode()
                && self.active_role == EditorTextRole::Translation
                && text_focused);
        let (role, field) = if translation_edited {
            (EditorTextRole::Translation, EditorField::Translation)
        } else {
            (EditorTextRole::Original, EditorField::Text)
        };
        let input = self.input_for(role).read(cx);
        Some(EditedCaret {
            document,
            line: self.last_active_line?,
            field,
            raw_text: self.state.stored_text_after_lead(role).to_owned(),
            carried_lead_utf16: self.active_session.as_ref().map_or(0, |session| {
                self.state
                    .carried_lead_utf16(session.read(cx).session(), role)
            }),
            syllables: self.state.syllable_text(role).cloned(),
            tags_hidden: !self.show_tags(),
            offset_utf16: input.cursor_utf16(),
            window: self.host_window,
            bounds: input.caret_bounds(),
        })
    }

    pub(crate) fn settings_window(&self) -> WindowId {
        self.settings_window
    }

    fn line_text_role(&self, text: LineText) -> EditorTextRole {
        let on_translation = match text {
            LineText::Edited => true,
            LineText::OnVideo => !self.state.raw_text(EditorTextRole::Translation).is_empty(),
            LineText::Original => false,
        };
        if on_translation && self.state.translation_mode() {
            EditorTextRole::Translation
        } else {
            EditorTextRole::Original
        }
    }

    pub fn line_selection(&self, text: LineText, cx: &App) -> Option<LineSelection> {
        if !self.state.has_line() {
            return None;
        }
        let session = self.active_session.as_ref()?.read(cx).session();
        let role = self.line_text_role(text);
        let input = self.input_for(role).read(cx);
        let shown_utf16 = input.selected_range_utf16();
        Some(LineSelection {
            raw_utf16: self.state.raw_span(session, role, shown_utf16.clone()),
            shown_utf16,
            shown_text: input.selected_text().to_owned(),
        })
    }

    pub fn select_in_line(&mut self, text: LineText, span: LineSpan, cx: &mut Context<Self>) {
        if !self.state.has_line() {
            return;
        }
        let Some(session) = self.active_session.clone() else {
            return;
        };
        let role = self.line_text_role(text);
        let shown = match span {
            LineSpan::Raw(raw) => self.state.shown_span(session.read(cx).session(), role, raw),
            LineSpan::Shown(shown) => shown,
        };
        self.input_for(role).update(cx, |input, cx| {
            input.select_utf16(shown.start, shown.end, None, cx);
        });
    }

    pub fn field_aria_label(&self, field: EditorFocusField, cx: &App) -> Option<SharedString> {
        let input = match field {
            EditorFocusField::LineText => self.original_input.clone(),
            EditorFocusField::TranslationText => self.translation_input.clone(),
            other => self.field_input(other)?,
        };
        Some(input.read(cx).aria_label().clone())
    }

    fn field_input(&self, field: EditorFocusField) -> Option<Entity<AssTextInput>> {
        Some(match field {
            EditorFocusField::Start => self.time_inputs[TimeFieldRole::Start as usize].clone(),
            EditorFocusField::End => self.time_inputs[TimeFieldRole::End as usize].clone(),
            EditorFocusField::Duration => {
                self.time_inputs[TimeFieldRole::Duration as usize].clone()
            }
            EditorFocusField::Layer => self.number_inputs[0].clone(),
            EditorFocusField::MarginLeft => self.number_inputs[1].clone(),
            EditorFocusField::MarginRight => self.number_inputs[2].clone(),
            EditorFocusField::MarginVertical => self.number_inputs[3].clone(),
            EditorFocusField::Actor => self.actor_input.clone(),
            EditorFocusField::Effect => self.effect_input.clone(),
            EditorFocusField::Speaker => self.speaker_input.clone(),
            _ => return None,
        })
    }

    fn field_enabled(&self, field: EditorFocusField) -> bool {
        match field {
            EditorFocusField::Speaker
            | EditorFocusField::Status
            | EditorFocusField::Forced
            | EditorFocusField::Sound => self.state.details_editable(),
            _ => self.state.editable() && self.state.ass_fields(),
        }
    }

    fn mirror_field_inputs(&mut self, window: &Window, cx: &mut Context<Self>) {
        let soft = self.state.options().soft_line_break;
        let rows = self.least_text_rows();
        for input in [&self.original_input, &self.translation_input] {
            input.update(cx, |input, _| {
                input.set_line_break(soft);
                input.set_least_rows(rows);
            });
        }
        let editable = self.state.editable() && self.state.has_line();
        let ass = editable && self.state.ass_fields();
        for role in [
            TimeFieldRole::Duration,
            TimeFieldRole::Start,
            TimeFieldRole::End,
        ] {
            let field = &self.time_fields[role as usize];
            let (text, anchor, caret) = (field.text.clone(), field.sel_start, field.sel_end);
            let enabled = editable && (role == TimeFieldRole::Start || self.state.has_end());
            self.time_inputs[role as usize].update(cx, |input, cx| {
                input.set_read_only(!enabled, cx);
                if input.content() != text {
                    input.set_text_and_selection(&text, anchor, caret, Some(window), cx);
                }
            });
        }
        for n in 0..4 {
            let text = self.number_fields[n].text.clone();
            self.number_inputs[n].update(cx, |input, cx| {
                input.set_read_only(!ass, cx);
                if input.content() != text {
                    let end = text.encode_utf16().count();
                    input.set_text_and_selection(&text, end, end, Some(window), cx);
                }
            });
        }
        let details = self.state.details_editable();
        for (input, text, enabled) in [
            (&self.actor_input, &self.actor_edit_text, ass),
            (&self.effect_input, &self.effect_edit_text, ass),
            (&self.speaker_input, &self.speaker_edit_text, details),
        ] {
            input.update(cx, |input, cx| {
                input.set_read_only(!enabled, cx);
                if input.content() != text {
                    let end = text.encode_utf16().count();
                    input.set_text_and_selection(text, end, end, Some(window), cx);
                }
            });
        }
        self.show_actor_as_speaker(cx);
    }

    fn refresh_input_aria_labels(&self, cx: &mut Context<Self>) {
        let label =
            |key: &str, cx: &App| SharedString::from(self.i18n.read(cx).get(key).into_owned());
        let updates = [
            (&self.original_input, label("editor-line-text", cx)),
            (&self.translation_input, label("editor-translated-text", cx)),
            (&self.time_inputs[0], label("editor-duration", cx)),
            (&self.time_inputs[1], label("editor-start", cx)),
            (&self.time_inputs[2], label("editor-end", cx)),
            (&self.number_inputs[0], label("editor-layer", cx)),
            (&self.number_inputs[1], label("editor-left-margin", cx)),
            (&self.number_inputs[2], label("editor-right-margin", cx)),
            (&self.number_inputs[3], label("editor-vertical-margin", cx)),
            (&self.actor_input, label("editor-actor", cx)),
            (&self.effect_input, label("editor-effect", cx)),
        ];
        for (input, text) in updates {
            input.update(cx, |input, cx| input.set_aria_label(text, cx));
        }
        self.show_actor_as_speaker(cx);
    }

    /// While no speaker is named, the box shows and reads out the Actor instead.
    fn show_actor_as_speaker(&self, cx: &mut Context<Self>) {
        let actor = SharedString::from(self.state.actor().to_owned());
        let i18n = self.i18n.read(cx);
        let label = if self.speaker_edit_text.is_empty() && !actor.is_empty() {
            let args = hikari_i18n::FluentArgs::from_iter([("actor", actor.to_string())]);
            i18n.format("editor-speaker-is-the-actor", &args)
        } else {
            i18n.get("grid-speaker").into_owned()
        };
        self.speaker_input.update(cx, |input, cx| {
            input.set_placeholder(actor, cx);
            input.set_aria_label(label, cx);
        });
    }

    fn handle_field_event(
        &mut self,
        field: EditorFocusField,
        event: &AssTextInputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            AssTextInputEvent::Masked(key) => {
                let Some(role) = field.time_role() else {
                    return;
                };
                let (anchor, caret) = self.time_inputs[role as usize]
                    .read(cx)
                    .anchor_and_caret_utf16();
                self.time_fields[role as usize].select(anchor, caret);
                match key {
                    MaskedKey::Type(text) => {
                        self.type_into_time_field(role, text, cx);
                    }
                    MaskedKey::Backspace => {
                        self.backspace_time_field(role, false, cx);
                    }
                    MaskedKey::Delete => {
                        self.delete_in_time_field(role, cx);
                    }
                    MaskedKey::Paste(text) => {
                        self.paste_into_time_field(role, text, cx);
                    }
                    MaskedKey::Copy | MaskedKey::Cut => {
                        let copied = self.time_fields[role as usize].copy_key();
                        if !copied.is_empty() {
                            if *key == MaskedKey::Cut {
                                self.delete_in_time_field(role, cx);
                            }
                            cx.write_to_clipboard(gpui::ClipboardItem::new_string(copied));
                        }
                    }
                }
                let state = &self.time_fields[role as usize];
                let (text, start, end) = (state.text.clone(), state.sel_start, state.sel_end);
                self.time_inputs[role as usize].update(cx, |input, cx| {
                    input.set_text_and_selection(&text, start, end, Some(window), cx);
                });
                self.mirror_field_inputs(window, cx);
                cx.notify();
            }
            AssTextInputEvent::Changed { text, typed, .. } => {
                match field {
                    EditorFocusField::Layer => self.number_fields[0].set_text(text.clone()),
                    EditorFocusField::MarginLeft => self.number_fields[1].set_text(text.clone()),
                    EditorFocusField::MarginRight => self.number_fields[2].set_text(text.clone()),
                    EditorFocusField::MarginVertical => {
                        self.number_fields[3].set_text(text.clone())
                    }
                    EditorFocusField::Actor
                    | EditorFocusField::Effect
                    | EditorFocusField::Speaker => {
                        self.close_dropdown();
                        let rest = typed
                            .then(|| completion(self.list_items(field), text))
                            .flatten();
                        let name = rest.map(|rest| format!("{text}{rest}"));
                        if let Some(name) = &name
                            && let Some(input) = self.field_input(field)
                        {
                            input.update(cx, |input, cx| input.show_completion(name, window, cx));
                        }
                        let text = name.as_ref().unwrap_or(text);
                        match field {
                            EditorFocusField::Actor => self.set_actor_edit_text(text, cx),
                            EditorFocusField::Effect => self.set_effect_edit_text(text, cx),
                            _ => self.change_details(DetailsChange::speaker(text), false, cx),
                        };
                    }
                    _ => {}
                }
                cx.notify();
            }
            AssTextInputEvent::TabStop { reverse } => {
                self.focused_field = field;
                self.move_tab(!*reverse, window, cx);
            }
            AssTextInputEvent::NavigatePopup { delta } => {
                let (list, current) = match field {
                    EditorFocusField::Actor => {
                        (self.state.actors().to_vec(), self.state.actor().to_owned())
                    }
                    EditorFocusField::Effect => (
                        self.state.effects().to_vec(),
                        self.state.effect().to_owned(),
                    ),
                    EditorFocusField::Speaker => (
                        self.state.speakers().to_vec(),
                        self.speaker_edit_text.clone(),
                    ),
                    _ => return,
                };
                if list.is_empty() {
                    return;
                }
                let next = match list.iter().position(|v| *v == current) {
                    Some(i) => (i as isize + delta).clamp(0, list.len() as isize - 1) as usize,
                    None if *delta > 0 => 0,
                    None => list.len() - 1,
                };
                self.choose_from_list(field, next, cx);
                self.mirror_field_inputs(window, cx);
            }
            AssTextInputEvent::ContextMenuRequested { from_keyboard, .. } => {
                self.focused_field = field;
                let is_dragged = !matches!(
                    field,
                    EditorFocusField::Actor | EditorFocusField::Effect | EditorFocusField::Speaker
                );
                let caret = self
                    .field_input(field)
                    .and_then(|input| input.read(cx).caret_bounds());
                if let Some(caret) = caret.filter(|_| *from_keyboard) {
                    self.show_field_menu(field, caret.bottom_left(), window, cx);
                } else if !is_dragged {
                    self.show_field_menu(field, window.mouse_position(), window, cx);
                }
            }
            _ => {}
        }
    }

    fn close_dropdown(&mut self) {
        self.open_dropdown = None;
    }

    fn open_list(&mut self, field: EditorFocusField, cx: &mut Context<Self>) {
        if self.open_dropdown == Some(field) {
            self.close_dropdown();
        } else if self.field_enabled(field) && !self.list_items(field).is_empty() {
            self.open_dropdown = Some(field);
        }
        cx.notify();
    }

    pub(crate) fn list_items(&self, field: EditorFocusField) -> &[String] {
        match field {
            EditorFocusField::StyleChoice => self.state.style_names(),
            EditorFocusField::Actor => self.state.actors(),
            EditorFocusField::Effect => self.state.effects(),
            EditorFocusField::Speaker => self.state.speakers(),
            EditorFocusField::Status => &self.status_names,
            _ => &[],
        }
    }

    pub(crate) fn list_current(&self, field: EditorFocusField) -> Option<usize> {
        match field {
            EditorFocusField::StyleChoice => self.state.style_index(),
            EditorFocusField::Actor => {
                let actor = self.state.actor();
                self.state.actors().iter().position(|a| a == actor)
            }
            EditorFocusField::Effect => {
                let effect = self.state.effect();
                self.state.effects().iter().position(|e| e == effect)
            }
            EditorFocusField::Speaker => {
                let speaker = &self.speaker_edit_text;
                self.state.speakers().iter().position(|s| s == speaker)
            }
            EditorFocusField::Status => {
                let status = self.state.details().status;
                STATUS_CHOICES.iter().position(|choice| *choice == status)
            }
            _ => None,
        }
    }

    pub(crate) fn choose_from_list(
        &mut self,
        field: EditorFocusField,
        index: usize,
        cx: &mut Context<Self>,
    ) {
        let Some(value) = self.list_items(field).get(index).cloned() else {
            return;
        };
        let _ = match field {
            EditorFocusField::StyleChoice => self.choose_style(&value, cx),
            EditorFocusField::Actor => self.choose_actor(&value, cx),
            EditorFocusField::Speaker => {
                self.change_details(DetailsChange::speaker(&value), true, cx)
            }
            EditorFocusField::Status => {
                let change = DetailsChange {
                    status: STATUS_CHOICES.get(index).copied(),
                    ..DetailsChange::default()
                };
                self.change_details(change, true, cx)
            }
            _ => self.choose_effect(&value, cx),
        };
        cx.notify();
    }

    pub fn blur_editor_fields(&mut self, cx: &mut Context<Self>) {
        let prev = self.focused_field;
        self.flush_field_on_blur(prev, cx);
        cx.notify();
    }

    fn flush_field_on_blur(&mut self, field: EditorFocusField, cx: &mut Context<Self>) {
        if let Some(role) = field.time_role() {
            let needs = self.time_fields[role as usize].needs_apply();
            if needs {
                let text = self.time_fields[role as usize].text.clone();
                self.time_fields[role as usize].clear_modified();
                self.set_time_field(role, &text, cx);
                self.sync_fields_from_state();
            }
        } else {
            let num_role = match field {
                EditorFocusField::Layer => Some(0),
                EditorFocusField::MarginLeft => Some(1),
                EditorFocusField::MarginRight => Some(2),
                EditorFocusField::MarginVertical => Some(3),
                _ => None,
            };
            if let Some(nr) = num_role
                && self.number_fields[nr].needs_apply()
            {
                let text = self.number_fields[nr].text.clone();
                self.number_fields[nr].clear_modified();
                self.apply_number_role(nr, &text, cx);
            }
        }
    }

    fn apply_number_role(&mut self, role: usize, text: &str, cx: &mut Context<Self>) -> bool {
        let ok = match role {
            0 => self.set_layer(text, cx),
            1 => self.set_margin(MarginSlot::Left, text, cx),
            2 => self.set_margin(MarginSlot::Right, text, cx),
            3 => self.set_margin(MarginSlot::Vertical, text, cx),
            _ => false,
        };
        self.sync_fields_from_state();
        ok
    }

    pub fn type_into_time_field(
        &mut self,
        role: TimeFieldRole,
        keys: &str,
        cx: &mut Context<Self>,
    ) -> bool {
        let field = match role {
            TimeFieldRole::Start => EditorFocusField::Start,
            TimeFieldRole::End => EditorFocusField::End,
            TimeFieldRole::Duration => EditorFocusField::Duration,
        };
        if self.focused_field != field {
            self.focus_field(field, None, cx);
        }
        let changed = self.time_fields[role as usize].type_str(keys);
        if changed {
            self.notify_time_typed(role, cx);
        }
        cx.notify();
        changed
    }

    pub fn backspace_time_field(
        &mut self,
        role: TimeFieldRole,
        ctrl: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let changed = self.time_fields[role as usize].backspace(ctrl);
        if changed {
            self.notify_time_typed(role, cx);
        }
        cx.notify();
        changed
    }

    pub fn delete_in_time_field(&mut self, role: TimeFieldRole, cx: &mut Context<Self>) -> bool {
        let changed = self.time_fields[role as usize].delete_key();
        if changed {
            self.notify_time_typed(role, cx);
        }
        cx.notify();
        changed
    }

    pub fn paste_into_time_field(
        &mut self,
        role: TimeFieldRole,
        pasted: &str,
        cx: &mut Context<Self>,
    ) -> bool {
        let changed = self.time_fields[role as usize].paste(pasted);
        if changed {
            self.notify_time_typed(role, cx);
        }
        cx.notify();
        changed
    }

    pub fn reject_unmasked_time_edit(&mut self, role: TimeFieldRole, cx: &mut Context<Self>) {
        self.time_fields[role as usize].reject_unmasked_edit();
        cx.notify();
    }

    fn notify_time_typed(&mut self, role: TimeFieldRole, cx: &mut Context<Self>) {
        let text = self.time_fields[role as usize].text.clone();
        if !self.state.options().live_editing {
            return;
        }
        let Some(session_entity) = self.active_session.clone() else {
            return;
        };
        let state = &mut self.state;
        let ok = session_entity.update(cx, |doc, cx| {
            doc.update_session(cx, |session| state.time_typed(session, role, &text))
        });
        if ok {
            self.sync_other_time_fields_from_state(role);
        }
    }

    pub fn wheel_time_field(
        &mut self,
        role: TimeFieldRole,
        column: usize,
        notches: i32,
        cx: &mut Context<Self>,
    ) -> bool {
        let focused_time = self.focused_field.time_role();
        if focused_time == Some(TimeFieldRole::Duration) && role == TimeFieldRole::End {
            return false;
        }
        let Some(next) = self.time_fields[role as usize].wheel(column, notches) else {
            return false;
        };
        if focused_time == Some(role) {
            self.time_fields[role as usize].modified = true;
            self.notify_time_typed(role, cx);
            cx.notify();
            return true;
        }
        let Some(session_entity) = self.active_session.clone() else {
            return false;
        };
        let state = &mut self.state;
        session_entity.update(cx, |doc, cx| {
            doc.update_session(cx, |session| {
                state.time_stepped(session, role, next, focused_time);
            });
        });
        self.sync_fields_from_state();
        cx.notify();
        true
    }

    pub fn right_press_time_field(
        &mut self,
        role: TimeFieldRole,
        column: usize,
        x: i32,
        y: i32,
        cx: &mut Context<Self>,
    ) {
        let field = match role {
            TimeFieldRole::Start => EditorFocusField::Start,
            TimeFieldRole::End => EditorFocusField::End,
            TimeFieldRole::Duration => EditorFocusField::Duration,
        };
        self.focus_field(field, None, cx);
        self.time_fields[role as usize].right_press(column, x, y);
        cx.notify();
    }

    pub fn right_move_time_field(
        &mut self,
        role: TimeFieldRole,
        x: i32,
        y: i32,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(_) = self.time_fields[role as usize].right_move(x, y) else {
            return false;
        };
        self.notify_time_typed(role, cx);
        cx.notify();
        true
    }

    pub fn right_release_time_field(
        &mut self,
        role: TimeFieldRole,
        cx: &mut Context<Self>,
    ) -> bool {
        let open_menu = self.time_fields[role as usize].right_release();
        cx.notify();
        open_menu
    }

    pub fn type_into_number_field(
        &mut self,
        role: usize,
        text: &str,
        cx: &mut Context<Self>,
    ) -> bool {
        let field = match role {
            0 => EditorFocusField::Layer,
            1 => EditorFocusField::MarginLeft,
            2 => EditorFocusField::MarginRight,
            3 => EditorFocusField::MarginVertical,
            _ => return false,
        };
        self.focus_field(field, None, cx);
        self.number_fields[role].set_text(text);
        let ok = self.apply_number_role(role, text, cx);
        self.number_fields[role].modified = false;
        cx.notify();
        ok
    }

    pub fn wheel_number_field(
        &mut self,
        role: usize,
        notches: i32,
        cx: &mut Context<Self>,
    ) -> bool {
        if role >= 4 || !self.state.ass_fields() {
            return false;
        }
        let Some(next) = self.number_fields[role].wheel(notches) else {
            return false;
        };
        let focused_match = matches!(
            (self.focused_field, role),
            (EditorFocusField::Layer, 0)
                | (EditorFocusField::MarginLeft, 1)
                | (EditorFocusField::MarginRight, 2)
                | (EditorFocusField::MarginVertical, 3)
        );
        if focused_match {
            self.number_fields[role].modified = true;
            cx.notify();
            return true;
        }
        self.state.number_stepped(role, next);
        self.sync_fields_from_state();
        cx.notify();
        true
    }

    pub fn right_press_number_field(
        &mut self,
        role: usize,
        x: i32,
        y: i32,
        cx: &mut Context<Self>,
    ) {
        let field = match role {
            0 => EditorFocusField::Layer,
            1 => EditorFocusField::MarginLeft,
            2 => EditorFocusField::MarginRight,
            3 => EditorFocusField::MarginVertical,
            _ => return,
        };
        self.focus_field(field, None, cx);
        self.number_fields[role].right_press(x, y);
        cx.notify();
    }

    pub fn right_move_number_field(
        &mut self,
        role: usize,
        x: i32,
        y: i32,
        cx: &mut Context<Self>,
    ) -> bool {
        if role >= 4 {
            return false;
        }
        let changed = self.number_fields[role].right_move(x, y).is_some();
        cx.notify();
        changed
    }

    pub fn right_release_number_field(&mut self, role: usize, cx: &mut Context<Self>) -> bool {
        if role >= 4 {
            return false;
        }
        let open_menu = self.number_fields[role].right_release();
        cx.notify();
        open_menu
    }

    fn dragged_field(&self) -> Option<DraggedField> {
        let time = self.time_fields.iter().find(|field| field.is_dragging());
        let number = || self.number_fields.iter().find(|field| field.is_dragging());
        time.map(|field| DraggedField::Time(field.role))
            .or_else(|| number().map(|field| DraggedField::Number(field.role)))
    }

    fn drag_field_to(
        &mut self,
        field: DraggedField,
        x: i32,
        y: i32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match field {
            DraggedField::Time(role) => self.right_move_time_field(role, x, y, cx),
            DraggedField::Number(n) => self.right_move_number_field(n, x, y, cx),
        };
        self.mirror_field_inputs(window, cx);
    }

    fn cancel_field_drag(&mut self, field: DraggedField) {
        match field {
            DraggedField::Time(role) => self.time_fields[role as usize].right_release(),
            DraggedField::Number(n) => self.number_fields[n].right_release(),
        };
    }

    fn release_field(
        &mut self,
        dragged: DraggedField,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let opens_menu = match dragged {
            DraggedField::Time(role) => self.right_release_time_field(role, cx),
            DraggedField::Number(n) => self.right_release_number_field(n, cx),
        };
        if opens_menu {
            self.mirror_field_inputs(window, cx);
            self.show_field_menu(self.focused_field, at, window, cx);
        }
    }

    pub(crate) fn open_field_context_menu(
        &mut self,
        field: EditorFocusField,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(input) = self.field_input(field) else {
            return false;
        };
        let caps = input.read(cx).menu_capabilities(cx);
        self.context_menu = EditorContextMenuState {
            open: true,
            role: self.active_role,
            field: Some(field),
            text_rows: build_text_menu_rows(self.i18n.read(cx), caps),
            ..EditorContextMenuState::default()
        };
        cx.notify();
        true
    }

    pub fn commit_from_field(&mut self, from_time_field: bool, cx: &mut Context<Self>) -> bool {
        let cur = self.focused_field;
        self.flush_field_on_blur(cur, cx);
        let Some(session_entity) = self.active_session.clone() else {
            return false;
        };
        self.state.clear_typing_steps();
        let state = &mut self.state;
        let ok = session_entity.update(cx, |doc, cx| {
            doc.update_session(cx, |session| {
                state.commit_from_field(session, from_time_field)
            })
        });
        self.sync_inputs(cx);
        cx.notify();
        ok
    }

    pub fn apply_changes(&mut self, cx: &mut Context<Self>) -> bool {
        let cur = self.focused_field;
        self.flush_field_on_blur(cur, cx);
        let Some(session_entity) = self.active_session.clone() else {
            return false;
        };
        self.state.clear_typing_steps();
        let state = &mut self.state;
        let ok = session_entity.update(cx, |doc, cx| {
            doc.update_session(cx, |session| state.apply_changes(session))
        });
        self.sync_inputs(cx);
        cx.notify();
        ok
    }

    pub fn next_line(&mut self, forward: bool, cx: &mut Context<Self>) -> bool {
        let Some(session_entity) = self.active_session.clone() else {
            return false;
        };
        let state = &mut self.state;
        let ok = session_entity.update(cx, |doc, cx| {
            doc.update_session(cx, |session| state.next_line(session, forward))
        });
        self.sync_inputs(cx);
        cx.notify();
        ok
    }

    pub fn actor_edit_text(&self) -> &str {
        &self.actor_edit_text
    }

    pub fn effect_edit_text(&self) -> &str {
        &self.effect_edit_text
    }

    pub fn set_actor_edit_text(&mut self, text: &str, cx: &mut Context<Self>) -> bool {
        let ok = self.set_actor(text, cx);
        self.actor_edit_text = self.state.actor().to_owned();
        ok
    }

    pub fn set_effect_edit_text(&mut self, text: &str, cx: &mut Context<Self>) -> bool {
        let ok = self.set_effect(text, cx);
        self.effect_edit_text = self.state.effect().to_owned();
        ok
    }

    pub fn click_combo_arrow(&mut self, field: EditorFocusField, cx: &mut Context<Self>) {
        match field {
            EditorFocusField::Actor => {
                self.actor_dropdown_open = !self.actor_dropdown_open;
                self.focused_field = EditorFocusField::Actor;
            }
            EditorFocusField::Effect => {
                self.effect_dropdown_open = !self.effect_dropdown_open;
                self.focused_field = EditorFocusField::Effect;
            }
            _ => {}
        }
        cx.notify();
    }

    pub fn combo_dropdown_open(&self, field: EditorFocusField) -> bool {
        match field {
            EditorFocusField::Actor => self.actor_dropdown_open,
            EditorFocusField::Effect => self.effect_dropdown_open,
            _ => false,
        }
    }

    pub fn open_alignment_popover(&mut self, by_hover: bool, cx: &mut Context<Self>) {
        if !self.state.has_line() || !self.state.ass_fields() {
            return;
        }
        self.alignment_popover.open_for(
            self.state.alignment(),
            self.state.alignment_mixed(),
            by_hover,
        );
        cx.notify();
    }

    pub fn close_alignment_popover(&mut self, cx: &mut Context<Self>) {
        self.alignment_popover.close();
        cx.notify();
    }

    pub fn leave_alignment_hover(&mut self, cx: &mut Context<Self>) {
        if self.alignment_popover.open && self.alignment_popover.opened_by_hover {
            self.alignment_popover.close();
            cx.notify();
        }
    }

    pub fn click_alignment_cell(
        &mut self,
        alignment: i32,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) -> bool {
        self.alignment_popover.close();
        let ok = self.choose_alignment(alignment, cx);
        let text = match self.line_text_role(LineText::OnVideo) {
            EditorTextRole::Original => EditorFocusField::LineText,
            EditorTextRole::Translation => EditorFocusField::TranslationText,
        };
        self.focus_field(text, window, cx);
        ok
    }

    fn alignment_popover_key(
        &mut self,
        key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let key = key.strip_prefix("numpad").unwrap_or(key);
        let popover = &mut self.alignment_popover;
        let keyed = popover.takes_keys();
        match key {
            "enter" | "space" if !keyed => self.open_alignment_popover(false, cx),
            _ if !keyed => return false,
            "escape" => popover.close(),
            "enter" | "space" => {
                let highlighted = popover.highlighted;
                self.click_alignment_cell(highlighted, Some(window), cx);
            }
            "left" => popover.move_highlight(-1, 0),
            "right" => popover.move_highlight(1, 0),
            "up" => popover.move_highlight(0, -1),
            "down" => popover.move_highlight(0, 1),
            _ => {
                if let Ok(alignment @ 1..=9) = key.parse::<i32>() {
                    self.click_alignment_cell(alignment, Some(window), cx);
                }
            }
        }
        cx.notify();
        true
    }

    fn is_tabbed_to(&self, field: EditorFocusField, window: &Window, cx: &App) -> bool {
        self.focused_field == field && tab_focused(&self.controls_focus, window, cx)
    }

    /// Whether the extra Speaker/Status/Forced/Sound details row is shown in the inspector.
    pub fn shows_details_row(&self) -> bool {
        self.state.keeps_details()
            && (self.state.translation_mode()
                || self.state.has_details_metadata()
                || !self.speaker_edit_text.is_empty()
                || matches!(
                    self.focused_field,
                    EditorFocusField::Speaker
                        | EditorFocusField::Status
                        | EditorFocusField::Forced
                        | EditorFocusField::Sound
                ))
    }

    fn tab_order(&self) -> Vec<EditorFocusField> {
        let [_, _, alignment_folded, tag_buttons_folded] = self.folded_groups;
        let editable = self.state.editable() && self.state.has_line();
        let mut order = Vec::new();
        if editable && self.state.ass_fields() && !alignment_folded {
            order.push(EditorFocusField::Alignment);
        }
        if editable && !tag_buttons_folded {
            order.extend((0..self.tag_buttons.count()).map(EditorFocusField::TagButton));
        }
        if self.folded_groups.contains(&true) {
            order.push(EditorFocusField::MoreOptions);
        }
        order.extend(editor_tab_order(
            self.state.translation_mode(),
            self.original_shown(),
            self.state.ass_fields(),
            self.state.has_end(),
            self.shows_details_row(),
        ));
        order
    }

    fn move_tab(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let current = self.focused_field;
        let order = self.tab_order();
        let at = order.iter().position(|&field| field == current);
        let within = match (current, at) {
            (EditorFocusField::LineText, None) if forward => {
                Some(EditorFocusField::TranslationText)
            }
            (EditorFocusField::TranslationText, _) if !forward && self.original_shown() => {
                Some(EditorFocusField::LineText)
            }
            (_, Some(at)) if forward => order.get(at + 1).copied(),
            (_, Some(at)) => at.checked_sub(1).map(|at| order[at]),
            (_, None) => None,
        };
        if let Some(field) = within {
            self.focus_field(field, Some(window), cx);
        } else if !self.tab_out(forward, window, cx) {
            let far_end = if forward { order.first() } else { order.last() };
            if let Some(&field) = far_end {
                self.focus_field(field, Some(window), cx);
            }
        }
        mark_focused_as_tab(window, cx);
    }

    fn tab_out(&self, forward: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let own = self.own_tab_stops(cx);
        for _ in 0..=own.len() {
            if forward {
                window.focus_next(cx);
            } else {
                window.focus_prev(cx);
            }
            if window
                .focused(cx)
                .is_some_and(|focused| !own.contains(&focused))
            {
                return true;
            }
        }
        false
    }

    fn own_tab_stops(&self, cx: &App) -> Vec<FocusHandle> {
        let texts = [
            &self.original_input,
            &self.translation_input,
            &self.actor_input,
            &self.effect_input,
            &self.speaker_input,
        ];
        let inputs = texts
            .into_iter()
            .chain(&self.time_inputs)
            .chain(&self.number_inputs);
        inputs
            .map(|input| input.read(cx).focus_handle_ref().clone())
            .chain([self.tab_entry.clone(), self.controls_focus.clone()])
            .collect()
    }

    pub fn set_panel_size(&mut self, width: f32, height: f32, cx: &mut Context<Self>) {
        let min_w = self.inspector_layout().minimum_panel_width();
        self.panel_width = width.max(min_w);
        let min_h = self.minimum_panel_height();
        self.panel_height = height.max(min_h);
        cx.notify();
    }

    pub fn panel_size(&self) -> (f32, f32) {
        (self.panel_width, self.panel_height)
    }

    pub fn inspector_layout(&self) -> InspectorLayout {
        self.inspector_layout_at(self.panel_width)
    }

    fn inspector_layout_at(&self, panel_width: f32) -> InspectorLayout {
        let width = (panel_width - INSPECTOR_CHROME_X).max(0.0);
        let details = self.shows_details_row();
        InspectorLayout::compute_with(width, self.inspector_heights, details, |slot| {
            self.slot_minimums
                .iter()
                .find(|(measured, _)| *measured == slot)
                .map_or_else(|| slot.smallest_width(), |(_, width)| *width)
        })
    }

    pub fn minimum_panel_height(&self) -> f32 {
        let layout = self.inspector_layout();
        layout.minimum_panel_height(self.state.translation_mode(), 48.0)
    }

    pub fn field_is_warning(&self, field: EditorFocusField) -> bool {
        match field {
            EditorFocusField::Start => {
                self.state.start_warning()
                    || self.state.time_modified(TimeFieldRole::Start)
                    || self.time_fields[TimeFieldRole::Start as usize].modified
            }
            EditorFocusField::End => {
                self.state.end_warning()
                    || self.state.time_modified(TimeFieldRole::End)
                    || self.time_fields[TimeFieldRole::End as usize].modified
            }
            EditorFocusField::Duration => {
                self.state.duration_warning()
                    || self.state.time_modified(TimeFieldRole::Duration)
                    || self.time_fields[TimeFieldRole::Duration as usize].modified
            }
            EditorFocusField::Layer => {
                self.state.number_modified(0) || self.number_fields[0].modified
            }
            EditorFocusField::MarginLeft => {
                self.state.number_modified(1) || self.number_fields[1].modified
            }
            EditorFocusField::MarginRight => {
                self.state.number_modified(2) || self.number_fields[2].modified
            }
            EditorFocusField::MarginVertical => {
                self.state.number_modified(3) || self.number_fields[3].modified
            }
            _ => false,
        }
    }

    pub fn field_pending(&self, field: EditorFocusField) -> bool {
        match field {
            EditorFocusField::Start => {
                self.state.time_modified(TimeFieldRole::Start)
                    || self.time_fields[TimeFieldRole::Start as usize].modified
            }
            EditorFocusField::End => {
                self.state.time_modified(TimeFieldRole::End)
                    || self.time_fields[TimeFieldRole::End as usize].modified
            }
            EditorFocusField::Duration => {
                self.state.time_modified(TimeFieldRole::Duration)
                    || self.time_fields[TimeFieldRole::Duration as usize].modified
            }
            EditorFocusField::Layer => {
                self.state.number_modified(0) || self.number_fields[0].modified
            }
            EditorFocusField::MarginLeft => {
                self.state.number_modified(1) || self.number_fields[1].modified
            }
            EditorFocusField::MarginRight => {
                self.state.number_modified(2) || self.number_fields[2].modified
            }
            EditorFocusField::MarginVertical => {
                self.state.number_modified(3) || self.number_fields[3].modified
            }
            _ => false,
        }
    }

    pub fn margin_hint(&self, slot: MarginSlot) -> &str {
        self.state.style_margin_hint(slot)
    }

    pub fn margin_hint_visible(&self, slot: MarginSlot) -> bool {
        let (field, idx) = match slot {
            MarginSlot::Left => (EditorFocusField::MarginLeft, 1),
            MarginSlot::Right => (EditorFocusField::MarginRight, 2),
            MarginSlot::Vertical => (EditorFocusField::MarginVertical, 3),
        };
        let hint = self.state.style_margin_hint(slot);
        !hint.is_empty() && self.number_fields[idx].text == "0" && !self.field_pending(field)
    }

    pub fn field_a11y_description(&self, field: EditorFocusField, cx: &App) -> String {
        let i18n = self.i18n.read(cx).runtime();
        if self.field_pending(field) {
            return pending_field_text(i18n);
        }
        let slot = match field {
            EditorFocusField::MarginLeft => Some(MarginSlot::Left),
            EditorFocusField::MarginRight => Some(MarginSlot::Right),
            EditorFocusField::MarginVertical => Some(MarginSlot::Vertical),
            _ => None,
        };
        if let Some(s) = slot
            && self.margin_hint_visible(s)
        {
            return margin_hint_text(i18n, self.margin_hint(s));
        }
        String::new()
    }

    pub fn field_tooltip(&self, field: EditorFocusField, cx: &App) -> String {
        let i18n = self.i18n.read(cx).runtime();
        let base = field_base_tooltip(i18n, field);
        let extra = self.field_a11y_description(field, cx);
        if extra.is_empty() {
            base
        } else {
            format!("{base}\n{extra}")
        }
    }

    pub fn editor_problem_text(&self, cx: &App) -> String {
        editor_problem_text(self.i18n.read(cx).runtime(), &self.state)
    }

    fn sync_fields_from_state(&mut self) {
        let form = self.state.time_form();
        let mouse_form = self.state.time_ctrl_form();
        let frames = self.state.frames_shown();

        let dur = self
            .state
            .stepped_time_text(TimeFieldRole::Duration)
            .unwrap_or_else(|| self.state.duration_text())
            .to_owned();
        let start = self
            .state
            .stepped_time_text(TimeFieldRole::Start)
            .unwrap_or_else(|| self.state.start_text())
            .to_owned();
        let end = self
            .state
            .stepped_time_text(TimeFieldRole::End)
            .unwrap_or_else(|| self.state.end_text())
            .to_owned();
        self.time_fields[TimeFieldRole::Duration as usize]
            .sync_from_value(&dur, form, mouse_form, frames);
        self.time_fields[TimeFieldRole::Start as usize]
            .sync_from_value(&start, form, mouse_form, frames);
        self.time_fields[TimeFieldRole::End as usize]
            .sync_from_value(&end, form, mouse_form, frames);

        let layer = self
            .state
            .stepped_number_text(0)
            .unwrap_or_else(|| self.state.layer_text())
            .to_owned();
        let ml = self
            .state
            .stepped_number_text(1)
            .unwrap_or_else(|| self.state.margin_text(MarginSlot::Left))
            .to_owned();
        let mr = self
            .state
            .stepped_number_text(2)
            .unwrap_or_else(|| self.state.margin_text(MarginSlot::Right))
            .to_owned();
        let mv = self
            .state
            .stepped_number_text(3)
            .unwrap_or_else(|| self.state.margin_text(MarginSlot::Vertical))
            .to_owned();
        self.number_fields[0].sync_from_value(&layer);
        self.number_fields[1].sync_from_value(&ml);
        self.number_fields[2].sync_from_value(&mr);
        self.number_fields[3].sync_from_value(&mv);
        self.actor_edit_text = self.state.actor().to_owned();
        self.effect_edit_text = self.state.effect().to_owned();
        let speaker = self.state.details().speaker.clone();
        self.speaker_edit_text = speaker.unwrap_or_default();
    }

    fn sync_other_time_fields_from_state(&mut self, edited: TimeFieldRole) {
        let form = self.state.time_form();
        let mouse_form = self.state.time_ctrl_form();
        let frames = self.state.frames_shown();
        for role in [
            TimeFieldRole::Duration,
            TimeFieldRole::Start,
            TimeFieldRole::End,
        ] {
            if role == edited {
                continue;
            }
            let val = match role {
                TimeFieldRole::Duration => self.state.duration_text().to_owned(),
                TimeFieldRole::Start => self.state.start_text().to_owned(),
                TimeFieldRole::End => self.state.end_text().to_owned(),
            };
            self.time_fields[role as usize].sync_from_value(&val, form, mouse_form, frames);
        }
    }

    pub fn choose_alignment(&mut self, alignment: i32, cx: &mut Context<Self>) -> bool {
        let Some(session_entity) = self.active_session.clone() else {
            return false;
        };
        let state = &mut self.state;
        let ok = session_entity.update(cx, |doc, cx| {
            doc.update_session(cx, |session| state.choose_alignment(session, alignment))
        });
        if ok {
            self.sync_inputs(cx);
            cx.notify();
        }
        ok
    }

    pub fn paste_all_to_translation(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(session_entity) = self.active_session.clone() else {
            return false;
        };
        let state = &mut self.state;
        let ok = session_entity.update(cx, |doc, cx| {
            doc.update_session(cx, |session| state.paste_all_to_translation(session))
        });
        if ok {
            self.sync_inputs(cx);
            cx.notify();
        }
        ok
    }

    pub fn place_run_in_translation(
        &mut self,
        run_index: usize,
        window: Option<&Window>,
        cx: &mut Context<Self>,
    ) -> bool {
        let sel = self.translation_input.read(cx).selected_range_utf16();
        let Some(session_entity) = self.active_session.clone() else {
            return false;
        };
        let state = &mut self.state;
        let ok = session_entity.update(cx, |doc, cx| {
            doc.update_session(cx, |session| {
                state.place_run_in_translation(session, run_index as i32, sel.start, sel.end)
            })
        });
        if ok {
            self.sync_inputs(cx);
            self.apply_pending_selection(window, cx);
            cx.notify();
        }
        ok
    }

    pub fn trigger_completion(&mut self, cx: &mut Context<Self>) {
        let role = self.active_role;
        let input = self.input_for(role).clone();
        let (text, caret_utf16, anchor_rect) = {
            let view = input.read(cx);
            (
                view.content().to_owned(),
                view.cursor_utf16(),
                view.caret_bounds()
                    .or_else(|| view.last_bounds())
                    .unwrap_or_default(),
            )
        };
        let field = match role {
            EditorTextRole::Original => EditorField::Text,
            EditorTextRole::Translation => EditorField::Translation,
        };
        let (_, query) = self
            .state
            .tag_list_mut()
            .trigger(&text, caret_utf16, field, true);
        if let Some(query) = query {
            self.ask_for_completions(role, query, cx);
        }
        self.sync_tag_list_overlay(anchor_rect, cx);
    }

    fn accept_tag_list_row(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let role = self.active_role;
        let input = self.input_for(role).clone();
        let (text, caret_utf16) = {
            let view = input.read(cx);
            (view.content().to_owned(), view.cursor_utf16())
        };
        let Some(put) = self.state.tag_list_mut().put(&text, caret_utf16) else {
            self.close_tag_list(cx);
            return;
        };
        self.close_tag_list(cx);
        let snippet_place =
            if let (Some(snippet), Some(at)) = (put.snippet.as_deref(), put.snippet_at) {
                self.state.snippet_walk_mut().begin(&put.text, at, snippet)
            } else {
                None
            };
        if let Some(session_entity) = self.active_session.clone() {
            let state = &mut self.state;
            let _ = session_entity.update(cx, |doc, cx| {
                doc.update_session(cx, |session| match role {
                    EditorTextRole::Original => state.text_edited(session, &put.text, put.caret),
                    EditorTextRole::Translation => {
                        state.translation_edited(session, &put.text, put.caret)
                    }
                })
            });
            self.sync_inputs(cx);
            let (sel_start, sel_end) = snippet_place
                .map(|p| (p.from, p.to))
                .unwrap_or((put.caret, put.caret));
            input.update(cx, |view, cx| {
                view.select_utf16(sel_start, sel_end, Some(window), cx);
            });
        }
        cx.notify();
    }

    pub(crate) fn close_tag_list(&mut self, cx: &mut Context<Self>) {
        self.state.tag_list_mut().close();
        self.hide_tag_list(cx);
    }

    fn hide_tag_list(&mut self, cx: &mut Context<Self>) {
        self.original_input
            .update(cx, |view, _| view.set_popup_open(false));
        self.translation_input
            .update(cx, |view, _| view.set_popup_open(false));
        self.announced_tag.clear();
        self.tag_list_at = None;
        cx.notify();
    }

    pub(crate) fn sync_tag_list_overlay(
        &mut self,
        anchor_rect: Bounds<Pixels>,
        cx: &mut Context<Self>,
    ) {
        if !self.state.tag_list().popup_shown() {
            if self.state.tag_list().awaits_rows() {
                self.hide_tag_list(cx);
            } else {
                self.close_tag_list(cx);
            }
            return;
        }
        self.input_for(self.active_role)
            .update(cx, |view, _| view.set_popup_open(true));
        self.tag_list_at = Some(anchor_rect);
        self.refresh_tag_list(cx);
        cx.notify();
    }

    fn handle_input_event(
        &mut self,
        role: EditorTextRole,
        event: &AssTextInputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.active_role = role;
        match event {
            AssTextInputEvent::Masked(_) => {}
            AssTextInputEvent::Changed {
                text, caret_utf16, ..
            } => {
                let Some(session_entity) = self.active_session.clone() else {
                    return;
                };
                let prev_len = match role {
                    EditorTextRole::Original => self.state.text().len(),
                    EditorTextRole::Translation => self.state.translation_text().len(),
                };
                let (effective_text, effective_caret) = if self.state.snippet_walk().active()
                    && let Some(mirrored) = self.state.snippet_walk_mut().edited(text, *caret_utf16)
                {
                    (mirrored.text, mirrored.caret)
                } else {
                    (text.clone(), *caret_utf16)
                };
                let state = &mut self.state;
                let edited = session_entity.update(cx, |doc, cx| {
                    doc.update_session(cx, |session| match role {
                        EditorTextRole::Original => {
                            state.text_edited(session, &effective_text, effective_caret)
                        }
                        EditorTextRole::Translation => {
                            state.translation_edited(session, &effective_text, effective_caret)
                        }
                    })
                });
                if edited {
                    self.state.note_typed(std::time::Instant::now());
                    self.commit_typing_later(cx);
                    self.refresh_spell_marks(role, cx);
                    self.refresh_problem_marks(cx);
                    let runs = self.state.syntax_runs(role).to_vec();
                    let marks = self.spell_marks[role as usize].clone();
                    let anchor_rect = self.input_for(role).update(cx, |view, cx| {
                        view.set_syntax_runs(&runs, cx);
                        view.set_spell_marks(&marks, cx);
                        if view.content() != effective_text {
                            view.sync_from_state(&effective_text, &runs, &marks, cx);
                            view.select_utf16(effective_caret, effective_caret, Some(window), cx);
                        }
                        view.caret_bounds()
                            .or_else(|| view.last_bounds())
                            .unwrap_or_default()
                    });
                    self.refresh_grammar(cx);
                    if self.state.show_tags() {
                        let typed_key = if effective_text.len() > prev_len && effective_caret > 0 {
                            let byte_end =
                                utf16_range_to_utf8(&effective_text, 0..effective_caret).end;
                            effective_text[..byte_end].chars().next_back()
                        } else {
                            None
                        };
                        if let Some(key) = typed_key {
                            let field = match role {
                                EditorTextRole::Original => EditorField::Text,
                                EditorTextRole::Translation => EditorField::Translation,
                            };
                            let asks = line_suggestions(cx)
                                .is_some_and(|offers| offers.completes_after(key, field, cx));
                            let triggers: &[char] = if asks { &[key] } else { &[] };
                            let (_, query) = self.state.tag_list_mut().typed(
                                &effective_text,
                                effective_caret,
                                key,
                                field,
                                true,
                                triggers,
                            );
                            if let Some(query) = query {
                                self.ask_for_completions(role, query, cx);
                            }
                            self.sync_tag_list_overlay(anchor_rect, cx);
                        } else if self.state.tag_list().open()
                            || self.state.tag_list().awaits_rows()
                        {
                            self.close_tag_list(cx);
                        }
                    } else if self.state.tag_list().open() {
                        self.close_tag_list(cx);
                    }
                } else {
                    self.sync_inputs(cx);
                }
                cx.notify();
            }
            AssTextInputEvent::SelectionChanged {
                start_utf16,
                end_utf16,
            } => {
                if start_utf16 == end_utf16 && self.state.snippet_walk().active() {
                    self.state
                        .snippet_walk_mut()
                        .pressed_at(*start_utf16 as isize);
                }
                let list = self.state.tag_list();
                if (list.open() || list.awaits_rows())
                    && !self.input_for(role).read(cx).is_composing()
                {
                    self.close_tag_list(cx);
                }
            }
            AssTextInputEvent::Commit { advance: false }
            | AssTextInputEvent::InsertLineBreak { .. } => {}
            AssTextInputEvent::Commit { advance: true } => {
                if self.state.tag_list().popup_shown() {
                    self.accept_tag_list_row(window, cx);
                } else {
                    self.commit(true, cx);
                }
            }
            AssTextInputEvent::CompositionEnded => {
                if self.state.tag_list().open() {
                    self.close_tag_list(cx);
                }
                cx.notify();
            }
            AssTextInputEvent::NavigatePopup { delta } => {
                if self.state.tag_list_mut().move_selection(*delta) {
                    self.refresh_tag_list(cx);
                }
            }
            AssTextInputEvent::TabStop { reverse } => {
                if self.state.tag_list().popup_shown() {
                    self.accept_tag_list_row(window, cx);
                    return;
                }
                if !*reverse
                    && role == EditorTextRole::Translation
                    && self.accept_suggested_runs(cx)
                {
                    return;
                }
                let stop = if *reverse {
                    self.state.snippet_walk_mut().previous_stop()
                } else {
                    self.state.snippet_walk_mut().next_stop()
                };
                if let Some(stop) = stop {
                    self.input_for(role).update(cx, |view, cx| {
                        view.select_utf16(stop.from, stop.to, Some(window), cx);
                    });
                } else {
                    self.focused_field = match role {
                        EditorTextRole::Original => EditorFocusField::LineText,
                        EditorTextRole::Translation => EditorFocusField::TranslationText,
                    };
                    self.move_tab(!*reverse, window, cx);
                }
            }
            AssTextInputEvent::Escape => {
                if self.state.tag_list().open() {
                    self.close_tag_list(cx);
                } else if self.state.snippet_walk().active() {
                    self.state.snippet_walk_mut().end();
                } else if role == EditorTextRole::Translation && self.dismiss_suggested_runs(cx) {
                } else if self
                    .active_session
                    .as_ref()
                    .is_some_and(|s| s.read(cx).session().draft_line().is_some())
                {
                    self.discard(cx);
                }
            }
            AssTextInputEvent::Undo => {
                self.undo_in_editor(window, cx);
            }
            AssTextInputEvent::Redo => {
                self.redo_in_editor(window, cx);
            }
            AssTextInputEvent::ContextMenuRequested {
                offset_utf8,
                from_keyboard,
                ..
            } => {
                self.open_context_menu_for(role, *offset_utf8, *from_keyboard, window, cx);
                if self.context_menu.open {
                    self.show_text_menu(role, *from_keyboard, window, cx);
                }
            }
            AssTextInputEvent::DoubleClicked {
                offset_utf8,
                offset_utf16,
            } => {
                let on_double_click = self.settings.read(cx).boolean(
                    ids::EDITOR_SUGGESTIONS_ON_DOUBLE_CLICK,
                    self.settings_window,
                );
                if on_double_click {
                    let (suggestions, word_range) =
                        self.spelling_suggestions_at(role, *offset_utf8, cx);
                    if let Some(word_utf16) = word_range {
                        let anchor = self.input_for(role).update(cx, |view, cx| {
                            view.select_utf16(*offset_utf16, *offset_utf16, Some(window), cx);
                            view.caret_bounds()
                        });
                        self.fix_suggestions = Some(FixSuggestions {
                            role,
                            word_utf16,
                            anchor,
                            rows: suggestions,
                            current: 0,
                        });
                        cx.notify();
                    }
                }
            }
            AssTextInputEvent::ZoomFontSize { steps } => {
                self.step_text_size(*steps, cx);
            }
        }
    }

    fn apply_focus_request(
        &mut self,
        req: &EditorFocusRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if req.seq <= self.last_focus_seq {
            return;
        }
        self.last_focus_seq = req.seq;
        let workspace = cx.global::<WorkspaceHandle>().0.read(cx);
        let target = match req.document_id {
            Some(document) => workspace.window_of(DocumentId(document)),
            None => Some(workspace.active_window()),
        };
        if target != Some(self.settings_window) {
            return;
        }
        if let Some(line_id) = req.line
            && let Some(session_entity) = self.active_session.clone()
        {
            session_entity.update(cx, |doc, cx| {
                doc.navigate_to(line_id, cx);
            });
            self.reload_from_active(cx);
        }

        let role = match req.field {
            EditorField::Translation => EditorTextRole::Translation,
            _ => EditorTextRole::Original,
        };
        let box_input = match req.field {
            EditorField::Actor => self.field_input(EditorFocusField::Actor),
            EditorField::Effect => self.field_input(EditorFocusField::Effect),
            _ => None,
        };
        let in_box = box_input.is_some();
        if in_box {
            self.mirror_field_inputs(window, cx);
        } else {
            self.active_role = role;
        }
        let raw_utf16 = req
            .byte_range
            .clone()
            .filter(|_| req.space == TextOffsetSpace::RawUtf16 && !in_box)
            .zip(self.active_session.clone())
            .map(|(raw, session)| self.state.shown_span(session.read(cx).session(), role, raw));
        let input = box_input.unwrap_or_else(|| self.input_for(role).clone());
        input.update(cx, |view, cx| {
            if req.take_focus {
                view.focus(window, cx);
            }
            if req.select_all {
                let len = view.content().len();
                view.select_utf8(0..len, Some(window), cx);
            } else if let Some(range) = &req.byte_range {
                match req.space {
                    TextOffsetSpace::DisplayUtf8 => {
                        view.select_utf8(range.clone(), Some(window), cx);
                    }
                    TextOffsetSpace::RawUtf16 => {
                        let shown = raw_utf16.unwrap_or_else(|| range.clone());
                        view.select_utf16(shown.start, shown.end, Some(window), cx);
                    }
                    TextOffsetSpace::RawUtf8 => {
                        if in_box {
                            view.select_utf8(range.clone(), Some(window), cx);
                        } else {
                            let stored = self.state.stored_text(role);
                            let shown = |end: usize| {
                                let before = stored.get(..end).unwrap_or(stored);
                                self.state.shown_place(role, before)
                            };
                            let (start, end) = (shown(range.start), shown(range.end));
                            view.select_utf16(start, end, Some(window), cx);
                        }
                    }
                }
            }
        });
        cx.notify();
    }

    fn attach_session(
        &mut self,
        session: Option<Entity<DocumentSessionEntity>>,
        cx: &mut Context<Self>,
    ) {
        self.active_session = None;
        self._session_sub = None;

        if let Some(entity) = session {
            self._session_sub = Some(cx.subscribe(
                &entity,
                |this, _, _event: &DocumentSessionChanged, cx| {
                    this.reload_from_active(cx);
                },
            ));
            self.active_session = Some(entity);
        }
        if let Some(session_entity) = self.active_session.clone() {
            let doc = session_entity.read(cx);
            self.state.set_show_tags(self.show_tags_pref, doc.session());
            self.state
                .set_show_frames(self.show_frames_pref, doc.session());
        }
        self.reload_from_active(cx);
    }

    pub fn step_text_size(&mut self, steps: i32, cx: &mut Context<Self>) -> i32 {
        let current =
            text_editor_preferences_from_hub(self.settings.read(cx).hub(), self.settings_window)
                .font_size;
        let fallback = UiFont::current(cx).points;
        let next = step_text_editor_font_size(current, fallback, steps);
        if steps != 0 && current != Some(next) {
            let _ = self.settings.update(cx, |settings, cx| {
                settings.set(ids::TEXT_EDITOR_FONT_SIZE, i64::from(next), cx)
            });
        }
        next
    }

    pub fn reset_text_size(&mut self, cx: &mut Context<Self>) -> bool {
        let was_custom = self
            .settings
            .read(cx)
            .integer(ids::TEXT_EDITOR_FONT_SIZE, self.settings_window)
            != 0;
        if was_custom {
            self.settings.update(cx, |settings, cx| {
                settings.reset(ids::TEXT_EDITOR_FONT_SIZE, cx);
            });
        }
        was_custom
    }

    fn load_settings(&mut self, cx: &mut Context<Self>) {
        let (
            options,
            show_tags,
            show_frames,
            show_as_it_was,
            move_tags,
            hide_original_on_video,
            translation_glossary,
            tag_list_opts,
            editor_font_size,
        ) = {
            let settings = self.settings.read(cx);
            self.tag_buttons
                .load_from_settings(settings, self.settings_window);
            let bits = settings
                .integer(ids::TEXT_EDITOR_TAG_LIST_OPTIONS, self.settings_window)
                .clamp(0, 7) as u8;
            let text_prefs = text_editor_preferences_from_hub(settings.hub(), self.settings_window);
            (
                editor_options_from_entity(settings, self.settings_window),
                !settings.boolean(ids::EDITOR_HIDE_TAGS, self.settings_window),
                settings.boolean(ids::EDITOR_TIMES_TO_FRAMES_SWITCH, self.settings_window),
                settings.boolean(ids::EDITOR_SHOW_AS_IT_WAS, self.settings_window),
                settings.boolean(
                    ids::TRANSLATION_AUTO_MOVE_TAGS_FROM_ORIGINAL,
                    self.settings_window,
                ),
                settings.boolean(
                    ids::TRANSLATION_HIDE_ORIGINAL_ON_VIDEO,
                    self.settings_window,
                ),
                settings.text(ids::TRANSLATION_GLOSSARY, self.settings_window),
                TagListOptions::from_bits(bits),
                text_prefs.font_size,
            )
        };
        self.original_input.update(cx, |input, cx| {
            input.set_font_size_points(editor_font_size, cx)
        });
        self.translation_input.update(cx, |input, cx| {
            input.set_font_size_points(editor_font_size, cx)
        });
        self.show_tags_pref = show_tags;
        self.show_frames_pref = show_frames;
        self.hide_original_on_video = hide_original_on_video;
        self.translation_glossary = translation_glossary;
        if let Some(workspace) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) {
            workspace.update(cx, |ws, _| {
                let mut save = ws.save_options();
                save.hide_original_on_video = hide_original_on_video;
                ws.set_save_options(SaveOptions {
                    hide_original_on_video: save.hide_original_on_video,
                    renderer: save.renderer,
                });
            });
        }
        self.state.set_show_as_it_was(show_as_it_was);
        self.state.set_move_tags(move_tags);
        self.sync_b2_settings(cx);
        self.state.tag_list_mut().set_options(tag_list_opts);
        if let Some(session_entity) = self.active_session.clone() {
            let doc = session_entity.read(cx);
            self.state.set_options(options, Some(doc.session()));
            self.state.set_show_tags(show_tags, doc.session());
            self.state.set_show_frames(show_frames, doc.session());
        } else {
            self.state.set_options(options, None);
        }
    }

    fn sync_b2_settings(&mut self, cx: &App) {
        let settings = self.settings.read(cx);
        let win = self.settings_window;
        self.cycle_values = CycleValuesConfig::from_hub(settings.hub(), win);
        self.remove_tags_options = load_remove_tags_options(settings, win);
        self.translation_source_language = settings.text(ids::TRANSLATION_SOURCE_LANGUAGE, win);
        self.translation_target_language = settings.text(ids::TRANSLATION_TARGET_LANGUAGE, win);
    }

    fn sync_timebase_from_media(&mut self, cx: &mut Context<Self>) {
        let media = cx.global::<MediaSessionHandle>().0.read(cx);
        let timecodes = media.timeline().timecodes();
        let tb = LegacyTimebase::from_timecodes(timecodes);
        let session_entity = self.active_session.clone();
        if let Some(entity) = session_entity {
            self.state
                .set_video_timebase(Some(tb), Some(entity.read(cx).session()));
        } else {
            self.state.set_video_timebase(Some(tb), None);
        }
    }

    fn reload_from_active(&mut self, cx: &mut Context<Self>) {
        let mut active_now = None;
        if let Some(entity) = self.active_session.clone() {
            let session = entity.read(cx).session();
            active_now = session.selection().active;
            self.state.reload_from_session(session);
        } else {
            self.state.close_document();
        }
        if self.last_active_line != active_now {
            for input in [&self.original_input, &self.translation_input] {
                input.update(cx, |input, _| input.forget_double_click());
            }
        }
        self.last_active_line = active_now;
        self.refresh_spell_marks(EditorTextRole::Original, cx);
        if self.state.translation_mode() {
            self.refresh_spell_marks(EditorTextRole::Translation, cx);
        }
        self.sync_inputs(cx);
        cx.notify();
    }

    fn refresh_spell_marks(&mut self, role: EditorTextRole, cx: &mut App) {
        let idx = role as usize;
        self.spell_marks[idx].clear();
        let enabled = self
            .settings
            .read(cx)
            .boolean(ids::EDITOR_SPELLCHECKER, self.settings_window);
        if !enabled || !self.state.has_line() || !self.state.text_state().is_spell_checked() {
            return;
        }
        if self.state.translation_mode() && role == EditorTextRole::Original {
            return;
        }
        let checker = window_spell_checker(self.settings_window, cx);
        if checker.is_noop() || !checker.ready() {
            return;
        }
        let text = match role {
            EditorTextRole::Original => self.state.text(),
            EditorTextRole::Translation => self.state.translation_text(),
        };
        let format = self
            .active_session
            .as_ref()
            .map_or(SubtitleFormat::Ass, |s| s.read(cx).parts().format);
        let marks = &mut self.spell_marks[idx];
        if self.state.syllable_text(role).is_none() {
            let _ = checker.check_text_into(text, format, true, false, marks);
            return;
        }
        let stored = self.state.stored_text(role);
        let _ = checker.check_text_into(stored, format, true, false, marks);
        for mark in marks {
            let shown = |end: usize| self.state.shown_place(role, &stored[..end]);
            let shown = shown(mark.range.start)..shown(mark.range.end);
            mark.range = utf16_range_to_utf8(text, shown);
        }
    }

    pub fn problem_marks(&self, role: EditorTextRole, cx: &App) -> Vec<ProblemMark> {
        let field = match role {
            EditorTextRole::Original => EditorField::Text,
            EditorTextRole::Translation => EditorField::Translation,
        };
        let Some(session) = self.active_session.as_ref().map(|s| s.read(cx).session()) else {
            return Vec::new();
        };
        let line = session
            .selection()
            .active
            .and_then(|id| session.document().line(id));
        let (Some(line), Some(problems)) = (line, cx.try_global::<ProblemsHandle>()) else {
            return Vec::new();
        };
        let (against, shown) = match role {
            EditorTextRole::Original => (line.text.as_slice(), self.state.text()),
            EditorTextRole::Translation => (line.translation(), self.state.translation_text()),
        };
        let i18n = self.i18n.read(cx).runtime();
        let marks = problems
            .0
            .read(cx)
            .for_line(line.id)
            .iter()
            .filter(|problem| problem.field == field)
            .filter_map(|problem| {
                let source = problem.source_name.as_deref()?;
                let range = problem.byte_range.as_ref()?;
                let range = self.state.shown_range(role, against, range)?;
                let mut args = hikari_i18n::FluentArgs::new();
                args.set("arg1", problem.fallback_text.as_str());
                args.set("arg2", source);
                Some(ProblemMark {
                    range: utf16_range_to_utf8(shown, range),
                    severity: problem.severity,
                    tip: i18n.format("qc-notes-text-c10c16c0", &args).into(),
                })
            });
        let mut once = Vec::new();
        for mark in marks {
            if !once.contains(&mark) {
                once.push(mark);
            }
        }
        once
    }

    fn refresh_problem_marks(&mut self, cx: &mut Context<Self>) {
        for role in [EditorTextRole::Original, EditorTextRole::Translation] {
            let marks = self.problem_marks(role, cx);
            self.input_for(role)
                .update(cx, |input, cx| input.set_problem_marks(marks, cx));
        }
    }

    fn sync_inputs(&mut self, cx: &mut Context<Self>) {
        let read_only = !self.state.editable() || !self.state.has_line();
        let orig_text = self.state.text().to_owned();
        let orig_runs = self.state.syntax_runs(EditorTextRole::Original).to_vec();
        let orig_marks = self.spell_marks[0].clone();
        let in_original_panel = self.original_shown();
        self.original_input.update(cx, |input, cx| {
            input.set_read_only(read_only || in_original_panel, cx);
            input.set_framed(!in_original_panel, cx);
            input.sync_from_state(&orig_text, &orig_runs, &orig_marks, cx);
        });
        if self.state.translation_mode() {
            let placeholder = self.translation_placeholder(cx);
            let trans_text = self.state.translation_text().to_owned();
            let trans_runs = self.state.syntax_runs(EditorTextRole::Translation).to_vec();
            let trans_marks = self.spell_marks[1].clone();
            self.translation_input.update(cx, |input, cx| {
                input.set_read_only(read_only, cx);
                input.set_placeholder(placeholder, cx);
                input.sync_from_state(&trans_text, &trans_runs, &trans_marks, cx);
            });
        }
        self.refresh_problem_marks(cx);
        self.refresh_grammar(cx);
        self.sync_fields_from_state();
    }

    fn apply_pending_selection(&mut self, window: Option<&Window>, cx: &mut Context<Self>) {
        let Some(req) = self.state.take_selection_request() else {
            return;
        };
        self.input_for(req.role).update(cx, |input, cx| {
            input.select_utf16(req.start, req.end, window, cx);
        });
    }

    pub(crate) fn i18n_entity(&self) -> &Entity<I18nEntity> {
        &self.i18n
    }

    pub(crate) fn refresh_spelling(&mut self, cx: &mut Context<Self>) {
        self.refresh_spell_marks(EditorTextRole::Original, cx);
        self.refresh_spell_marks(EditorTextRole::Translation, cx);
        self.sync_inputs(cx);
        cx.notify();
    }

    pub(crate) fn set_bool_setting(&mut self, id: &str, value: bool, cx: &mut Context<Self>) {
        let _ = self.settings.update(cx, |s, cx| s.set(id, value, cx));
    }

    pub fn active_role(&self) -> EditorTextRole {
        self.active_role
    }

    pub(crate) fn has_ai_actions(&self, cx: &App) -> bool {
        self.state.has_line() && InlineAiHandle::when_on(cx).is_some()
    }

    pub(crate) fn offer_text_to_ai(&self, cx: &mut App) {
        let Some(ai) = InlineAiHandle::when_on(cx) else {
            return;
        };
        let input = self.original_input.read(cx);
        let selection = input.selected_range_utf8();
        let edited = EditedText {
            text: input.content().to_owned(),
            start: selection.start,
            end: selection.end,
        };
        ai.set_edited_text(edited, cx);
    }

    pub(crate) fn open_ai_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(ai), Some(button)) = (InlineAiHandle::when_on(cx), self.anchors.ai.get()) else {
            return;
        };
        self.offer_text_to_ai(cx);
        let rows = ai.menu_rows(EDITOR_AI_SUBMENU, cx);
        let spec = ContextMenuSpec::new(button.bottom_left(), rows).below(button);
        show_context_menu(window, cx, spec);
    }

    pub fn build_quick_action_context(&self, cx: &App) -> QuickActionContext {
        const MAX_PREVIEW_LINES: usize = 64;
        const MAX_PREVIEW_BYTES: usize = 512;

        let document_id = cx
            .try_global::<WorkspaceHandle>()
            .and_then(|ws| ws.0.read(cx).active_in(self.settings_window));
        let mut selected_line_ids = Vec::new();
        let mut selected_lines_preview = Vec::new();
        let mut active_line_id = self.last_active_line;
        if let Some(session_entity) = &self.active_session {
            let session_ref = session_entity.read(cx);
            let session = session_ref.session();
            let doc = session.document();
            let sel = session.selection();
            if active_line_id.is_none() {
                active_line_id = sel.active;
            }
            let selected_set: std::collections::HashSet<LineId> =
                sel.selected.iter().copied().collect();
            for line in doc.lines() {
                if selected_set.contains(&line.id) {
                    selected_line_ids.push(line.id);
                    if selected_lines_preview.len() < MAX_PREVIEW_LINES {
                        let raw = String::from_utf8_lossy(&line.text);
                        let preview = if raw.len() > MAX_PREVIEW_BYTES {
                            let mut end = MAX_PREVIEW_BYTES;
                            while end > 0 && !raw.is_char_boundary(end) {
                                end -= 1;
                            }
                            raw[..end].to_owned()
                        } else {
                            raw.into_owned()
                        };
                        selected_lines_preview.push((line.id, preview));
                    }
                }
            }
            if selected_line_ids.is_empty()
                && let Some(active) = active_line_id
                && let Some(line) = doc.line(active)
            {
                selected_line_ids.push(active);
                let raw = String::from_utf8_lossy(&line.text);
                let preview = if raw.len() > MAX_PREVIEW_BYTES {
                    let mut end = MAX_PREVIEW_BYTES;
                    while end > 0 && !raw.is_char_boundary(end) {
                        end -= 1;
                    }
                    raw[..end].to_owned()
                } else {
                    raw.into_owned()
                };
                selected_lines_preview.push((active, preview));
            }
        }
        let playhead_ms = cx.try_global::<MediaSessionHandle>().and_then(|media| {
            let timeline = media.0.read(cx).timeline();
            timeline.ms_at_frame(timeline.current_frame()?)
        });
        let anchor = self
            .input_for(self.active_role)
            .read(cx)
            .caret_bounds()
            .or_else(|| self.anchors.ai.get())
            .unwrap_or_else(|| {
                Bounds::new(
                    gpui::point(px(24.0), px(24.0)),
                    gpui::size(px(180.0), px(22.0)),
                )
            });
        QuickActionContext {
            document_id,
            selected_line_ids,
            selected_lines_preview,
            active_line_id,
            playhead_ms,
            anchor,
            from_editor: true,
        }
    }

    pub(crate) fn line_text_has_keyboard(&self, window: &Window, cx: &App) -> bool {
        self.original_input.focus_handle(cx).is_focused(window)
    }

    pub(crate) fn input_for(&self, role: EditorTextRole) -> &Entity<AssTextInput> {
        match role {
            EditorTextRole::Original => &self.original_input,
            EditorTextRole::Translation => &self.translation_input,
        }
    }
}

impl Render for EditorPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.host_window = window.window_handle();
        let theme = active_theme(cx);
        let roles = theme.roles;
        self.layout_dir = self.i18n.read(cx).direction();
        self.mirror_field_inputs(window, cx);
        let translation_mode = self.state.translation_mode();
        let caption = |key: &str, cx: &App| {
            translation_mode.then(|| SharedString::from(self.i18n.read(cx).get(key).into_owned()))
        };
        let original_caption = caption("editor-original-text", cx);
        let translated_caption = if self.original_shown() {
            None
        } else {
            caption("editor-translated-text", cx)
        };
        self.slot_minimums = self.measure_slots(window, cx);
        self.inspector_heights = view::inspector_heights(cx);
        let minimum = self.body_minimum(window, cx);
        if self.reported_minimum != Some(minimum)
            && report_body_minimum(self.settings_window, minimum, cx)
        {
            self.reported_minimum = Some(minimum);
        }
        if self.review_strip.is_none() {
            self.review_strip = InlineAiHandle::when_on(cx).map(|ai| ai.review_strip(cx));
        }
        let strip = self.render_strip(window, cx);
        let run_strip = self.render_run_strip(cx);
        let karaoke_note = self.render_karaoke_note(cx);
        let messages = self.render_messages(window, cx);
        let inspector = self.render_inspector(window, cx);
        let weak = cx.entity().downgrade();
        let measure = canvas(
            move |bounds, window, cx| {
                let width = f32::from(bounds.size.width);
                let _ = weak.update(cx, |this, cx| {
                    if (this.panel_width - width).abs() > 0.5 {
                        this.panel_width = width;
                        window.redraw_before_present();
                        cx.notify();
                    }
                });
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full();

        let pane_name = self.pane_name(cx);
        let mut key_context = KeyContext::default();
        key_context.add(hikari_shell::EDITOR_KEY_CONTEXT);
        if self.state.tag_list().open() {
            key_context.add(hikari_shell::TAKES_ESCAPE_KEY_CONTEXT);
        }
        div()
            .id("editor-panel")
            .key_context(key_context)
            .track_focus(&self.focus_handle)
            .capture_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if !event.keystroke.is_modifier_key() {
                    hikari_shell::note_manual_user_input(
                        hikari_shell::ManualInputSurface::Editor,
                        cx,
                    );
                }
                if this.controls_focus.is_focused(window) {
                    this.handle_key_down(event, window, cx);
                }
            }))
            .on_key_down(cx.listener(Self::handle_key_down))
            .size_full()
            .overflow_hidden()
            .bg(colour_to_rgba(roles.field()))
            .text_color(colour_to_rgba(roles.text()))
            .child(measure)
            .child(
                div()
                    .id("editorContent")
                    .role(gpui::accesskit::Role::Pane)
                    .aria_label(pane_name)
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .bottom_0()
                    .overflow_hidden()
                    .child(div().absolute().track_focus(&self.tab_entry))
                    .child(
                        div()
                            .size_full()
                            .px(px(view::COLUMN_MARGIN_X))
                            .flex()
                            .flex_col()
                            .gap(px(6.0))
                            .child(strip)
                            .children(self.review_strip.clone())
                            .when(!self.original_shown(), |el| {
                                el.children(self.render_as_it_was(EditorTextRole::Original, cx))
                                    .child(self.render_text_slot(
                                        EditorTextRole::Original,
                                        original_caption,
                                        cx,
                                    ))
                            })
                            .when(translation_mode, |el| {
                                el.children(self.render_as_it_was(EditorTextRole::Translation, cx))
                                    .child(self.render_text_slot(
                                        EditorTextRole::Translation,
                                        translated_caption,
                                        cx,
                                    ))
                            })
                            .children(run_strip)
                            .children(karaoke_note)
                            .children(messages)
                            .child(inspector),
                    ),
            )
            .children(self.render_popovers(window, cx))
    }
}

struct EditorDockBinding {
    dock: WeakEntity<DockWorkspace>,
    window: AnyWindowHandle,
}

#[derive(Default)]
struct EditorDockBindings(HashMap<WindowId, EditorDockBinding>);

impl Global for EditorDockBindings {}

/// Lets the editor panel report its live minimum body size to `dock` in `window`.
pub fn bind_editor_dock(dock: &Entity<DockWorkspace>, window: &Window, cx: &mut App) {
    let handle = window.window_handle();
    let shell = shell_window_of(handle.window_id(), cx).unwrap_or(WindowId(0));
    cx.default_global::<EditorDockBindings>().0.insert(
        shell,
        EditorDockBinding {
            dock: dock.downgrade(),
            window: handle,
        },
    );
}

fn report_body_minimum(shell: WindowId, minimum: Size<Pixels>, cx: &mut App) -> bool {
    let Some(binding) = cx
        .try_global::<EditorDockBindings>()
        .and_then(|bindings| bindings.0.get(&shell))
    else {
        return false;
    };
    let dock = binding.dock.clone();
    let handle = binding.window;
    cx.defer(move |cx| {
        let Some(dock) = dock.upgrade() else {
            return;
        };
        let _ = handle.update(cx, |_, window, cx| {
            dock.update(cx, |dock, cx| {
                dock.set_panel_min_size(EDITOR_PANEL_NAME, Some(minimum), window, cx);
            });
        });
    });
    true
}

/// Lazy [`PanelRegistration`] factory registering the `"Editor"` core panel with `hikari-shell`.
#[derive(Debug, Default, Clone, Copy)]
pub struct EditorPanelRegistration;

impl PanelRegistration for EditorPanelRegistration {
    fn descriptor(&self) -> PanelDescriptor {
        PanelDescriptor {
            name: Cow::Borrowed(EDITOR_PANEL_NAME),
            title_ftl: Cow::Borrowed("editor-line-editor-e316c392"),
            icon: Some(Cow::Borrowed("edit")),
            preferred_placement: DockPlacement::Bottom,
            minimum_body_hint: size(px(320.0), px(140.0)),
            closable: true,
            floatable: true,
            allowed_in_sidebar: false,
            show_in_view_menu: true,
            toggle_command: Some(Cow::Borrowed("GLOBAL_EDITOR")),
        }
    }

    fn build_entry(
        &self,
        i18n: &Entity<I18nEntity>,
        window: &mut Window,
        cx: &mut App,
    ) -> DockPanelEntry {
        let meta = self.descriptor().to_dock_meta(i18n.read(cx).runtime());
        let entity = cx.new(|cx| EditorPanel::new(i18n.clone(), window, cx));
        crate::commands::register_editor_commands(entity.clone(), cx);
        DockPanelEntry::new(meta, entity)
    }
}

/// Registers [`EditorPanelRegistration`] in [`PanelRegistrationStore`].
pub fn register_editor_panel(cx: &mut App) {
    if !cx.has_global::<PanelRegistrationStore>() {
        cx.set_global(PanelRegistrationStore::new());
    }
    cx.update_global::<PanelRegistrationStore, _>(|store, _| {
        store.register(EditorPanelRegistration);
    });
    crate::tag_button_settings::register_tag_button_settings(cx);
}
