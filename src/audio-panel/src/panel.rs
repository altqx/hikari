use std::borrow::Cow;

use gpui::{App, AppContext, Entity, Window, px, size};
use hikari_shell::{
    DockPanelEntry, DockPlacement, I18nEntity, PanelDescriptor, PanelRegistration,
    PanelRegistrationStore,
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
        _window: &mut Window,
        cx: &mut App,
    ) -> DockPanelEntry {
        let meta = self.descriptor().to_dock_meta(i18n.read(cx).runtime());
        let shared = self.shared.clone();
        let i18n = i18n.clone();
        let entity = cx.new(|cx| AudioPanelView::with_i18n(shared, i18n, cx));
        DockPanelEntry::new(meta, entity)
    }
}

pub fn register_audio_panel(store: &mut PanelRegistrationStore, shared: AudioPanelShared) {
    store.register(AudioPanelRegistration::new(shared));
}

#[cfg(test)]
mod tests {

    use std::sync::{Arc, Mutex};
    use std::time::Instant;

    use gpui::AppContext;
    use hikari_ass::load_ass;
    use hikari_audio_core::{AudioMouseButton, AudioMouseType, DisplayAudio, ram_audio_store};
    use hikari_document::{DocumentSession, Selection, SubtitleDocument};
    use hikari_shell::{I18nEntity, PanelCatalog, PanelRegistrationStore, install_shell_globals};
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
                    panel.handle_canvas_mouse(
                        AudioMouseType::Press,
                        AudioMouseButton::Left,
                        120.0,
                        80.0,
                        false,
                        false,
                        cx,
                    );
                    panel.handle_canvas_mouse(
                        AudioMouseType::Release,
                        AudioMouseButton::Left,
                        120.0,
                        80.0,
                        false,
                        false,
                        cx,
                    );
                    panel.set_selection_ms(1200, 2800, cx);
                    assert!(panel.commit_current_timing(cx));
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
}
