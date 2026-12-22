use std::borrow::Cow;

use gpui::{App, AppContext, Entity, Window, px, size};
use hikari_shell::{
    DockPanelEntry, DockPlacement, I18nEntity, PanelDescriptor, PanelRegistration,
    PanelRegistrationStore, active_shell_window, note_window_panel, shell_window_of, window_value,
};

use crate::view::{AudioPanelShared, AudioPanelView};

pub const AUDIO_PANEL_ID: &str = "audio";

pub struct AudioPanelRegistration {
    shared: AudioPanelShared,
}

impl AudioPanelRegistration {
    pub fn new(shared: AudioPanelShared) -> Self {
        Self { shared }
    }
}

impl PanelRegistration for AudioPanelRegistration {
    fn descriptor(&self) -> PanelDescriptor {
        PanelDescriptor {
            name: Cow::Borrowed(AUDIO_PANEL_ID),
            title_ftl: Cow::Borrowed("audio-audio"),
            icon: Some(Cow::Borrowed("waveform")),
            preferred_placement: DockPlacement::Center,
            minimum_body_hint: size(px(320.0), px(140.0)),
            closable: true,
            floatable: true,
            allowed_in_sidebar: false,
            show_in_view_menu: true,
            toggle_command: Some(Cow::Borrowed("audio.toggle")),
        }
    }

    fn build_entry(
        &self,
        i18n: &Entity<I18nEntity>,
        window: &mut Window,
        cx: &mut App,
    ) -> DockPanelEntry {
        let meta = self.descriptor().to_dock_meta(i18n.read(cx).runtime());
        let shell = shell_window_of(window.window_handle().window_id(), cx)
            .unwrap_or_else(|| active_shell_window(cx));
        let own = window_value::<AudioPanelShared>(shell, cx);
        let shared = own.unwrap_or(&self.shared).clone();
        let i18n = i18n.clone();
        let entity = cx.new(|cx| AudioPanelView::in_window(shell, shared, i18n, cx));
        note_window_panel(&entity, window, cx);
        DockPanelEntry::new(meta, entity)
    }
}

pub fn register_audio_panel(store: &mut PanelRegistrationStore, shared: AudioPanelShared) {
    store.register(AudioPanelRegistration::new(shared));
}

#[cfg(test)]
mod tests {

    use std::collections::HashSet;
    use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::Instant;

    use gpui::{AppContext, Context};
    use hikari_ass::load_ass;
    use hikari_audio_core::{
        AudioMouse, AudioMouseButton, AudioMouseType, DisplayAudio, KaraokeMousePort,
        ram_audio_store,
    };
    use hikari_document::{ChangeState, DocumentSession, LineId, Selection, SubtitleDocument};
    use hikari_shell::{
        I18nEntity, PanelCatalog, PanelRegistrationStore, ShownLines, install_shell_globals,
    };
    use hikari_test_support::{run_headless, viewport};

    use super::*;
    use crate::spectrum_tiles::{MAX_CACHED_TILES, SPECTRUM_TILE_WIDTH};

    fn sine_audio(sample_rate: i32, seconds: i64) -> Arc<DisplayAudio> {
        let count = sample_rate as i64 * seconds;
        let audio = Arc::new(DisplayAudio::new(
            sample_rate,
            count,
            Some(ram_audio_store(1)),
        ));
        let mut chunk = vec![0i16; 4096];
        let mut written = 0i64;
        while written < count {
            let n = (count - written).min(chunk.len() as i64) as usize;
            for (i, sample) in chunk.iter_mut().take(n).enumerate() {
                let t = (written + i as i64) as f64 / f64::from(sample_rate);
                *sample = ((2.0 * std::f64::consts::PI * 440.0 * t).sin() * 24_000.0) as i16;
            }
            audio.append_frames(&chunk[..n], n as i64, 1);
            written += n as i64;
        }
        audio.finish();
        audio
    }

    #[test]
    fn audio_panel_registers_lazily_in_panel_registry() {
        run_headless(|session| async move {
            let shared = AudioPanelShared::default();
            session.update(|cx| {
                install_shell_globals(cx);
                let store = cx.global_mut::<PanelRegistrationStore>();
                register_audio_panel(store, shared.clone());
                let desc = store
                    .descriptor(AUDIO_PANEL_ID)
                    .expect("audio panel registered");
                assert_eq!(desc.name.as_ref(), AUDIO_PANEL_ID);
                assert_eq!(desc.title_ftl.as_ref(), "audio-audio");
                assert_eq!(desc.preferred_placement, DockPlacement::Center);
            });
            let win = session
                .open_window(viewport(400, 180), |window, cx| {
                    let catalog = PanelCatalog::new();
                    assert!(catalog.get(AUDIO_PANEL_ID).is_none());
                    let i18n = cx.new(|_| I18nEntity::bundled());
                    let registration = cx
                        .global::<PanelRegistrationStore>()
                        .get(AUDIO_PANEL_ID)
                        .cloned()
                        .expect("audio panel registered");
                    let entry = registration.build_entry(&i18n, window, cx);
                    assert_eq!(entry.meta().name, AUDIO_PANEL_ID);
                    catalog.insert(entry);
                    assert!(catalog.get(AUDIO_PANEL_ID).is_some());
                    cx.new(|cx| AudioPanelView::new(shared, cx))
                })
                .await?;
            let frame = session.capture_frame(win)?;
            assert_eq!((frame.width, frame.height), (400, 180));
            Ok(())
        })
        .expect("headless panel registration");
    }

    #[test]
    fn waveform_panel_renders_offscreen_pixels_and_synced_clock_cursor() {
        run_headless(|session| async move {
            let audio = sine_audio(48_000, 10);
            let shared = AudioPanelShared {
                audio: Arc::new(Mutex::new(Some(audio))),
                ..AudioPanelShared::default()
            };
            shared.clock.lock().unwrap().seek_ms(1200, Instant::now());
            let shared_for_win = shared.clone();
            let win = session
                .open_window(viewport(640, 200), |_, cx| {
                    cx.new(|cx| {
                        let mut view = AudioPanelView::new(shared_for_win, cx);
                        view.set_selection_ms(500, 2500, cx);
                        view
                    })
                })
                .await?;
            let frame = session.capture_frame(win)?;
            assert_eq!((frame.width, frame.height), (640, 200));
            let bg = frame.pixel(2, 40);
            let mut non_bg = 0usize;
            for y in 30..170 {
                for x in 0..640 {
                    if frame.pixel(x, y) != bg {
                        non_bg += 1;
                    }
                }
            }
            assert!(
                non_bg > 200,
                "expected rendered waveform/selection/cursor pixels, got {non_bg}"
            );
            Ok(())
        })
        .expect("headless waveform render");
    }

    #[test]
    fn spectrum_mode_renders_bgra_tiles_and_evicts_lru() {
        run_headless(|session| async move {
            let audio = sine_audio(48_000, 30);
            let total_samples = audio.sample_count();
            let shared = AudioPanelShared {
                audio: Arc::new(Mutex::new(Some(audio))),
                ..AudioPanelShared::default()
            };
            let win = session
                .open_window(viewport(640, 200), |_, cx| {
                    cx.new(|cx| {
                        let mut view = AudioPanelView::new(shared, cx);
                        view.set_spectrum_mode(true, cx);
                        view.set_zoom_percent(15, cx);
                        view
                    })
                })
                .await?;
            let _ = session.capture_frame(win)?;
            let spp = session.update_window(win, |view, _, cx| {
                let entity = view.downcast::<AudioPanelView>().expect("AudioPanelView");
                entity.read(cx).view_state().samples().max(1)
            })?;
            let tile_span = i64::from(SPECTRUM_TILE_WIDTH) * i64::from(spp);
            assert!(
                total_samples > (MAX_CACHED_TILES as i64 + 6) * tile_span,
                "clip too short for LRU test: total={total_samples}, tile_span={tile_span}"
            );
            for tile in 0..(MAX_CACHED_TILES + 6) {
                session.update_window(win, |view, _, cx| {
                    let entity = view.downcast::<AudioPanelView>().expect("AudioPanelView");
                    entity.update(cx, |panel, cx| {
                        panel.scroll_to_sample(tile as i64 * tile_span, cx);
                    });
                })?;
                let _ = session.capture_frame(win)?;
            }
            let (cached, dropped) = session.update_window(win, |view, _, cx| {
                let entity = view.downcast::<AudioPanelView>().expect("AudioPanelView");
                let panel = entity.read(cx);
                (panel.spectrum_cached_tiles(), panel.spectrum_dropped_tiles())
            })?;
            assert!(
                cached <= MAX_CACHED_TILES,
                "cached tiles {cached} exceeded {MAX_CACHED_TILES}"
            );
            assert!(
                dropped > 0,
                "expected LRU window.drop_image evictions after scrolling > {MAX_CACHED_TILES} tiles"
            );
            Ok(())
        })
        .expect("headless spectrum tiles render and evict");
    }

    #[test]
    fn spectrum_tiles_drop_when_leaving_spectrum_or_clearing_audio() {
        run_headless(|session| async move {
            let audio1 = sine_audio(48_000, 10);
            let audio2 = sine_audio(48_000, 10);
            let shared = AudioPanelShared {
                audio: Arc::new(Mutex::new(Some(audio1))),
                ..AudioPanelShared::default()
            };
            let win = session
                .open_window(viewport(640, 200), |_, cx| {
                    cx.new(|cx| {
                        let mut view = AudioPanelView::new(shared, cx);
                        view.set_spectrum_mode(true, cx);
                        view
                    })
                })
                .await?;
            let _ = session.capture_frame(win)?;
            let (cached0, dropped0) = session.update_window(win, |view, _, cx| {
                let entity = view.downcast::<AudioPanelView>().expect("AudioPanelView");
                let panel = entity.read(cx);
                (
                    panel.spectrum_cached_tiles(),
                    panel.spectrum_dropped_tiles(),
                )
            })?;
            assert!(cached0 > 0);

            session.update_window(win, |view, _, cx| {
                let entity = view.downcast::<AudioPanelView>().expect("AudioPanelView");
                entity.update(cx, |panel, cx| panel.set_spectrum_mode(false, cx));
            })?;
            let _ = session.capture_frame(win)?;
            let (cached1, dropped1) = session.update_window(win, |view, _, cx| {
                let entity = view.downcast::<AudioPanelView>().expect("AudioPanelView");
                let panel = entity.read(cx);
                (
                    panel.spectrum_cached_tiles(),
                    panel.spectrum_dropped_tiles(),
                )
            })?;
            assert_eq!(cached1, 0);
            assert!(dropped1 >= dropped0 + cached0);

            session.update_window(win, |view, _, cx| {
                let entity = view.downcast::<AudioPanelView>().expect("AudioPanelView");
                entity.update(cx, |panel, cx| panel.set_spectrum_mode(true, cx));
            })?;
            let _ = session.capture_frame(win)?;
            let cached2 = session.update_window(win, |view, _, cx| {
                let entity = view.downcast::<AudioPanelView>().expect("AudioPanelView");
                entity.read(cx).spectrum_cached_tiles()
            })?;
            assert!(cached2 > 0);

            session.update_window(win, |view, _, cx| {
                let entity = view.downcast::<AudioPanelView>().expect("AudioPanelView");
                entity.update(cx, |panel, cx| panel.set_audio(Some(audio2), cx));
            })?;
            let _ = session.capture_frame(win)?;
            let dropped2 = session.update_window(win, |view, _, cx| {
                let entity = view.downcast::<AudioPanelView>().expect("AudioPanelView");
                entity.read(cx).spectrum_dropped_tiles()
            })?;
            assert!(dropped2 >= dropped1 + cached2);

            session.update_window(win, |view, _, cx| {
                let entity = view.downcast::<AudioPanelView>().expect("AudioPanelView");
                entity.update(cx, |panel, cx| panel.set_audio(None, cx));
            })?;
            let _ = session.capture_frame(win)?;
            let (cached3, dropped3) = session.update_window(win, |view, _, cx| {
                let entity = view.downcast::<AudioPanelView>().expect("AudioPanelView");
                let panel = entity.read(cx);
                (
                    panel.spectrum_cached_tiles(),
                    panel.spectrum_dropped_tiles(),
                )
            })?;
            assert_eq!(cached3, 0);
            assert!(dropped3 > dropped2);
            Ok(())
        })
        .expect("headless spectrum tile drop on mode/source change");
    }

    #[test]
    fn karaoke_mode_renders_syllables_and_commits_timing_to_session() {
        run_headless(|session| async move {
            let script = "\
[Script Info]
ScriptType: v4.00+

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:01.00,0:00:03.00,Default,,0,0,0,,{\\k100}ka{\\k100}ra
";
            let mut doc_session = DocumentSession::new(
                SubtitleDocument::new(load_ass(script.as_bytes()).document),
                false,
            );
            let first_id = doc_session.document().lines().next().unwrap().id;
            doc_session.set_selection(Selection {
                active: Some(first_id),
                anchor: Some(first_id),
                extent: Some(first_id),
                selected: std::collections::BTreeSet::from([first_id]),
            });
            let doc_arc = Arc::new(Mutex::new(doc_session));
            let audio = sine_audio(48_000, 10);
            let shared = AudioPanelShared {
                audio: Arc::new(Mutex::new(Some(audio))),
                session: Some(Arc::clone(&doc_arc)),
                ..AudioPanelShared::default()
            };
            let win = session
                .open_window(viewport(640, 200), |_, cx| {
                    cx.new(|cx| {
                        let mut view = AudioPanelView::new(shared, cx);
                        view.set_karaoke_mode(true, cx);
                        view
                    })
                })
                .await?;
            let frame = session.capture_frame(win)?;
            assert_eq!((frame.width, frame.height), (640, 200));

            session.update_window(win, |view, _, cx| {
                let entity = view.downcast::<AudioPanelView>().expect("AudioPanelView");
                entity.update(cx, |panel, cx| {
                    assert_eq!(panel.karaoke().count(), 2);
                    let clicks =
                        [AudioMouseType::Press, AudioMouseType::Release].map(|kind| AudioMouse {
                            kind,
                            button: AudioMouseButton::Left,
                            x: 120,
                            y: 80,
                            left_held: kind == AudioMouseType::Press,
                            ..AudioMouse::default()
                        });
                    for click in clicks {
                        panel.handle_canvas_mouse(click, cx);
                    }
                    panel.set_selection_ms(1200, 2800, cx);
                    assert!(panel.commit_current_timing(cx));

                    panel.set_audio(None, cx);
                    for click in clicks {
                        panel.handle_canvas_mouse(click, cx);
                    }
                    panel.dispatch_audio_action("AUDIO_LEAD_IN", cx);
                    panel.dispatch_audio_action("AUDIO_COMMIT", cx);
                });
            })?;
            let guard = doc_arc.lock().unwrap();
            let line = guard.document().line(first_id).unwrap();
            assert_eq!(line.start.value.microseconds() / 1000, 1200);
            assert_eq!(line.end.value.microseconds() / 1000, 2800);
            Ok(())
        })
        .expect("headless karaoke mode");
    }

    fn two_line_document() -> (Arc<Mutex<DocumentSession>>, Vec<LineId>) {
        let script = "\
[Script Info]
ScriptType: v4.00+

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:01.00,0:00:03.00,Default,,0,0,0,,{\\k200}karaoke
Dialogue: 0,0:00:03.00,0:00:05.00,Default,,0,0,0,,Next
";
        let mut doc = DocumentSession::new(
            SubtitleDocument::new(load_ass(script.as_bytes()).document),
            false,
        );
        let ids: Vec<_> = doc.document().lines().map(|line| line.id).collect();
        doc.set_selection(Selection {
            active: Some(ids[0]),
            anchor: Some(ids[0]),
            extent: Some(ids[0]),
            selected: std::collections::BTreeSet::from([ids[0]]),
        });
        (Arc::new(Mutex::new(doc)), ids)
    }

    struct RecordedVideo(std::cell::RefCell<Vec<String>>, std::cell::Cell<bool>);

    impl crate::AudioPanelVideo for RecordedVideo {
        fn show_ms(&self, ms: i32, _: &mut gpui::App) {
            self.0.borrow_mut().push(format!("show {ms}"));
        }
        fn follow_ms(&self, _: i32, _: &mut gpui::App) {}
        fn is_playing(&self, _: &gpui::App) -> bool {
            self.1.get()
        }
        fn pause(&self, _: &mut gpui::App) {
            self.1.set(false);
            self.0.borrow_mut().push("pause".to_owned());
        }
    }

    #[test]
    fn waveform_mouse_moves_the_video_the_next_line_and_splits_syllables() {
        run_headless(|session| async move {
            let (doc, ids) = two_line_document();
            let shared = AudioPanelShared {
                audio: Arc::new(Mutex::new(Some(sine_audio(48_000, 10)))),
                session: Some(Arc::clone(&doc)),
                ..AudioPanelShared::default()
            };
            let win = session
                .open_window(viewport(640, 200), |_, cx| {
                    cx.new(|cx| {
                        let mut view = AudioPanelView::new(shared, cx);
                        view.select_active_line(cx);
                        view
                    })
                })
                .await?;
            session.capture_frame(win)?;
            session.update_window(win, |view, _, cx| {
                let entity = view.downcast::<AudioPanelView>().expect("AudioPanelView");
                let video = std::rc::Rc::new(RecordedVideo(
                    std::cell::RefCell::default(),
                    std::cell::Cell::new(true),
                ));
                cx.set_global(crate::AudioPanelVideoHandle(video.clone()));
                entity.update(cx, |panel, cx| {
                    let x_at = |panel: &AudioPanelView, ms| panel.view_state().x_at_ms(ms) as i32;
                    let press = |button, x, y| AudioMouse {
                        kind: AudioMouseType::Press,
                        button,
                        x,
                        y,
                        ..AudioMouse::default()
                    };

                    let x = x_at(panel, 2000);
                    let shown = panel.view_state().ms_at_x(i64::from(x));
                    panel.handle_canvas_mouse(press(AudioMouseButton::Middle, x, 60), cx);
                    panel.handle_canvas_mouse(
                        AudioMouse {
                            kind: AudioMouseType::DoubleClick,
                            ..press(AudioMouseButton::Middle, x, 60)
                        },
                        cx,
                    );
                    assert_eq!(
                        *video.0.borrow(),
                        [format!("show {shown}"), "pause".to_owned()]
                    );
                    assert_eq!(
                        panel.last_play_range().map(|r| (r.start, r.count)),
                        Some((48_000, 2 * 48_000))
                    );
                    panel.stop_playback(cx);

                    let (from, to) = (x_at(panel, 3000), x_at(panel, 2500));
                    let alt = |kind, x| AudioMouse {
                        kind,
                        alt: true,
                        left_held: kind != AudioMouseType::Release,
                        ..press(AudioMouseButton::Left, x, 60)
                    };
                    panel.handle_canvas_mouse(alt(AudioMouseType::Press, from), cx);
                    panel.handle_canvas_mouse(alt(AudioMouseType::Move, to), cx);
                    panel.handle_canvas_mouse(alt(AudioMouseType::Release, to), cx);
                    {
                        let doc = doc.lock().unwrap();
                        let next = doc.document().line(ids[1]).unwrap();
                        let end = i64::from(panel.selection_end_ms());
                        assert!((2400..2600).contains(&end), "dragged the end to {end}");
                        assert_eq!(next.start.value.microseconds() / 1000, end);
                    }

                    panel.set_auto_commit(false);
                    panel.set_karaoke_mode(true, cx);
                    let split_x = (x_at(panel, 1000)..x_at(panel, 2500))
                        .find(|&x| {
                            let hover = AudioMouse {
                                x,
                                y: 10,
                                ..AudioMouse::default()
                            };
                            panel.handle_canvas_mouse(hover, cx).split_target
                                && panel.karaoke().character() == 2
                        })
                        .expect("a split point between the letters");
                    panel.handle_canvas_mouse(press(AudioMouseButton::Left, split_x, 10), cx);
                    assert_eq!(panel.karaoke().count(), 2);
                    let doc = doc.lock().unwrap();
                    let written = String::from_utf8_lossy(doc.draft_text().unwrap()).into_owned();
                    assert!(written.contains("}ka{\\k"), "{written}");
                    assert_eq!(
                        doc.document().line(ids[0]).unwrap().text,
                        b"{\\k200}karaoke"
                    );
                });
            })?;
            Ok(())
        })
        .expect("headless waveform mouse");
    }

    #[test]
    fn a_moved_shortcut_replaces_the_default_one() {
        use gpui::Keystroke;
        use hikari_shell::{HotkeyKey, HotkeyWindow, KeymapHandle, hotkey_id_of};

        run_headless(|session| async move {
            session.update(install_shell_globals);
            let (doc, _) = two_line_document();
            let shared = AudioPanelShared {
                audio: Arc::new(Mutex::new(Some(sine_audio(48_000, 10)))),
                session: Some(doc),
                ..AudioPanelShared::default()
            };
            let win = session
                .open_window(viewport(640, 200), |_, cx| {
                    cx.new(|cx| AudioPanelView::new(shared, cx))
                })
                .await?;
            session.update_window(win, |view, window, cx| {
                let entity = view.downcast::<AudioPanelView>().expect("AudioPanelView");
                let mut runs = |key: &'static str, cx: &mut App| {
                    let key = Keystroke::parse(key).expect("key");
                    entity.update(cx, |panel, cx| {
                        panel.handle_keystroke(HotkeyWindow::Audio, &key, Some(&mut *window), cx)
                    })
                };
                assert_eq!((runs("c", cx), runs("f9", cx)), (true, false));

                let keymap = cx.global::<KeymapHandle>().0.clone();
                keymap.update(cx, |keymap, cx| {
                    let lead_in = HotkeyKey {
                        id: hotkey_id_of("AUDIO_LEAD_IN").expect("lead-in"),
                        window: HotkeyWindow::Audio,
                    };
                    let mut map = keymap.hotkey_map().clone();
                    map.get_mut(&lead_in).expect("bound by default").accel = "F9".to_owned();
                    keymap.apply_hotkey_map(map, cx);
                });
                assert_eq!((runs("c", cx), runs("f9", cx)), (false, true));
            })?;
            Ok(())
        })
        .expect("moved shortcut");
    }

    const SILENT: i64 = i64::MIN;

    #[derive(Default)]
    struct FakeOutput {
        playing: AtomicBool,
        position_ms: AtomicI64,
    }

    impl crate::AudioOutputControl for FakeOutput {
        fn play(&self, _: i64, _: i64, _: f64, _: f64) -> u64 {
            self.playing.store(true, Ordering::Relaxed);
            1
        }
        fn play_clip(&self, _: Arc<DisplayAudio>, _: f64) -> u64 {
            0
        }
        fn stop(&self) {
            self.playing.store(false, Ordering::Relaxed);
        }
        fn set_end(&self, _: i64) {}
        fn set_volume(&self, _: f64) {}
        fn set_speed(&self, _: f64) {}
        fn current_play(&self) -> Option<u64> {
            self.playing.load(Ordering::Relaxed).then_some(1)
        }
        fn position_ms(&self) -> Option<i64> {
            let heard = self.position_ms.load(Ordering::Relaxed);
            (heard != SILENT).then_some(heard)
        }
    }

    #[test]
    fn playback_stops_after_the_end_of_the_range() {
        run_headless(|session| async move {
            session.update(install_shell_globals);
            let (doc, _) = two_line_document();
            let shared = AudioPanelShared {
                audio: Arc::new(Mutex::new(Some(sine_audio(48_000, 10)))),
                session: Some(doc),
                ..AudioPanelShared::default()
            };
            let clock = Arc::clone(&shared.clock);
            let output = Arc::new(FakeOutput::default());
            let player = Arc::clone(&output);
            session.update(|cx| cx.set_global(crate::AudioPanelPlayer(player)));
            let win = session
                .open_window(viewport(640, 200), |_, cx| {
                    cx.new(|cx| {
                        let mut view = AudioPanelView::new(shared, cx);
                        view.select_active_line(cx);
                        view
                    })
                })
                .await?;
            session.capture_frame(win)?;
            session.update_window(win, |view, _, cx| {
                let entity = view.downcast::<AudioPanelView>().expect("AudioPanelView");
                entity.update(cx, |panel, cx| {
                    panel.dispatch_audio_action("AUDIO_PLAY_LINE", cx);
                    let at = |panel: &mut AudioPanelView, ms| {
                        output.position_ms.store(ms, Ordering::Relaxed);
                        panel.follow_output(cx);
                        let clock = clock.lock().unwrap();
                        (clock.is_playing(), clock.anchor_ms())
                    };
                    assert_eq!(at(panel, SILENT), (true, 1_000));
                    assert_eq!(at(panel, 2_500), (true, 2_500));
                    assert_eq!(at(panel, SILENT), (true, 2_500));
                    assert_eq!(at(panel, 3_100), (true, 3_000));
                    assert_eq!(at(panel, 3_200), (false, 3_000));
                    assert!(!output.playing.load(Ordering::Relaxed));
                });
            })?;
            Ok(())
        })
        .expect("end of the range");
    }

    #[test]
    fn next_steps_through_syllables_and_default_timing_sets_the_next_line() {
        run_headless(|session| async move {
            let (doc, ids) = two_line_document();
            let shared = AudioPanelShared {
                audio: Arc::new(Mutex::new(Some(sine_audio(48_000, 10)))),
                session: Some(Arc::clone(&doc)),
                ..AudioPanelShared::default()
            };
            let win = session
                .open_window(viewport(640, 200), |_, cx| {
                    cx.new(|cx| {
                        let mut view = AudioPanelView::new(shared, cx);
                        view.select_active_line(cx);
                        view
                    })
                })
                .await?;
            session.capture_frame(win)?;
            session.update_window(win, |view, _, cx| {
                let entity = view.downcast::<AudioPanelView>().expect("AudioPanelView");
                entity.update(cx, |panel, cx| {
                    let active = || doc.lock().unwrap().selection().active;
                    panel.set_karaoke_mode(true, cx);
                    assert!(panel.karaoke_mut().split_at(0, 2000, 1000));
                    assert!(panel.dispatch_audio_action("AUDIO_NEXT", cx));
                    assert_eq!((active(), panel.karaoke().current()), (Some(ids[0]), 1));
                    assert_eq!(
                        panel.last_play_range().map(|r| (r.start, r.count)),
                        Some((96_000, 48_000))
                    );
                    assert!(panel.dispatch_audio_action("AUDIO_NEXT", cx));
                    assert_eq!(active(), Some(ids[1]));

                    panel.set_karaoke_mode(false, cx);
                    assert!(panel.dispatch_audio_action("AUDIO_PREVIOUS", cx));
                    assert_eq!(active(), Some(ids[0]));
                    assert!(panel.dispatch_audio_action("AUDIO_COMMIT_DEFAULT", cx));
                });
            })?;
            let doc = doc.lock().unwrap();
            let next = doc.document().line(ids[1]).unwrap();
            assert_eq!(doc.selection().active, Some(ids[1]));
            assert_eq!(next.start.value.microseconds(), 3_000_000);
            assert_eq!(next.end.value.microseconds(), 8_000_000);
            Ok(())
        })
        .expect("headless syllable steps");
    }

    struct GridFilter(HashSet<LineId>);

    impl gpui::Global for GridFilter {}

    #[test]
    fn lines_the_grid_filter_hides_are_stepped_over() {
        run_headless(|session| async move {
            session.update(install_shell_globals);
            let script = "\
[Script Info]
ScriptType: v4.00+

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,Shown
Dialogue: 0,0:00:02.00,0:00:03.00,Default,,0,0,0,,Hidden
Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,Shown too
";
            let document = SubtitleDocument::new(load_ass(script.as_bytes()).document);
            let mut doc = DocumentSession::new(document, false);
            let ids: Vec<_> = doc.document().lines().map(|line| line.id).collect();
            doc.set_selection(Selection {
                active: Some(ids[0]),
                anchor: Some(ids[0]),
                extent: Some(ids[0]),
                selected: std::collections::BTreeSet::from([ids[0]]),
            });
            let doc = Arc::new(Mutex::new(doc));
            let shared = AudioPanelShared {
                audio: Arc::new(Mutex::new(Some(sine_audio(48_000, 10)))),
                session: Some(Arc::clone(&doc)),
                ..AudioPanelShared::default()
            };
            let win = session
                .open_window(viewport(640, 200), |_, cx| {
                    cx.new(|cx| AudioPanelView::new(shared, cx))
                })
                .await?;
            session.capture_frame(win)?;
            session.update_window(win, |view, _, cx| {
                cx.set_global(GridFilter(HashSet::from([ids[0], ids[2]])));
                cx.set_global(ShownLines(|cx| Some(cx.global::<GridFilter>().0.clone())));
                let entity = view.downcast::<AudioPanelView>().expect("AudioPanelView");
                entity.update(cx, |panel, cx| {
                    let active = || doc.lock().unwrap().selection().active;
                    panel.select_active_line(cx);
                    assert!(panel.dispatch_audio_action("AUDIO_NEXT", cx));
                    assert_eq!(active(), Some(ids[2]));
                    assert!(panel.dispatch_audio_action("AUDIO_PREVIOUS", cx));
                    assert_eq!(active(), Some(ids[0]));
                    panel.set_selection_ms(1_000, 1_800, cx);
                    assert!(panel.commit_timing(true, cx));
                    assert_eq!(active(), Some(ids[2]));
                });
            })?;
            let doc = doc.lock().unwrap();
            let changes: Vec<_> = doc
                .document()
                .lines()
                .map(|l| doc.change_state(l))
                .collect();
            let unchanged = ChangeState::Unchanged;
            assert_eq!(changes, [ChangeState::Modified, unchanged, unchanged]);
            Ok(())
        })
        .expect("headless grid filter");
    }

    #[test]
    fn settings_changes_apply_live_across_audio_panel_behaviors() {
        use gpui::Keystroke;
        use hikari_audio_core::{
            KaraokeTapMode, PlayMode, SpectrumCurve, TimingKeysEverywhere,
            playback_volume_from_slider,
        };
        use hikari_seams::Timecodes;
        use hikari_settings::{Defaults, SettingValue, ids};
        use hikari_shell::{HotkeyWindow, KeymapEntity, SettingsEntity, SettingsHandle};

        let keymap = KeymapEntity::with_defaults();
        let play_key = Keystroke::parse("s").expect("valid keystroke");
        let arrow = Keystroke::parse("left").expect("valid keystroke");
        assert_eq!(
            crate::resolve_audio_action_with_policy(
                &keymap,
                HotkeyWindow::Video,
                &play_key,
                TimingKeysEverywhere::Never,
                true,
                false,
            ),
            None
        );
        assert!(
            crate::resolve_audio_action_with_policy(
                &keymap,
                HotkeyWindow::Video,
                &play_key,
                TimingKeysEverywhere::InTimingLayout,
                true,
                false,
            )
            .is_some()
        );
        assert_eq!(
            crate::resolve_audio_action_with_policy(
                &keymap,
                HotkeyWindow::Video,
                &play_key,
                TimingKeysEverywhere::InTimingLayout,
                false,
                false,
            ),
            None
        );
        assert!(
            crate::resolve_audio_action_with_policy(
                &keymap,
                HotkeyWindow::Video,
                &play_key,
                TimingKeysEverywhere::Always,
                false,
                false,
            )
            .is_some()
        );
        assert_eq!(
            crate::resolve_audio_action_with_policy(
                &keymap,
                HotkeyWindow::Video,
                &arrow,
                TimingKeysEverywhere::Always,
                true,
                false,
            ),
            None
        );
        assert_eq!(
            crate::resolve_audio_action_with_policy(
                &keymap,
                HotkeyWindow::Editor,
                &play_key,
                TimingKeysEverywhere::Always,
                true,
                true,
            ),
            None
        );

        run_headless(|session| async move {
            let script = "\
[Script Info]
ScriptType: v4.00+

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:01.00,0:00:03.00,Default,,0,0,0,,{\\k150}long{\\k50}short
Dialogue: 0,0:00:00.00,0:00:00.00,Default,,0,0,0,,dreams
";
            let mut doc_session = DocumentSession::new(
                SubtitleDocument::new(load_ass(script.as_bytes()).document),
                false,
            );
            let first_id = doc_session.document().lines().next().unwrap().id;
            doc_session.set_selection(Selection {
                active: Some(first_id),
                anchor: Some(first_id),
                extent: Some(first_id),
                selected: std::collections::BTreeSet::from([first_id]),
            });
            let doc_arc = Arc::new(Mutex::new(doc_session));
            let audio = sine_audio(48_000, 15);
            let shared = AudioPanelShared {
                audio: Arc::new(Mutex::new(Some(audio))),
                session: Some(Arc::clone(&doc_arc)),
                ..AudioPanelShared::default()
            };
            shared
                .timeline
                .lock()
                .unwrap()
                .set_timecodes(Timecodes::Cfr {
                    fps_num: 25,
                    fps_den: 1,
                    frame_count: 1000,
                });

            let settings = session.update(|cx| {
                let s = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
                cx.set_global(SettingsHandle(s.clone()));
                s
            });

            let win = session
                .open_window(viewport(640, 200), |_, cx| {
                    cx.new(|cx| {
                        let mut view = AudioPanelView::new(shared, cx);
                        view.set_spectrum_mode(true, cx);
                        view.set_karaoke_mode(true, cx);
                        view.set_selection_ms(1000, 3000, cx);
                        view
                    })
                })
                .await?;
            let _ = session.capture_frame(win)?;

            let cached_before = session.update_window(win, |view, _, cx| {
                let entity = view.downcast::<AudioPanelView>().expect("AudioPanelView");
                entity.read(cx).spectrum_cached_tiles()
            })?;
            assert!(cached_before > 0);

            session.update(|cx| {
                settings.update(cx, |s, cx| {
                    s.set(ids::AUDIO_AUTO_FOCUS, SettingValue::Bool(false), cx)
                        .unwrap();
                    s.set(ids::AUDIO_DEFAULT_DURATION, SettingValue::Int(2400), cx)
                        .unwrap();
                    s.set(
                        ids::AUDIO_DONT_PLAY_WHEN_LINE_CHANGES,
                        SettingValue::Bool(true),
                        cx,
                    )
                    .unwrap();
                    s.set(ids::AUDIO_DRAW_KEYFRAMES, SettingValue::Bool(false), cx)
                        .unwrap();
                    s.set(
                        ids::AUDIO_DRAW_SECONDARY_LINES,
                        SettingValue::Bool(false),
                        cx,
                    )
                    .unwrap();
                    s.set(
                        ids::AUDIO_DRAW_SELECTION_BACKGROUND,
                        SettingValue::Bool(false),
                        cx,
                    )
                    .unwrap();
                    s.set(ids::AUDIO_DRAW_TIME_CURSOR, SettingValue::Bool(false), cx)
                        .unwrap();
                    s.set(
                        ids::AUDIO_DRAW_VIDEO_POSITION,
                        SettingValue::Bool(false),
                        cx,
                    )
                    .unwrap();
                    s.set(
                        ids::AUDIO_INACTIVE_LINES_DISPLAY_MODE,
                        SettingValue::Int(2),
                        cx,
                    )
                    .unwrap();
                    s.set(ids::AUDIO_KARAOKE_KF_THRESHOLD, SettingValue::Int(120), cx)
                        .unwrap();
                    s.set(
                        ids::AUDIO_KARAOKE_MOVE_ON_CLICK,
                        SettingValue::Bool(true),
                        cx,
                    )
                    .unwrap();
                    s.set(ids::AUDIO_LEAD_IN_VALUE, SettingValue::Int(350), cx)
                        .unwrap();
                    s.set(ids::AUDIO_LEAD_OUT_VALUE, SettingValue::Int(450), cx)
                        .unwrap();
                    s.set(
                        ids::AUDIO_LINE_BOUNDARIES_THICKNESS,
                        SettingValue::Int(4),
                        cx,
                    )
                    .unwrap();
                    s.set(
                        ids::AUDIO_LOCK_SCROLL_ON_CURSOR,
                        SettingValue::Bool(false),
                        cx,
                    )
                    .unwrap();
                    s.set(ids::AUDIO_MARK_PLAY_TIME, SettingValue::Int(600), cx)
                        .unwrap();
                    s.set(ids::AUDIO_SNAP_TO_KEYFRAMES, SettingValue::Bool(true), cx)
                        .unwrap();
                    s.set(ids::AUDIO_SNAP_TO_OTHER_LINES, SettingValue::Bool(true), cx)
                        .unwrap();
                    s.set(ids::AUDIO_SPECTRUM_CURVE, SettingValue::Int(2), cx)
                        .unwrap();
                    s.set(ids::AUDIO_TIMING_KEYS_EVERYWHERE, SettingValue::Int(2), cx)
                        .unwrap();
                    s.set(ids::AUDIO_VERTICAL_ZOOM, SettingValue::Int(68), cx)
                        .unwrap();
                    s.set(ids::AUDIO_VOLUME, SettingValue::Int(30), cx).unwrap();
                    s.set(ids::AUDIO_LINK, SettingValue::Bool(true), cx)
                        .unwrap();
                    s.set(ids::AUDIO_SYNC_VIDEO, SettingValue::Bool(true), cx)
                        .unwrap();
                    s.set(ids::AUDIO_TAP_HOLD, SettingValue::Bool(false), cx)
                        .unwrap();
                    s.set(ids::AUDIO_ONSET_SNAP, SettingValue::Bool(true), cx)
                        .unwrap();
                    s.set(
                        ids::AUDIO_PLAY_AROUND,
                        SettingValue::Text("AUDIO_PLAY_500MS_AFTER".to_owned()),
                        cx,
                    )
                    .unwrap();
                    s.set(
                        ids::AUDIO_PANEL_CONTROLS,
                        SettingValue::List(vec!["playAround".to_owned(), "syncVideo".to_owned()]),
                        cx,
                    )
                    .unwrap();
                });
            });
            let _ = session.capture_frame(win)?;

            session.update_window(win, |view, _, cx| {
                let entity = view.downcast::<AudioPanelView>().expect("AudioPanelView");
                entity.update(cx, |panel, cx| {
                    assert!(!panel.audio_settings().auto_focus);
                    assert_eq!(panel.audio_settings().default_duration_ms, 2400);
                    assert_eq!(panel.audio_settings().mark_play_time_ms, 600);
                    assert!(panel.audio_settings().karaoke_move_on_click);
                    assert!(!panel.audio_settings().lock_scroll_on_cursor);
                    assert_eq!(
                        panel.audio_settings().spectrum_curve,
                        SpectrumCurve::Logarithmic
                    );
                    assert_eq!(
                        panel.audio_settings().timing_keys_everywhere,
                        TimingKeysEverywhere::Always
                    );
                    assert!(!panel.display_options().draw_keyframes);
                    assert!(!panel.display_options().draw_second_boundaries);
                    assert!(!panel.display_options().draw_selection_background);
                    assert!(!panel.display_options().draw_time_cursor);
                    assert!(!panel.display_options().draw_video_position);
                    assert_eq!(panel.display_options().inactive_lines, 2);
                    assert_eq!(panel.display_options().line_boundary_width, 4);
                    assert!(panel.timing_options().snap_to_keyframes);
                    assert!(panel.timing_options().snap_to_other_lines);
                    assert!(panel.timing_options().dont_play_when_line_changes);
                    assert!(panel.spectrum_dropped_tiles() >= cached_before);

                    assert!(panel.dispatch_audio_action("AUDIO_KARAOKE_KF", cx));
                    let kf_text = String::from_utf16_lossy(&panel.karaoke().text(1000));
                    assert!(kf_text.contains("\\kf150"), "expected \\kf150 in {kf_text}");
                    assert!(kf_text.contains("\\k50"), "expected \\k50 in {kf_text}");

                    assert!(panel.dispatch_audio_action("AUDIO_LEAD_IN", cx));
                    assert!(panel.dispatch_audio_action("AUDIO_LEAD_OUT", cx));
                    let mut played = |mode, cx: &mut Context<AudioPanelView>| {
                        assert!(panel.play_mode(mode, cx));
                        panel.last_play_range().map(|r| (r.start, r.count))
                    };
                    assert_eq!(played(PlayMode::Line, cx), Some((650 * 48, 2800 * 48)));
                    assert_eq!(
                        played(PlayMode::Selection, cx),
                        Some((1000 * 48, 1500 * 48))
                    );

                    panel.stop_playback(cx);
                    assert!(panel.step_active_line(1, cx));
                    assert_eq!(panel.karaoke().current(), 2);
                    assert!(panel.step_active_line(1, cx));
                    assert!(!panel.shared().clock.lock().unwrap().is_playing());
                    assert!(panel.play_mode(PlayMode::Line, cx));
                    assert_eq!(panel.last_play_range().map(|r| r.count), Some(2400 * 48));

                    assert!(panel.is_linked());
                    assert!(
                        (panel.playback_volume() - f64::from(playback_volume_from_slider(68)))
                            .abs()
                            < f64::EPSILON
                    );
                    assert_eq!(panel.karaoke_tap().mode(), KaraokeTapMode::Press);
                    assert_eq!(
                        panel.visible_panel_controls(),
                        &["playAround".to_owned(), "syncVideo".to_owned()]
                    );
                    assert!(panel.play_around(cx));
                    assert_eq!(
                        panel.last_play_range().map(|r| (r.start, r.count)),
                        Some((5850 * 48, 500 * 48))
                    );
                });
            })?;
            Ok(())
        })
        .expect("headless live audio settings");
    }

    #[test]
    fn audio_timing_workflow_commits_appends_navigates_and_undo_redos() {
        use gpui::Keystroke;
        use hikari_shell::HotkeyWindow;

        run_headless(|session| async move {
            let script = "\
[Script Info]
ScriptType: v4.00+

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,One
Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,Two
Dialogue: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,Three
";
            let mut doc_session = DocumentSession::new(
                SubtitleDocument::new(load_ass(script.as_bytes()).document),
                false,
            );
            let first_id = doc_session.document().lines().next().unwrap().id;
            doc_session.set_selection(Selection {
                active: Some(first_id),
                anchor: Some(first_id),
                extent: Some(first_id),
                selected: std::collections::BTreeSet::from([first_id]),
            });
            let doc_arc = Arc::new(Mutex::new(doc_session));
            let blank_count = 48_000i64 * 15;
            let blank_audio = Arc::new(DisplayAudio::new(
                48_000,
                blank_count,
                Some(ram_audio_store(1)),
            ));
            let zeros = vec![0i16; 4096];
            let mut written = 0i64;
            while written < blank_count {
                let n = (blank_count - written).min(zeros.len() as i64) as usize;
                blank_audio.append_frames(&zeros[..n], n as i64, 1);
                written += n as i64;
            }
            blank_audio.finish();

            let shared = AudioPanelShared {
                audio: Arc::new(Mutex::new(Some(blank_audio))),
                session: Some(Arc::clone(&doc_arc)),
                ..AudioPanelShared::default()
            };
            session.update(install_shell_globals);
            let win = session
                .open_window(viewport(640, 200), |_, cx| {
                    cx.new(|cx| AudioPanelView::new(shared, cx))
                })
                .await?;
            let _ = session.capture_frame(win)?;

            let key_c = Keystroke::parse("c").expect("c");
            let key_v = Keystroke::parse("v").expect("v");
            let key_enter = Keystroke::parse("enter").expect("enter");
            let key_z = Keystroke::parse("z").expect("z");
            let key_right = Keystroke::parse("right").expect("right");
            let key_b = Keystroke::parse("b").expect("b");

            session.update_window(win, |view, window, cx| {
                let entity = view.downcast::<AudioPanelView>().expect("AudioPanelView");
                entity.update(cx, |panel, cx| {
                    for _ in 0..3 {
                        assert!(panel.handle_keystroke(
                            HotkeyWindow::Audio,
                            &key_c,
                            Some(window),
                            cx
                        ));
                        assert!(panel.handle_keystroke(
                            HotkeyWindow::Audio,
                            &key_v,
                            Some(window),
                            cx
                        ));
                        assert!(panel.handle_keystroke(
                            HotkeyWindow::Audio,
                            &key_enter,
                            Some(window),
                            cx
                        ));
                    }
                    assert!(panel.handle_keystroke(HotkeyWindow::Audio, &key_z, Some(window), cx));
                    assert!(panel.handle_keystroke(HotkeyWindow::Audio, &key_z, Some(window), cx));
                    assert!(panel.handle_keystroke(
                        HotkeyWindow::Audio,
                        &key_right,
                        Some(window),
                        cx
                    ));
                    assert!(panel.handle_keystroke(HotkeyWindow::Audio, &key_b, Some(window), cx));
                    assert_eq!(panel.selection_start_ms(), 4800);
                    assert_eq!(panel.selection_end_ms(), 6300);
                    assert!(!panel.is_modified());
                    assert_eq!(
                        panel.last_play_range().map(|r| (r.start, r.count)),
                        Some((4800 * 48, 1500 * 48))
                    );
                });
            })?;

            let mut guard = doc_arc.lock().unwrap();
            let lines: Vec<_> = guard.document().lines().collect();
            assert_eq!(lines.len(), 4);
            assert_eq!(lines[0].start.value.microseconds() / 1000, 800);
            assert_eq!(lines[0].end.value.microseconds() / 1000, 2300);
            assert_eq!(lines[1].start.value.microseconds() / 1000, 2800);
            assert_eq!(lines[1].end.value.microseconds() / 1000, 4300);
            assert_eq!(lines[2].start.value.microseconds() / 1000, 4800);
            assert_eq!(lines[2].end.value.microseconds() / 1000, 6300);
            assert_eq!(lines[3].start.value.microseconds() / 1000, 6300);
            assert_eq!(lines[3].end.value.microseconds() / 1000, 11300);
            assert!(lines[3].text.is_empty());

            let active = guard
                .selection()
                .active
                .and_then(|id| guard.document().line(id))
                .expect("active line");
            assert_eq!(active.text, b"Three");

            let steps = guard.history_steps();
            assert_eq!(steps.len(), 8);
            assert_eq!(steps[1].name, b"Changing time on audio spectrum");
            assert_eq!(steps[2].name, b"Changing time on audio spectrum");
            assert_eq!(steps[5].name, b"Changing time on audio spectrum");
            assert_eq!(steps[7].name, b"Adding a new line");

            assert!(guard.undo());
            assert_eq!(guard.document().lines().count(), 3);
            assert!(guard.undo());
            assert_eq!(
                guard
                    .document()
                    .lines()
                    .nth(2)
                    .unwrap()
                    .end
                    .value
                    .microseconds()
                    / 1000,
                6000
            );
            assert!(guard.redo());
            assert!(guard.redo());
            assert_eq!(guard.document().lines().count(), 4);
            Ok(())
        })
        .expect("headless audio timing workflow");
    }
}
