//! The readings row and the inline-fx of a `.hss` karaoke block.

use gpui::{
    App, Bounds, Context, Entity, Focusable as _, IntoElement, MouseButton, MouseDownEvent, Pixels,
    SharedString, Subscription, Window, div, point, prelude::*, px, size,
};
use gpui_component::input::{InputEvent, InputState};
use hikari_audio_core::{
    KARAOKE_ROW_HEIGHT, KaraokeCharClass, KaraokeLine, KaraokeMousePort, READINGS_ROW_HEIGHT,
    karaoke_rows_height,
};
use hikari_document::{DocumentTime, LineId};
use hikari_hss::{KaraokeBlock, KaraokeTag};
use hikari_hss_session::HssBinding;
use hikari_shell::controls::{Button, Popover, TextField};
use hikari_shell::{ContextMenuSpec, MenuItem, show_context_menu, shown_session};

use super::AudioPanelView;

const CMD_READING: &str = "audio.syllable_reading";
const CMD_SET_FX: &str = "audio.syllable_set_inline_fx";
const CMD_CLEAR_FX: &str = "audio.syllable_clear_inline_fx";
const FIELD_WIDTH: f32 = 200.0;
const MAX_NAME_CHARS: usize = 200;

#[derive(Clone, Copy, PartialEq, Eq)]
enum SyllableField {
    Reading,
    InlineFx,
}

pub(super) struct SyllableEdit {
    field: SyllableField,
    line: LineId,
    syllables: (i32, i32),
    opened_with: String,
    input: Entity<InputState>,
    anchor: Bounds<Pixels>,
    _input_sub: Subscription,
}

fn fits_in_a_tag(text: &str) -> bool {
    text.chars().count() <= MAX_NAME_CHARS && !text.contains(['{', '}', '\\', '\n', '\r'])
}

/// The block's syllable that box `at` of the syllable bar shows, and its highlight when the box is one.
fn place_in(block: &KaraokeBlock, at: i32) -> Option<(usize, Option<usize>)> {
    let lead_in = block.syllables.first().is_some_and(|s| s.offset_cs > 0);
    let mut left = usize::try_from(at)
        .ok()?
        .checked_sub(usize::from(lead_in))?;
    for (i, syllable) in block.syllables.iter().enumerate() {
        if left <= syllable.highlights.len() {
            return Some((i, left.checked_sub(1)));
        }
        left -= 1 + syllable.highlights.len();
    }
    None
}

fn reading_at(block: &KaraokeBlock, at: i32) -> Option<&str> {
    let (syllable, highlight) = place_in(block, at)?;
    let syllable = &block.syllables[syllable];
    match highlight {
        Some(highlight) => syllable.highlights[highlight].reading.as_deref(),
        None => syllable.reading(),
    }
}

fn set_reading_at(block: &mut KaraokeBlock, at: i32, reading: Option<&str>) {
    let Some((syllable, highlight)) = place_in(block, at) else {
        return;
    };
    let syllable = &mut block.syllables[syllable];
    match highlight {
        Some(highlight) => {
            syllable.highlights[highlight].reading = reading.map(str::to_owned);
        }
        None => syllable.set_reading(reading),
    }
}

fn set_fx_at(block: &mut KaraokeBlock, (first, last): (i32, i32), name: Option<&str>) {
    let last = place_in(block, last);
    let first = place_in(block, first).or(last.map(|_| (0, None)));
    if let (Some((first, _)), Some((last, _))) = (first, last) {
        block.set_inline_fx(first, last, name);
    }
}

impl AudioPanelView {
    /// The height of the syllable bar and the readings row, in karaoke.
    pub(super) fn karaoke_rows(&self) -> Option<i32> {
        self.karaoke_mode
            .then(|| karaoke_rows_height(self.karaoke.readings_apart()))
    }

    /// The active line's karaoke block with the syllables as the bar shows them.
    fn shown_block(&self, cx: &App) -> Option<(LineId, KaraokeBlock)> {
        let session = shown_session(self.shell, cx)?;
        let line = self.live.active_id?;
        let document = session.read(cx).document();
        let mut block = HssBinding::of(document)?.karaoke_block(line)?.clone();
        let time = |ms: i32| DocumentTime::from_microseconds(i64::from(ms) * 1000);
        let start_ms = self.committed_start(cx);
        block.start = time(start_ms);
        block.end = time(self.selection_end_ms);
        block.set_source_text(&String::from_utf8_lossy(&self.karaoke.text_utf8(start_ms)));
        Some((line, block))
    }

    fn change_block(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut KaraokeBlock)) {
        let Some((_, mut block)) = self.shown_block(cx) else {
            return;
        };
        change(&mut block);
        let current = self.karaoke.current();
        self.karaoke.split(
            &KaraokeLine {
                text: block.source_text().encode_utf16().collect(),
                start_ms: self.committed_start(cx),
                end_ms: self.selection_end_ms,
            },
            false,
            &self.audio_settings.karaoke_split_rules(),
            &KaraokeCharClass::default(),
        );
        self.karaoke
            .set_current(current.min(self.karaoke.count() - 1));
        self.commit_karaoke(cx);
        cx.notify();
    }

    /// Gives the whole block the other of `\k` and `\kf`: a block has one tag kind.
    pub(super) fn switch_block_tag(&mut self, cx: &mut Context<Self>) {
        self.change_block(cx, |block| {
            block.tag = match block.tag {
                KaraokeTag::Kf => KaraokeTag::K,
                KaraokeTag::K | KaraokeTag::Ko => KaraokeTag::Kf,
            };
        });
    }

    pub(super) fn block_rows(&self, cx: &App) -> Vec<MenuItem> {
        if !self.karaoke.readings_apart() {
            return Vec::new();
        }
        let (first, last) = self.karaoke.selected();
        let row = |command: &'static str, label: &str| {
            MenuItem::literal(command, self.tr(label, cx)).enabled(true)
        };
        vec![
            MenuItem::from(row(CMD_READING, "audio-edit-reading").enabled(first == last)),
            MenuItem::Separator,
            MenuItem::from(row(CMD_SET_FX, "audio-set-inline-fx")),
            MenuItem::from(row(CMD_CLEAR_FX, "audio-clear-inline-fx")),
        ]
    }

    pub(super) fn run_block_row(
        &mut self,
        command: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        match command {
            CMD_READING => self.open_syllable_edit(SyllableField::Reading, window, cx),
            CMD_SET_FX => self.open_syllable_edit(SyllableField::InlineFx, window, cx),
            CMD_CLEAR_FX => {
                let selected = self.karaoke.selected();
                self.change_block(cx, |block| set_fx_at(block, selected, None));
            }
            _ => return false,
        }
        true
    }

    /// Takes the presses on the syllable bar and the readings row that only a `.hss` karaoke block has.
    pub(super) fn press_in_block_rows(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(bounds) = self.canvas_bounds.filter(|_| self.has_audio()) else {
            return false;
        };
        let at = event.position - bounds.origin;
        let (x, y) = (
            f32::from(at.x).floor() as i32,
            f32::from(at.y).floor() as i32,
        );
        let in_rows = self.karaoke.readings_apart()
            && self
                .karaoke_rows()
                .is_some_and(|rows| (0..rows).contains(&y));
        if !in_rows {
            return false;
        }
        let in_readings = y >= KARAOKE_ROW_HEIGHT;
        let syllable = self
            .karaoke
            .syllable_at(x, &self.view, self.selection_start_ms);
        let is_on_boundary = self.karaoke.boundary_at(x, &self.view) >= 0;
        match event.button {
            _ if syllable < 0 => false,
            MouseButton::Left if event.modifiers.shift && !(in_readings && is_on_boundary) => {
                self.karaoke.extend_selection(syllable);
                true
            }
            MouseButton::Left if in_readings && event.click_count == 2 => {
                self.karaoke.set_current(syllable);
                self.open_syllable_edit(SyllableField::Reading, window, cx);
                true
            }
            MouseButton::Left if in_readings && !is_on_boundary => {
                self.karaoke.set_current(syllable);
                true
            }
            MouseButton::Right => {
                let (first, last) = self.karaoke.selected();
                if !(first..=last).contains(&syllable) {
                    self.karaoke.set_current(syllable);
                }
                self.open_syllable_menu(event, window, cx);
                true
            }
            _ => false,
        }
    }

    fn open_syllable_menu(
        &self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let panel = cx.entity().downgrade();
        let menu = ContextMenuSpec::new(event.position, self.block_rows(cx)).on_activate(
            move |command, _, window, cx| {
                panel
                    .update(cx, |panel, cx| panel.run_block_row(command, window, cx))
                    .unwrap_or(false)
            },
        );
        show_context_menu(window, cx, menu);
    }

    fn open_syllable_edit(
        &mut self,
        field: SyllableField,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((line, block)) = self.shown_block(cx) else {
            return;
        };
        let syllables = self.karaoke.selected();
        let text = match field {
            SyllableField::Reading => reading_at(&block, syllables.0),
            SyllableField::InlineFx => {
                place_in(&block, syllables.0).and_then(|(at, _)| block.inline_fx_at(at))
            }
        };
        if place_in(&block, syllables.1).is_none() {
            return;
        }
        let text = text.unwrap_or_default().to_owned();
        let input = cx.new(|cx| {
            let mut state = InputState::new(window, cx)
                .default_value(text.clone())
                .validate(|text, _| fits_in_a_tag(text));
            state.select_all(window, cx);
            state
        });
        let input_sub = cx.subscribe(&input, |_, _, _: &InputEvent, cx| cx.notify());
        self.syllable_edit = Some(SyllableEdit {
            field,
            line,
            syllables,
            opened_with: text,
            input,
            anchor: self.boxes_bounds(syllables),
            _input_sub: input_sub,
        });
        cx.notify();
    }

    /// Where the readings of the syllables `first..=last` are in the window.
    fn boxes_bounds(&self, (first, last): (i32, i32)) -> Bounds<Pixels> {
        let start_ms = self.selection_start_ms;
        let (from, _) = self.karaoke.syllable_times(first, start_ms);
        let (_, to) = self.karaoke.syllable_times(last, start_ms);
        let width = self.view.width() as f32;
        let x = |ms: i32| self.view.x_at_ms(i64::from(ms)).clamp(0.0, width);
        let origin = self.canvas_bounds.map(|b| b.origin).unwrap_or_default();
        Bounds {
            origin: origin + point(px(x(from)), px(KARAOKE_ROW_HEIGHT as f32)),
            size: size(
                px((x(to) - x(from)).max(1.0)),
                px(READINGS_ROW_HEIGHT as f32),
            ),
        }
    }

    /// The panel's own keys are plain letters, which the open field needs.
    pub(super) fn is_typing_in_a_field(&self) -> bool {
        self.syllable_edit.is_some()
    }

    fn keep_syllable_edit(&mut self, cx: &mut Context<Self>) {
        let Some(edit) = self.syllable_edit.take() else {
            return;
        };
        cx.notify();
        if self.live.active_id != Some(edit.line) {
            return;
        }
        let text = edit.input.read(cx).value().to_string();
        if text == edit.opened_with {
            return;
        }
        let wanted = Some(text.as_str()).filter(|text| !text.is_empty());
        self.change_block(cx, |block| match edit.field {
            SyllableField::Reading => set_reading_at(block, edit.syllables.0, wanted),
            SyllableField::InlineFx => set_fx_at(block, edit.syllables, wanted),
        });
    }

    pub(super) fn syllable_edit_popover(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        if self
            .syllable_edit
            .as_ref()
            .is_some_and(|edit| self.live.active_id != Some(edit.line))
        {
            self.syllable_edit = None;
        }
        let edit = self.syllable_edit.as_ref()?;
        let title = match edit.field {
            SyllableField::Reading => "audio-reading",
            SyllableField::InlineFx => "audio-inline-fx",
        };
        let title = self.tr(title, cx);
        let button: SharedString = self.tr("audio-set", cx);
        let field_focus = edit.input.focus_handle(cx);
        let panel_focus = self.focus_handle.clone();
        let panel = cx.entity().downgrade();
        let (kept, clicked) = (panel.clone(), panel.clone());
        Some(
            Popover::new(
                ("syllable-edit", edit.input.entity_id()),
                Some(edit.anchor),
                title.clone(),
            )
            .show_title(true)
            .initial_focus(&field_focus)
            .on_keep(move |_, cx| {
                let _ = kept.update(cx, |panel, cx| panel.keep_syllable_edit(cx));
            })
            .on_revert(move |_, cx| {
                let _ = panel.update(cx, |panel, cx| {
                    panel.syllable_edit = None;
                    cx.notify();
                });
            })
            .child(
                div()
                    .w(px(FIELD_WIDTH))
                    .child(TextField::new("syllable-edit-text", &edit.input).aria_label(title)),
            )
            .child(div().flex().flex_row().justify_end().child(
                Button::new("syllable-edit-set", button).primary().on_click(
                    move |_, window, cx| {
                        let _ = clicked.update(cx, |panel, cx| panel.keep_syllable_edit(cx));
                        window.focus(&panel_focus, cx);
                    },
                ),
            )),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view::AudioPanelShared;
    use gpui::Keystroke;
    use hikari_audio_core::{DisplayAudio, ram_audio_store};
    use hikari_hss::{HssBlock, parse_hss};
    use hikari_shell::{WorkspaceEntity, WorkspaceHandle, install_shell_globals};
    use hikari_test_support::{run_headless, viewport};
    use std::sync::{Arc, Mutex};

    #[test]
    fn the_open_field_gets_the_letters_that_are_audio_keys() {
        run_headless(|session| async move {
            session.update(|cx| {
                install_shell_globals(cx);
                let workspace = cx.new(|_| WorkspaceEntity::new());
                cx.set_global(WorkspaceHandle(workspace.clone()));
                workspace.update(cx, |workspace, cx| {
                    let id = workspace.create_new(cx);
                    workspace.set_active(id, cx);
                });
            });
            let win = session
                .open_window(viewport(640, 240), |_, cx| {
                    let audio = DisplayAudio::new(48_000, 48_000, Some(ram_audio_store(1)));
                    let shared = AudioPanelShared {
                        audio: Arc::new(Mutex::new(Some(Arc::new(audio)))),
                        ..AudioPanelShared::default()
                    };
                    cx.new(|cx| AudioPanelView::new(shared, cx))
                })
                .await?;
            let _ = session.capture_frame(win)?;
            let input = session.update_window(win, |view, window, cx| {
                let panel = view.downcast::<AudioPanelView>().expect("the Audio panel");
                window.focus(&panel.focus_handle(cx), cx);
                panel.update(cx, |panel, cx| {
                    let x = Keystroke::parse("x").expect("a key");
                    assert!(panel.key_action(&x, cx).is_some());
                    let input = cx.new(|cx| InputState::new(window, cx));
                    panel.syllable_edit = Some(SyllableEdit {
                        field: SyllableField::Reading,
                        line: panel.live.active_id.expect("a line"),
                        syllables: (0, 0),
                        opened_with: String::new(),
                        input: input.clone(),
                        anchor: Bounds::default(),
                        _input_sub: cx.subscribe(&input, |_, _, _: &InputEvent, _| {}),
                    });
                    cx.notify();
                    input
                })
            })?;
            for _ in 0..3 {
                let _ = session.capture_frame(win)?;
            }
            session.update_window(win, |_, window, cx| {
                for key in ["x", "c", "z"] {
                    window.dispatch_keystroke(Keystroke::parse(key).expect("a key"), cx);
                }
                assert_eq!(input.read(cx).value().as_ref(), "xcz");
            })?;
            Ok(())
        })
        .expect("keys typed in the field");
    }

    #[test]
    fn boxes_of_the_bar_find_their_syllables_and_highlights() {
        let file = "HikariSub Source 1\nseed: a2b3c4d5\n\n[karaoke r6m2q4za] 1 3\nstyle: K\n~ 20 a|あ\n  + 50 |し\n~ 80 ta\n~ 100 no\n";
        let mut document = parse_hss(file.as_bytes()).document;
        let HssBlock::Karaoke(block) = &mut document.blocks[0] else {
            panic!("a karaoke block");
        };
        let places: Vec<_> = (0..6).map(|at| place_in(block, at)).collect();
        assert_eq!(
            places,
            [
                None,
                Some((0, None)),
                Some((0, Some(0))),
                Some((1, None)),
                Some((2, None)),
                None
            ]
        );
        assert_eq!(reading_at(block, 2), Some("し"));
        set_reading_at(block, 2, None);
        set_reading_at(block, 3, Some("た"));
        set_fx_at(block, (0, 3), Some("paint"));
        assert_eq!(
            block.source_text(),
            "{\\k20}{\\k30\\-paint}a|あ{\\k30}#{\\k20}ta|た{\\k100\\-}no"
        );
    }
}
