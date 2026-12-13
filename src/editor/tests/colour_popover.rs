#![forbid(unsafe_code)]

use std::collections::BTreeSet;
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

use gpui::{App, AppContext as _, Entity, Focusable as _, TestAppContext, VisualTestContext};
use hikari_ass::load_ass;
use hikari_document::{Selection, SubtitleDocument};
use hikari_editor::{
    ColourMode, ColourPopoverField, EditorPanel, ScreenSamplerFactoryGlobal, bind_ass_input_keys,
    register_editor_panel,
};
use hikari_editor_core::{
    PointerButton, PointerButtons, PointerEventKind, SAMPLE_GRID_SIZE, ScreenPoint, ScreenRect,
    ScreenSamplerBackend, ScreenSamplerRoute, TagColour, hsl_to_hsv, hsl_to_rgb, route_for,
};
use hikari_settings::{Defaults, WindowId, ids};
use hikari_shell::{
    EditorFocusEntity, EditorFocusHandle, I18nEntity, I18nHandle, InlineOverlayHandle,
    InlineOverlayHost, MediaSessionEntity, MediaSessionHandle, SettingsEntity, SettingsHandle,
    SharedSessionEntity, SharedSessionHandle, WorkspaceEntity, WorkspaceHandle,
    install_shell_globals,
};
use hikari_subtitle::SubtitleFormat;

const EPISODE_ASS: &str = "\
[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Arial,20,&H00FFFFFF,&H000000FF,&H00FFFFFF,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,first
Dialogue: 0,0:00:02.00,0:00:03.00,Default,,0,0,0,,second
";

type PatchSource = Arc<dyn Fn(ScreenPoint) -> [[TagColour; SAMPLE_GRID_SIZE]; SAMPLE_GRID_SIZE]>;

struct MockSamplerBackend {
    platform: String,
    wayland_session: bool,
    portal_available: bool,
    source: PatchSource,
    portal_requests: Arc<AtomicUsize>,
}

impl MockSamplerBackend {
    fn grab(fill: TagColour, top_left: Option<TagColour>) -> Self {
        let source: PatchSource = Arc::new(move |_| {
            let mut patch = [[fill; SAMPLE_GRID_SIZE]; SAMPLE_GRID_SIZE];
            if let Some(tl) = top_left {
                patch[0][0] = tl;
            }
            patch
        });
        Self {
            platform: "xcb".to_owned(),
            wayland_session: false,
            portal_available: false,
            source,
            portal_requests: Arc::new(AtomicUsize::new(0)),
        }
    }

    fn with_portal_counter(mut self, counter: Arc<AtomicUsize>) -> Self {
        self.portal_requests = counter;
        self
    }
}

impl ScreenSamplerBackend for MockSamplerBackend {
    fn platform_name(&self) -> &str {
        &self.platform
    }

    fn is_wayland_session(&self) -> bool {
        self.wayland_session
    }

    fn portal_offers_pick_color(&self) -> bool {
        self.portal_available
    }

    fn sample_patch(
        &self,
        global: ScreenPoint,
    ) -> [[TagColour; SAMPLE_GRID_SIZE]; SAMPLE_GRID_SIZE] {
        (self.source)(global)
    }

    fn available_geometry_at(&self, _global: ScreenPoint) -> ScreenRect {
        ScreenRect::new(0, 0, 1920, 1080)
    }

    fn cursor_position(&self) -> ScreenPoint {
        ScreenPoint::new(100, 100)
    }

    fn set_pointer_grab(&mut self, _grab: bool) -> bool {
        true
    }

    fn start_portal_pick(&mut self) -> Result<(), String> {
        self.portal_requests.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }
}

fn install_editor_globals(cx: &mut App) {
    install_shell_globals(cx);
    bind_ass_input_keys(cx);
    register_editor_panel(cx);

    let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
    cx.set_global(SettingsHandle(settings));
    let i18n = cx.new(|_| I18nEntity::bundled());
    cx.set_global(I18nHandle(i18n));
    let workspace = cx.new(|_| WorkspaceEntity::new());
    cx.set_global(WorkspaceHandle(workspace.clone()));
    let shared = cx.new(|cx| {
        let mut s = SharedSessionEntity::new();
        s.bind_workspace(&workspace, cx);
        s
    });
    cx.set_global(SharedSessionHandle(shared));
    let media = cx.new(|_| MediaSessionEntity::new());
    cx.set_global(MediaSessionHandle(media));
    let focus = cx.new(|_| EditorFocusEntity::new());
    cx.set_global(EditorFocusHandle(focus));
    let overlay = cx.new(|_| InlineOverlayHost::new());
    cx.set_global(InlineOverlayHandle(overlay));
}

fn open_episode(vcx: &mut VisualTestContext) {
    vcx.update(|_window, cx| {
        let doc = SubtitleDocument::new(load_ass(EPISODE_ASS.as_bytes()).document);
        let first_id = doc.lines().next().expect("first line").id;
        let workspace = cx.global::<WorkspaceHandle>().0.clone();
        let doc_id = workspace.update(cx, |ws, cx| ws.create_unsaved(doc, cx));
        let session = workspace
            .read(cx)
            .session_entity(doc_id)
            .expect("active session");
        session.update(cx, |s, cx| {
            s.set_selection(Selection::single(first_id), cx);
        });
    });
}

fn build_panel(cx: &mut TestAppContext) -> (Entity<EditorPanel>, &mut VisualTestContext) {
    cx.update(install_editor_globals);
    let (panel, vcx) = cx.add_window_view(|window, cx| {
        let i18n = cx.global::<I18nHandle>().0.clone();
        EditorPanel::new(i18n, window, cx)
    });
    (panel, vcx)
}

fn line_text(vcx: &mut VisualTestContext, panel: &Entity<EditorPanel>) -> String {
    vcx.update(|_, cx| {
        panel
            .read(cx)
            .original_input()
            .read(cx)
            .content()
            .to_owned()
    })
}

fn set_cursor_zero(vcx: &mut VisualTestContext, panel: &Entity<EditorPanel>) {
    vcx.update(|window, cx| {
        let input = panel.read(cx).original_input().clone();
        input.update(cx, |view, cx| {
            view.focus(window, cx);
            view.select_utf16(0, 0, Some(window), cx);
        });
    });
}

// parity: ShellTest::colourPopoverSetsColourAndAlphaAndRemembersIt
#[gpui::test]
fn colour_popover_sets_colour_and_alpha_and_remembers_it(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx);
    open_episode(vcx);
    vcx.run_until_parked();

    assert_eq!(line_text(vcx, &panel), "first");
    vcx.update(|_, cx| {
        panel.update(cx, |p, cx| p.set_show_tags(true, cx));
    });
    set_cursor_zero(vcx, &panel);

    vcx.update(|_, cx| {
        assert!(panel.update(cx, |p, cx| p.open_colour_dialog(3, cx)));
        let pop = panel.read(cx).colour_popover().clone();
        assert!(pop.read(cx).is_open());
        assert_eq!(pop.read(cx).colour_slot(), 3);
        assert_eq!(pop.read(cx).accessible_title(cx), "Border colour");
        assert_eq!(pop.read(cx).colour().r, 255);
        assert_eq!(pop.read(cx).hex_text(), "#FFFFFF");
        pop.update(cx, |pop, cx| pop.set_rgb(255, 0, 0, cx));
    });
    vcx.run_until_parked();
    assert_eq!(line_text(vcx, &panel), "{\\3c&H0000FF&}first");

    vcx.update(|_, cx| {
        let pop = panel.read(cx).colour_popover().clone();
        pop.update(cx, |pop, cx| pop.set_alpha(128, cx));
    });
    vcx.run_until_parked();
    assert_eq!(line_text(vcx, &panel), "{\\3a&H80&\\3c&H0000FF&}first");

    vcx.update(|_, cx| {
        let pop = panel.read(cx).colour_popover().clone();
        pop.update(cx, |pop, cx| pop.accept(cx));
    });
    vcx.run_until_parked();

    vcx.update(|window, cx| {
        let pop = panel.read(cx).colour_popover().clone();
        assert!(!pop.read(cx).is_open());
        assert!(
            panel
                .read(cx)
                .original_input()
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
        );
        let recent = pop.read(cx).recent_colours();
        assert_eq!(recent[0].r, 255);
        assert_eq!(recent[0].a, 128);
        assert_eq!(
            pop.read(cx).recent_store_string().split(' ').next(),
            Some("&H800000FF&")
        );
    });

    let kept = line_text(vcx, &panel);
    set_cursor_zero(vcx, &panel);
    vcx.update(|_, cx| {
        assert!(panel.update(cx, |p, cx| p.open_colour_dialog(1, cx)));
        let pop = panel.read(cx).colour_popover().clone();
        pop.update(cx, |pop, cx| pop.set_rgb(0, 0, 255, cx));
    });
    vcx.run_until_parked();
    assert!(line_text(vcx, &panel).contains("\\1c&HFF0000&"));

    vcx.update(|_, cx| {
        let pop = panel.read(cx).colour_popover().clone();
        assert!(pop.update(cx, |pop, cx| pop.handle_key("escape", false, cx)));
    });
    vcx.run_until_parked();
    assert_eq!(line_text(vcx, &panel), kept);
    vcx.update(|window, cx| {
        let pop = panel.read(cx).colour_popover().clone();
        assert!(!pop.read(cx).is_open());
        assert!(
            panel
                .read(cx)
                .original_input()
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
        );
    });

    set_cursor_zero(vcx, &panel);
    vcx.update(|_, cx| {
        assert!(panel.update(cx, |p, cx| p.open_colour_dialog(1, cx)));
        let pop = panel.read(cx).colour_popover().clone();
        assert!(!pop.update(cx, |pop, cx| pop.set_hex_text("not a colour", cx)));
        assert_eq!(pop.read(cx).colour().r, 255);
        assert_eq!(pop.read(cx).hex_text(), "#FFFFFF");
        pop.update(cx, |pop, cx| {
            pop.set_field_text(ColourPopoverField::Hex, "#00ff80", cx);
            assert!(pop.handle_key("enter", false, cx));
        });
    });
    vcx.run_until_parked();
    assert!(line_text(vcx, &panel).contains("\\1c&H80FF00&"));
    vcx.update(|_, cx| {
        let pop = panel.read(cx).colour_popover().clone();
        assert!(!pop.read(cx).is_open());
        assert_eq!(pop.read(cx).recent_colours()[0].g, 255);
    });

    set_cursor_zero(vcx, &panel);
    vcx.update(|_, cx| {
        assert!(panel.update(cx, |p, cx| p.open_colour_dialog(1, cx)));
        let pop = panel.read(cx).colour_popover().clone();
        assert!(pop.update(cx, |pop, cx| pop.set_hex_text("&H00FFFF&", cx)));
        assert_eq!(pop.read(cx).colour().r, 255);
        assert_eq!(pop.read(cx).colour().g, 255);
        assert_eq!(pop.read(cx).colour().b, 0);
        pop.update(cx, |pop, cx| pop.dismiss_outside(cx));
    });
    vcx.run_until_parked();
    assert!(line_text(vcx, &panel).contains("\\1c&H00FFFF&"));

    let (steps_before, cursor_before) = vcx.update(|_, cx| {
        assert!(panel.update(cx, |p, cx| p.commit(false, cx)));
        let ws = cx.global::<WorkspaceHandle>().0.clone();
        let session = ws.read(cx).active_session_entity().expect("active session");
        let ids: Vec<_> = session
            .read(cx)
            .session()
            .document()
            .lines()
            .map(|l| l.id)
            .collect();
        let selected: BTreeSet<_> = ids.iter().copied().collect();
        session.update(cx, |s, cx| {
            s.set_selection(
                Selection {
                    active: Some(ids[0]),
                    selected,
                    anchor: Some(ids[0]),
                    extent: Some(ids[1]),
                },
                cx,
            );
        });
        (
            session.read(cx).session().history_size(),
            session.read(cx).session().history_cursor(),
        )
    });
    vcx.run_until_parked();

    vcx.update(|_, cx| {
        assert!(panel.update(cx, |p, cx| p.open_colour_dialog(1, cx)));
        let pop = panel.read(cx).colour_popover().clone();
        pop.update(cx, |pop, cx| pop.set_rgb(0, 255, 0, cx));
    });
    vcx.run_until_parked();

    vcx.update(|_, cx| {
        let ws = cx.global::<WorkspaceHandle>().0.clone();
        let session = ws.read(cx).active_session_entity().expect("active session");
        let s = session.read(cx).session();
        assert_eq!(s.history_size(), steps_before + 1);
        assert_eq!(
            s.history_steps().last().map(|step| step.name.as_slice()),
            Some(b"Editing multiple lines".as_slice())
        );
        let second = s.document().lines().nth(1).expect("second line");
        assert_eq!(
            std::str::from_utf8(&second.text).unwrap_or(""),
            "{\\1c&H00FF00&}second"
        );
        let pop = panel.read(cx).colour_popover().clone();
        pop.update(cx, |pop, cx| pop.cancel(cx));
    });
    vcx.run_until_parked();

    vcx.update(|_, cx| {
        let ws = cx.global::<WorkspaceHandle>().0.clone();
        let session = ws.read(cx).active_session_entity().expect("active session");
        let s = session.read(cx).session();
        assert_eq!(s.history_cursor(), cursor_before);
        let second = s.document().lines().nth(1).expect("second line");
        assert_eq!(std::str::from_utf8(&second.text).unwrap_or(""), "second");
    });
}

// parity: ShellTest::rightClickPicksFromTheScreen
#[gpui::test]
fn right_click_picks_from_the_screen(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx);
    open_episode(vcx);
    vcx.run_until_parked();

    let portal_requests = Arc::new(AtomicUsize::new(0));
    vcx.update(|_, cx| {
        panel.update(cx, |p, cx| p.set_show_tags(true, cx));
        let pop = panel.read(cx).colour_popover().clone();
        let backend = MockSamplerBackend::grab(TagColour::rgb(0x10, 0x20, 0x30), None)
            .with_portal_counter(portal_requests.clone());
        pop.update(cx, |pop, cx| {
            pop.set_sampler_backend(Box::new(backend), cx);
            pop.set_sampler_route(ScreenSamplerRoute::Grab, cx);
        });
    });
    set_cursor_zero(vcx, &panel);

    vcx.update(|_, cx| {
        assert!(panel.update(cx, |p, cx| p.open_colour_dialog_with_click(3, true, cx)));
        let pop = panel.read(cx).colour_popover().clone();
        assert!(pop.read(cx).is_open());
        assert_eq!(pop.read(cx).colour_slot(), 3);
        assert!(pop.read(cx).dropping());
        assert!(pop.read(cx).sampler_state().tracking());
        assert!(pop.read(cx).screen_dropper_visible());
        assert_eq!(pop.read(cx).hex_text(), "#FFFFFF");
        pop.update(cx, |pop, cx| {
            pop.handle_sampler_pointer(
                PointerEventKind::Move,
                ScreenPoint::new(-40, 10),
                PointerButton::None,
                PointerButtons::NONE,
                cx,
            );
            pop.handle_sampler_pointer(
                PointerEventKind::Release,
                ScreenPoint::new(-40, 10),
                PointerButton::Right,
                PointerButtons::NONE,
                cx,
            );
        });
        assert!(!pop.read(cx).sampler_state().tracking());
        assert_eq!(pop.read(cx).hex_text(), "#102030");
    });
    vcx.run_until_parked();
    assert_eq!(line_text(vcx, &panel), "{\\3c&H302010&}first");

    vcx.update(|_, cx| {
        let pop = panel.read(cx).colour_popover().clone();
        assert!(pop.update(cx, |pop, cx| pop.handle_key("escape", false, cx)));
    });
    vcx.run_until_parked();
    assert_eq!(line_text(vcx, &panel), "first");

    set_cursor_zero(vcx, &panel);
    vcx.update(|_, cx| {
        assert!(panel.update(cx, |p, cx| p.open_colour_dialog_with_click(1, true, cx)));
        let pop = panel.read(cx).colour_popover().clone();
        assert!(pop.read(cx).sampler_state().tracking());
        pop.update(cx, |pop, cx| {
            pop.handle_sampler_pointer(
                PointerEventKind::Press,
                ScreenPoint::new(-40, 10),
                PointerButton::Right,
                PointerButtons::RIGHT,
                cx,
            );
        });
    });
    vcx.run_until_parked();
    assert_eq!(line_text(vcx, &panel), "first");

    vcx.update(|_, cx| {
        let pop = panel.read(cx).colour_popover().clone();
        pop.update(cx, |pop, cx| {
            pop.handle_sampler_pointer(
                PointerEventKind::Release,
                ScreenPoint::new(-40, 10),
                PointerButton::Right,
                PointerButtons::NONE,
                cx,
            );
        });
    });
    vcx.run_until_parked();
    assert_eq!(line_text(vcx, &panel), "{\\1c&H302010&}first");

    vcx.update(|_, cx| {
        let pop = panel.read(cx).colour_popover().clone();
        pop.update(cx, |pop, cx| pop.accept(cx));
        assert!(!pop.read(cx).is_open());
        assert_eq!(pop.read(cx).recent_colours()[0].r, 0x10);

        pop.update(cx, |pop, cx| pop.set_switch_clicks(true, cx));
        assert!(panel.update(cx, |p, cx| p.open_colour_dialog_with_click(1, false, cx)));
        assert!(pop.read(cx).is_open());
        assert!(pop.read(cx).sampler_state().tracking());
        pop.update(cx, |pop, cx| pop.cancel(cx));
        assert!(!pop.read(cx).sampler_state().tracking());

        assert!(panel.update(cx, |p, cx| p.open_colour_dialog_with_click(1, true, cx)));
        assert!(pop.read(cx).is_open());
        assert!(!pop.read(cx).sampler_state().tracking());
        pop.update(cx, |pop, cx| pop.cancel(cx));
        pop.update(cx, |pop, cx| pop.set_switch_clicks(false, cx));

        pop.update(cx, |pop, cx| {
            pop.set_sampler_route(route_for("wayland", true, false), cx);
        });
        assert!(panel.update(cx, |p, cx| p.open_colour_dialog_with_click(1, true, cx)));
        assert!(pop.read(cx).is_open());
        assert!(!pop.read(cx).sampler_state().tracking());
        pop.update(cx, |pop, cx| {
            assert!(!pop.eyedropper_enabled());
            let reason = pop.unavailable_reason_text(cx);
            assert!(!reason.is_empty());
            assert_eq!(pop.eyedropper_description(cx), reason);
            assert!(!pop.dropper_note_visible(cx));
            pop.set_expanded(true, cx);
            assert!(pop.dropper_note_visible(cx));
            assert_eq!(pop.dropper_note_text(cx), reason);
            pop.set_expanded(false, cx);
            pop.cancel(cx);
        });
    });
    vcx.run_until_parked();

    let before = line_text(vcx, &panel);
    set_cursor_zero(vcx, &panel);
    vcx.update(|_, cx| {
        let pop = panel.read(cx).colour_popover().clone();
        pop.update(cx, |pop, cx| {
            pop.set_sampler_route(ScreenSamplerRoute::Portal, cx);
        });
        assert!(panel.update(cx, |p, cx| p.open_colour_dialog_with_click(1, true, cx)));
        assert_eq!(portal_requests.load(Ordering::Relaxed), 1);
        assert!(!pop.read(cx).sampler_state().tracking());
        pop.update(cx, |pop, cx| {
            assert!(!pop.eyedropper_enabled());
            pop.answer_portal(
                0,
                0x20 as f64 / 255.0,
                0x40 as f64 / 255.0,
                0x60 as f64 / 255.0,
                cx,
            );
            assert!(pop.eyedropper_enabled());
        });
    });
    vcx.run_until_parked();
    assert!(line_text(vcx, &panel).contains("\\1c&H604020&"));

    vcx.update(|_, cx| {
        let pop = panel.read(cx).colour_popover().clone();
        pop.update(cx, |pop, cx| {
            pop.start_dropper(cx);
            pop.answer_portal(1, 0.0, 0.0, 0.0, cx);
            assert!(!pop.portal_asked());
            pop.start_dropper(cx);
            pop.fail_portal_call("No such interface", cx);
            assert!(pop.dropper_note_visible(cx));
            assert_eq!(pop.dropper_note_text(cx), "No such interface");
            pop.start_dropper(cx);
            assert!(pop.dropper_note_text(cx).is_empty());
            pop.answer_portal(1, 0.0, 0.0, 0.0, cx);
            assert_eq!(portal_requests.load(Ordering::Relaxed), 4);
            pop.cancel(cx);
        });
    });
    vcx.run_until_parked();
    assert_eq!(line_text(vcx, &panel), before);
}

// parity: ShellTest::colourPopoverEnterInEveryEditorKeeps
#[gpui::test]
fn colour_popover_enter_in_every_editor_keeps(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx);
    open_episode(vcx);
    vcx.run_until_parked();

    vcx.update(|_, cx| {
        panel.update(cx, |p, cx| p.set_show_tags(true, cx));
        let pop = panel.read(cx).colour_popover().clone();
        pop.update(cx, |pop, cx| pop.set_expanded(true, cx));
    });

    let cases = [
        (ColourPopoverField::Hex, None, "#102030"),
        (ColourPopoverField::Ass, None, "&H405060&"),
        (ColourPopoverField::Html, None, "#708090"),
        (ColourPopoverField::Red, Some(ColourMode::Rgb), "17"),
        (ColourPopoverField::HslHue, Some(ColourMode::Hsl), "9"),
        (ColourPopoverField::HsvValue, Some(ColourMode::Hsv), "34"),
        (ColourPopoverField::Alpha, None, "80"),
    ];

    for (field, mode, typed) in cases {
        set_cursor_zero(vcx, &panel);
        vcx.update(|_, cx| {
            assert!(panel.update(cx, |p, cx| p.open_colour_dialog(1, cx)));
            let pop = panel.read(cx).colour_popover().clone();
            pop.update(cx, |pop, cx| {
                if let Some(m) = mode {
                    pop.set_mode(m, cx);
                }
                pop.set_field_text(field, typed, cx);
                assert!(pop.handle_key("enter", false, cx));
                assert!(!pop.is_open());
            });
        });
        vcx.run_until_parked();

        let (expected_tag, text_now) = vcx.update(|_, cx| {
            let pop = panel.read(cx).colour_popover().read(cx);
            let c = pop.colour();
            match field {
                ColourPopoverField::Hex => assert_eq!(c.b, 0x30),
                ColourPopoverField::Ass => assert_eq!(c.r, 0x60),
                ColourPopoverField::Html => assert_eq!(c.g, 0x80),
                ColourPopoverField::Red => assert_eq!(c.r, 17),
                ColourPopoverField::HslHue => assert_eq!(pop.hsl().a, 9),
                ColourPopoverField::HsvValue => assert_eq!(pop.hsv().c, 34),
                ColourPopoverField::Alpha => assert_eq!(c.a, 80),
                _ => {}
            }
            let tag = if field == ColourPopoverField::Alpha {
                format!("\\1a&H{:02X}&", c.a)
            } else {
                format!("\\1c&H{:02X}{:02X}{:02X}&", c.b, c.g, c.r)
            };
            (
                tag,
                panel
                    .read(cx)
                    .original_input()
                    .read(cx)
                    .content()
                    .to_owned(),
            )
        });
        assert!(
            text_now.contains(&expected_tag),
            "{field:?}: `{text_now}` lacked `{expected_tag}`"
        );
    }

    set_cursor_zero(vcx, &panel);
    vcx.update(|_, cx| {
        assert!(panel.update(cx, |p, cx| p.open_colour_dialog(1, cx)));
        let pop = panel.read(cx).colour_popover().clone();
        pop.update(cx, |pop, cx| {
            pop.focus_field(ColourPopoverField::Palette, cx);
            pop.set_palette_current(5, cx);
            assert!(pop.handle_key("enter", false, cx));
            assert!(!pop.is_open());
            assert_eq!(pop.colour().r, 255);
            assert_eq!(pop.colour().g, 0);
            assert_eq!(pop.recent_colours()[0].r, 255);
        });
    });
    vcx.run_until_parked();
    assert!(line_text(vcx, &panel).contains("\\1c&H0000FF&"));

    set_cursor_zero(vcx, &panel);
    vcx.update(|_, cx| {
        assert!(panel.update(cx, |p, cx| p.open_colour_dialog(1, cx)));
        let pop = panel.read(cx).colour_popover().clone();
        pop.update(cx, |pop, cx| {
            pop.set_mode(ColourMode::Rgb, cx);
            pop.set_field_text(ColourPopoverField::Green, "66", cx);
            pop.dismiss_outside(cx);
            assert!(!pop.is_open());
            assert_eq!(pop.colour().g, 66);
        });
    });
    vcx.run_until_parked();
    let expected = vcx.update(|_, cx| {
        let c = panel.read(cx).colour_popover().read(cx).colour();
        format!("\\1c&H{:02X}{:02X}{:02X}&", c.b, c.g, c.r)
    });
    assert!(line_text(vcx, &panel).contains(&expected));
}

// parity: ShellTest::colourPopoverReopenedEndsTheOneBefore
#[gpui::test]
fn colour_popover_reopened_ends_the_one_before(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx);
    open_episode(vcx);
    vcx.run_until_parked();

    vcx.update(|_, cx| {
        panel.update(cx, |p, cx| p.set_show_tags(true, cx));
        let pop = panel.read(cx).colour_popover().clone();
        pop.update(cx, |pop, cx| pop.set_switch_clicks(false, cx));
    });
    set_cursor_zero(vcx, &panel);

    vcx.update(|_, cx| {
        assert!(panel.update(cx, |p, cx| p.open_colour_dialog(1, cx)));
        let pop = panel.read(cx).colour_popover().clone();
        pop.update(cx, |pop, cx| pop.set_rgb(255, 0, 0, cx));
    });
    vcx.run_until_parked();

    vcx.update(|_, cx| {
        assert!(panel.update(cx, |p, cx| p.open_colour_dialog(3, cx)));
        let pop = panel.read(cx).colour_popover().clone();
        assert!(pop.read(cx).is_open());
        assert_eq!(pop.read(cx).colour_slot(), 3);
        pop.update(cx, |pop, cx| pop.set_rgb(0, 255, 0, cx));
    });
    vcx.run_until_parked();
    assert!(line_text(vcx, &panel).contains("\\1c&H0000FF&"));
    assert!(line_text(vcx, &panel).contains("\\3c&H00FF00&"));

    vcx.update(|_, cx| {
        let pop = panel.read(cx).colour_popover().clone();
        assert!(pop.update(cx, |pop, cx| pop.handle_key("escape", false, cx)));
        assert!(!pop.read(cx).is_open());
    });
    vcx.run_until_parked();
    let final_text = line_text(vcx, &panel);
    assert!(!final_text.contains("\\3c"));
    assert!(final_text.contains("\\1c&H0000FF&"));
}

// parity: ShellTest::colourPopoverOnLineFormats
#[gpui::test]
fn colour_popover_on_line_formats(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx);
    vcx.update(|_, cx| {
        let mut parts = load_ass(EPISODE_ASS.as_bytes()).document;
        parts.format = SubtitleFormat::MicroDvd;
        let doc = SubtitleDocument::new(parts);
        let first_id = doc.lines().next().expect("first line").id;
        let ws = cx.global::<WorkspaceHandle>().0.clone();
        let doc_id = ws.update(cx, |ws, cx| ws.create_unsaved(doc, cx));
        let session = ws.read(cx).session_entity(doc_id).expect("session");
        session.update(cx, |s, cx| s.set_selection(Selection::single(first_id), cx));
    });
    vcx.run_until_parked();

    assert_eq!(line_text(vcx, &panel), "first");
    vcx.update(|_, cx| panel.update(cx, |p, cx| p.set_show_tags(true, cx)));
    set_cursor_zero(vcx, &panel);

    vcx.update(|_, cx| {
        assert!(panel.update(cx, |p, cx| p.open_colour_dialog(1, cx)));
        let pop = panel.read(cx).colour_popover().clone();
        pop.update(cx, |pop, cx| pop.set_rgb(0x10, 0x20, 0x30, cx));
    });
    vcx.run_until_parked();
    assert_eq!(line_text(vcx, &panel), "{C:302010}first");

    vcx.update(|_, cx| {
        let pop = panel.read(cx).colour_popover().clone();
        assert!(pop.update(cx, |pop, cx| pop.handle_key("escape", false, cx)));
    });
    vcx.run_until_parked();
    assert_eq!(line_text(vcx, &panel), "first");

    vcx.update(|_, cx| {
        assert!(panel.update(cx, |p, cx| p.open_colour_dialog(1, cx)));
        let pop = panel.read(cx).colour_popover().clone();
        pop.update(cx, |pop, cx| {
            pop.set_rgb(0x10, 0x20, 0x30, cx);
            pop.accept(cx);
        });
    });
    vcx.run_until_parked();
    assert_eq!(line_text(vcx, &panel), "{C:302010}first");
    vcx.update(|_, cx| {
        let pop = panel.read(cx).colour_popover().read(cx);
        assert!(!pop.is_open());
        assert_eq!(pop.recent_colours()[0].b, 0x30);
    });
}

// parity: ShellTest::colourPopoverFullPickerAndTheScreenDropper
#[gpui::test]
fn colour_popover_full_picker_and_the_screen_dropper(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx);
    open_episode(vcx);
    vcx.run_until_parked();

    let portal_requests = Arc::new(AtomicUsize::new(0));
    vcx.update(|_, cx| {
        panel.update(cx, |p, cx| p.set_show_tags(true, cx));
        let pop = panel.read(cx).colour_popover().clone();
        let backend = MockSamplerBackend::grab(
            TagColour::rgb(0x10, 0x20, 0x30),
            Some(TagColour::rgb(1, 2, 3)),
        )
        .with_portal_counter(portal_requests.clone());
        pop.update(cx, |pop, cx| {
            pop.set_sampler_backend(Box::new(backend), cx);
            pop.set_sampler_route(ScreenSamplerRoute::Grab, cx);
        });
    });
    set_cursor_zero(vcx, &panel);

    vcx.update(|_, cx| {
        assert!(panel.update(cx, |p, cx| p.open_colour_dialog(1, cx)));
        let pop = panel.read(cx).colour_popover().clone();
        assert!(!pop.read(cx).full_picker_visible());
        assert!(!pop.read(cx).screen_dropper_visible());
        assert_eq!(pop.read(cx).visible_recent_colours().len(), 16);
        assert_eq!(pop.read(cx).palette_colours().len(), 16);

        pop.update(cx, |pop, cx| pop.toggle_expanded(cx));
        assert!(pop.read(cx).full_picker_visible());
        assert!(pop.read(cx).screen_dropper_visible());
        assert_eq!(pop.read(cx).visible_recent_colours().len(), 32);
        assert_eq!(pop.read(cx).hsv().b, 0);
        assert_eq!(pop.read(cx).hsv().c, 255);
        assert_eq!(pop.read(cx).hsl().c, 255);

        pop.update(cx, |pop, cx| pop.set_rgb(255, 128, 0, cx));
        assert_eq!(pop.read(cx).hsv().a, 21);
        assert_eq!(pop.read(cx).hsv().b, 255);
        assert_eq!(pop.read(cx).hsl().a, 21);
        assert_eq!(pop.read(cx).hsl().c, 127);
        assert_eq!(pop.read(cx).ass_text(), "&H0080FF&");
        assert_eq!(pop.read(cx).html_text(), "#FF8000");
        assert_eq!(pop.read(cx).hex_text(), "#FF8000");
    });
    vcx.run_until_parked();
    assert_eq!(line_text(vcx, &panel), "{\\1c&H0080FF&}first");

    vcx.update(|_, cx| {
        let pop = panel.read(cx).colour_popover().clone();
        assert_eq!(pop.read(cx).mode(), ColourMode::Rgb);
        pop.update(cx, |pop, cx| {
            pop.set_mode(ColourMode::Hsv, cx);
            pop.set_hsv(171, pop.hsv().b, pop.hsv().c, cx);
        });
        assert_eq!(pop.read(cx).colour().b, 255);
        assert_eq!(pop.read(cx).colour().r, 0);
        assert_eq!(pop.read(cx).hsl().a, 171);
        assert_eq!(pop.read(cx).hsl().c, 127);
    });
    vcx.run_until_parked();
    assert_eq!(line_text(vcx, &panel), "{\\1c&HFF0000&}first");

    vcx.update(|_, cx| {
        let pop = panel.read(cx).colour_popover().clone();
        pop.update(cx, |pop, cx| {
            pop.set_mode(ColourMode::Hsl, cx);
            pop.set_hsl(171, 255, 64, cx);
        });
        let rgb = hsl_to_rgb(171, 255, 64);
        let hsv = hsl_to_hsv(171, 255, 64);
        assert_eq!(pop.read(cx).colour().b, rgb.c);
        assert_eq!(pop.read(cx).hsv().c, hsv.c);

        pop.update(cx, |pop, cx| pop.set_html_text("#f80", cx));
        assert_eq!(pop.read(cx).colour().g, 136);

        let (s0, v0) = (pop.read(cx).hsv().b, pop.read(cx).hsv().c);
        pop.update(cx, |pop, cx| {
            pop.focus_field(ColourPopoverField::Spectrum, cx);
            assert!(pop.handle_key("left", false, cx));
            assert!(pop.handle_key("down", true, cx));
        });
        assert_eq!(pop.read(cx).hsv().b, s0.saturating_sub(1));
        assert_eq!(pop.read(cx).hsv().c, v0.saturating_add(16));

        let h0 = pop.read(cx).hsv().a;
        pop.update(cx, |pop, cx| {
            pop.focus_field(ColourPopoverField::HueStrip, cx);
            assert!(pop.handle_key("up", false, cx));
        });
        assert_eq!(pop.read(cx).hsv().a, h0.saturating_sub(1));

        pop.update(cx, |pop, cx| pop.set_alpha(0x40, cx));
    });
    vcx.run_until_parked();
    assert!(line_text(vcx, &panel).contains("\\1a&H40&"));

    vcx.update(|_, cx| {
        let pop = panel.read(cx).colour_popover().clone();
        pop.update(cx, |pop, cx| {
            pop.start_dropper(cx);
            assert!(pop.sampler_state().tracking());
            assert!(pop.dropping());
            pop.handle_sampler_pointer(
                PointerEventKind::Move,
                ScreenPoint::new(-30, -30),
                PointerButton::None,
                PointerButtons::NONE,
                cx,
            );
            assert!(pop.sampler_state().tracking());
            pop.handle_sampler_pointer(
                PointerEventKind::Release,
                ScreenPoint::new(-30, -30),
                PointerButton::Right,
                PointerButtons::NONE,
                cx,
            );
            assert!(!pop.sampler_state().tracking());
            assert_eq!(pop.colour().r, 0x10);
            assert_eq!(pop.colour().a, 0x40);
        });
    });
    vcx.run_until_parked();
    assert!(line_text(vcx, &panel).contains("\\1c&H302010&"));

    vcx.update(|_, cx| {
        let pop = panel.read(cx).colour_popover().clone();
        pop.update(cx, |pop, cx| {
            pop.pick_dropper_cell(0, cx);
            assert_eq!(pop.colour().b, 3);
        });
    });
    vcx.run_until_parked();
    assert!(line_text(vcx, &panel).contains("\\1c&H030201&"));

    vcx.update(|_, cx| {
        let pop = panel.read(cx).colour_popover().clone();
        pop.update(cx, |pop, cx| {
            pop.start_dropper(cx);
            assert!(pop.sampler_state().tracking());
            pop.handle_sampler_pointer(
                PointerEventKind::Press,
                ScreenPoint::new(-30, -30),
                PointerButton::Left,
                PointerButtons::LEFT,
                cx,
            );
            assert!(!pop.sampler_state().tracking());
            assert_eq!(pop.colour().b, 3);
            assert!(pop.is_open());

            pop.focus_field(ColourPopoverField::Eyedropper, cx);
            assert!(pop.handle_key("space", false, cx));
            assert!(pop.sampler_state().tracking());
            pop.handle_sampler_pointer(
                PointerEventKind::Press,
                ScreenPoint::new(-30, -30),
                PointerButton::Left,
                PointerButtons::LEFT,
                cx,
            );
            assert!(!pop.sampler_state().tracking());

            pop.load_recent_from_string("&H80123456&", cx);
            assert_eq!(
                pop.recent_colours()[0],
                TagColour::rgba_ass(0x56, 0x34, 0x12, 0x80)
            );
            assert_eq!(
                pop.recent_accessible_name(0).as_deref(),
                Some("&H80123456&")
            );
            pop.pick_recent(0, cx);
            assert_eq!(pop.colour(), TagColour::rgba_ass(0x56, 0x34, 0x12, 0x40));
        });
    });
    vcx.run_until_parked();
    assert!(line_text(vcx, &panel).contains("\\1c&H123456&"));
    assert!(line_text(vcx, &panel).contains("\\1a&H40&"));

    vcx.update(|_, cx| {
        let pop = panel.read(cx).colour_popover().clone();
        pop.update(cx, |pop, cx| {
            assert_eq!(pop.palette_accessible_name(5, cx), "Red");
            pop.pick_palette(5, cx);
            assert_eq!(pop.colour(), TagColour::rgba_ass(255, 0, 0, 0x40));

            pop.focus_field(ColourPopoverField::Palette, cx);
            pop.set_palette_current(0, cx);
            assert!(pop.handle_key("right", false, cx));
            assert!(pop.handle_key("down", false, cx));
            assert_eq!(pop.palette_current(), 9);
            assert!(pop.handle_key("space", false, cx));
            assert_eq!(pop.colour().r, 0);
            assert_eq!(pop.colour().g, 255);
            assert_eq!(pop.colour().b, 255);
            assert_eq!(pop.original_colour(), TagColour::rgba_ass(255, 255, 255, 0));
            assert_eq!(pop.before_accessible_name(cx), "Previous colour #FFFFFF");
        });
    });
    vcx.run_until_parked();
    assert!(line_text(vcx, &panel).contains("\\1c&HFFFF00&"));

    vcx.update(|_, cx| {
        let pop = panel.read(cx).colour_popover().clone();
        let settings = cx.global::<SettingsHandle>().0.clone();
        assert!(!pop.read(cx).switch_clicks());
        pop.update(cx, |pop, cx| pop.set_switch_clicks(true, cx));
        assert!(
            settings
                .read(cx)
                .boolean(ids::COLOUR_PICKER_SWITCH_CLICKS, WindowId(0))
        );
        pop.update(cx, |pop, cx| pop.set_switch_clicks(false, cx));

        pop.update(cx, |pop, cx| {
            pop.set_alpha(0x40, cx);
            pop.set_sampler_route(ScreenSamplerRoute::Portal, cx);
            pop.start_dropper(cx);
            assert_eq!(portal_requests.load(Ordering::Relaxed), 1);
            assert!(pop.portal_busy());
            assert!(!pop.sampler_state().tracking());
            assert!(!pop.dropping());
            assert!(!pop.eyedropper_enabled());

            pop.answer_portal(
                0,
                0x20 as f64 / 255.0,
                0x40 as f64 / 255.0,
                0x60 as f64 / 255.0,
                cx,
            );
            assert!(!pop.portal_busy());
            assert!(!pop.portal_asked());
            assert_eq!(pop.colour(), TagColour::rgba_ass(0x20, 0x40, 0x60, 0x40));
            assert!(pop.eyedropper_enabled());
        });
    });
    vcx.run_until_parked();
    assert!(line_text(vcx, &panel).contains("\\1c&H604020&"));

    vcx.update(|_, cx| {
        let pop = panel.read(cx).colour_popover().clone();
        pop.update(cx, |pop, cx| {
            pop.start_dropper(cx);
            assert_eq!(portal_requests.load(Ordering::Relaxed), 2);
            pop.fail_portal_call("No such interface", cx);
            assert_eq!(pop.dropper_note_text(cx), "No such interface");
            assert!(pop.dropper_note_visible(cx));
            assert!(!pop.portal_asked());

            pop.start_dropper(cx);
            assert_eq!(portal_requests.load(Ordering::Relaxed), 3);
            assert!(pop.dropper_note_text(cx).is_empty());
            pop.answer_portal(1, 0.0, 0.0, 0.0, cx);
            assert!(!pop.portal_asked());
            assert_eq!(pop.colour().r, 0x20);
            assert!(pop.dropper_note_text(cx).is_empty());
            pop.accept(cx);
            assert!(!pop.is_open());

            pop.set_sampler_route(route_for("wayland", true, false), cx);
        });
        assert!(panel.update(cx, |p, cx| p.open_colour_dialog(1, cx)));
        pop.update(cx, |pop, cx| {
            assert!(pop.full_picker_visible());
            assert!(!pop.eyedropper_enabled());
            let reason = pop.unavailable_reason_text(cx);
            assert_eq!(pop.dropper_note_text(cx), reason);
            pop.toggle_expanded(cx);
            assert!(!pop.full_picker_visible());
            pop.cancel(cx);
            assert!(!pop.is_open());
        });
    });
}

// parity: ShellTest::screenDroppersReadTheScreenItself
#[gpui::test]
fn screen_droppers_read_the_screen_itself(cx: &mut TestAppContext) {
    cx.update(|cx| {
        install_editor_globals(cx);
        let patch_colour = TagColour::rgb(0x24, 0x68, 0xac);
        cx.set_global(ScreenSamplerFactoryGlobal(Box::new(move || {
            Box::new(MockSamplerBackend::grab(patch_colour, None))
        })));
    });
    let (panel, vcx) = cx.add_window_view(|window, cx| {
        let i18n = cx.global::<I18nHandle>().0.clone();
        EditorPanel::new(i18n, window, cx)
    });
    open_episode(vcx);
    vcx.run_until_parked();

    assert_eq!(line_text(vcx, &panel), "first");
    vcx.update(|_, cx| panel.update(cx, |p, cx| p.set_show_tags(true, cx)));
    set_cursor_zero(vcx, &panel);

    vcx.update(|_, cx| {
        let pop = panel.read(cx).colour_popover().clone();
        pop.update(cx, |pop, _| {
            assert_eq!(pop.sampler_route(), ScreenSamplerRoute::Grab);
            let patch = pop.sample_at(ScreenPoint::new(500, 400));
            assert_eq!(patch.len(), SAMPLE_GRID_SIZE * SAMPLE_GRID_SIZE);
            assert_eq!(patch[24], TagColour::rgb(0x24, 0x68, 0xac));
        });

        assert!(panel.update(cx, |p, cx| p.open_colour_dialog_with_click(3, true, cx)));
        assert!(pop.read(cx).is_open());
        assert!(pop.read(cx).sampler_state().tracking());
        pop.update(cx, |pop, cx| {
            pop.handle_sampler_pointer(
                PointerEventKind::Move,
                ScreenPoint::new(500, 400),
                PointerButton::None,
                PointerButtons::NONE,
                cx,
            );
            pop.handle_sampler_pointer(
                PointerEventKind::Release,
                ScreenPoint::new(500, 400),
                PointerButton::Right,
                PointerButtons::NONE,
                cx,
            );
            assert!(!pop.sampler_state().tracking());
            assert_eq!(pop.hex_text(), "#2468AC");
        });
    });
    vcx.run_until_parked();
    assert_eq!(line_text(vcx, &panel), "{\\3c&HAC6824&}first");

    vcx.update(|_, cx| {
        let pop = panel.read(cx).colour_popover().clone();
        pop.update(cx, |pop, cx| pop.accept(cx));
        assert!(!pop.read(cx).is_open());
    });
    vcx.run_until_parked();

    set_cursor_zero(vcx, &panel);
    vcx.update(|_, cx| {
        assert!(panel.update(cx, |p, cx| p.open_colour_dialog(1, cx)));
        let pop = panel.read(cx).colour_popover().clone();
        pop.update(cx, |pop, cx| {
            pop.start_dropper(cx);
            assert!(pop.sampler_state().tracking());
            pop.handle_sampler_pointer(
                PointerEventKind::Move,
                ScreenPoint::new(500, 400),
                PointerButton::None,
                PointerButtons::NONE,
                cx,
            );
            pop.handle_sampler_pointer(
                PointerEventKind::Release,
                ScreenPoint::new(500, 400),
                PointerButton::Right,
                PointerButtons::NONE,
                cx,
            );
            assert!(!pop.sampler_state().tracking());
            assert_eq!(pop.colour().r, 0x24);
            assert_eq!(pop.colour().g, 0x68);
            assert_eq!(pop.colour().b, 0xac);
        });
    });
    vcx.run_until_parked();
    assert!(line_text(vcx, &panel).contains("\\1c&HAC6824&"));

    vcx.update(|_, cx| {
        let pop = panel.read(cx).colour_popover().clone();
        pop.update(cx, |pop, cx| pop.cancel(cx));
        assert!(!pop.read(cx).is_open());
    });
    vcx.run_until_parked();
    assert_eq!(line_text(vcx, &panel), "{\\3c&HAC6824&}first");
}
