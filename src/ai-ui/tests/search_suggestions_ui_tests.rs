use std::path::Path;
use std::sync::{Arc, Mutex};

use gpui::{AppContext as _, TestAppContext};
use hikari_ai_ui::{SearchSuggestionActivated, SearchSuggestionsView, has_ai_token};
use hikari_shell::{hotkey_actions, is_ai_command, set_active_theme};
use hikari_theme::{BuiltinTheme, ThemePicks, builtin_resolved};

fn google_sample() -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/gemini_search_suggestions.html");
    std::fs::read_to_string(path).expect("gemini_search_suggestions.html fixture")
}

fn two_chips() -> &'static str {
    "<svg class=\"logo-light\" width=\"18\" height=\"18\" viewBox=\"0 0 18 18\"><circle cx=\"9\" cy=\"9\" r=\"8\" fill=\"#4285F4\"/></svg><a class=\"chip\" href=\"https://www.google.com/search?q=one&amp;x=1\">one</a><a class=\"chip\" href=\"https://www.google.com/search?q=two\">two</a>"
}

fn set_theme(cx: &mut TestAppContext, theme: BuiltinTheme) {
    let resolved = builtin_resolved(theme, &ThemePicks::default());
    let id = match theme {
        BuiltinTheme::Dark | BuiltinTheme::HighContrastBlack => "dark",
        _ => "light",
    };
    cx.update(|cx| {
        set_active_theme(id, resolved, cx);
    });
}

// parity: SearchSuggestionsTests::googlesSnippetShowsItsChipAndLogo
#[gpui::test]
fn search_suggestions_ui_google_snippet_shows_chip_and_logo(cx: &mut TestAppContext) {
    set_theme(cx, BuiltinTheme::Light);
    let view = cx.new(|_| SearchSuggestionsView::from_html(&google_sample()));
    cx.read(|cx| {
        let v = view.read(cx);
        assert_eq!(v.chips().len(), 1);
        assert_eq!(v.chips()[0].text, "current Google stock price");
        assert!(
            v.logo_data_url(cx)
                .starts_with("data:image/svg+xml;base64,")
        );
    });
}

// parity: SearchSuggestionsTests::clickingAChipGivesItsLinkAsSent
#[gpui::test]
fn search_suggestions_ui_clicking_chip_gives_link_as_sent(cx: &mut TestAppContext) {
    set_theme(cx, BuiltinTheme::Light);
    let view = cx.new(|_| SearchSuggestionsView::from_html(two_chips()));
    let activated: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&activated);
    cx.update(|cx| {
        cx.subscribe(&view, move |_view, ev: &SearchSuggestionActivated, _cx| {
            log.lock().unwrap().push(ev.url.clone());
        })
        .detach();
    });

    view.update(cx, |v, cx| {
        assert!(v.activate_chip(1, cx));
        assert!(v.activate_chip(0, cx));
    });
    cx.run_until_parked();

    let urls = activated.lock().unwrap().clone();
    assert_eq!(
        urls,
        vec![
            "https://www.google.com/search?q=two".to_owned(),
            "https://www.google.com/search?q=one&x=1".to_owned(),
        ]
    );
}

// parity: SearchSuggestionsTests::lightAndDarkThemesUseGooglesOwnColours
#[gpui::test]
fn search_suggestions_ui_light_and_dark_themes_use_google_colours(cx: &mut TestAppContext) {
    set_theme(cx, BuiltinTheme::Light);
    cx.read(|cx| {
        assert_eq!(SearchSuggestionsView::surface_rgb(cx), (0xfa, 0xfa, 0xfa));
    });
    set_theme(cx, BuiltinTheme::HighContrastBlack);
    cx.read(|cx| {
        assert_eq!(SearchSuggestionsView::surface_rgb(cx), (0x1f, 0x1f, 0x1f));
    });
    set_theme(cx, BuiltinTheme::HighContrastWhite);
    cx.read(|cx| {
        assert_eq!(SearchSuggestionsView::surface_rgb(cx), (0xfa, 0xfa, 0xfa));
    });
}

// parity: SearchSuggestionsTests::aSnippetWithoutChipsShowsNoChip
#[gpui::test]
fn search_suggestions_ui_snippet_without_chips_shows_no_chip(cx: &mut TestAppContext) {
    set_theme(cx, BuiltinTheme::Light);
    let view = cx.new(|_| SearchSuggestionsView::from_html("<div>chips</div>"));
    cx.read(|cx| {
        let v = view.read(cx);
        assert!(v.is_empty());
        assert!(v.chips().is_empty());
    });
}

// parity: AiCommands.TheSwitchTakesEveryCommandWithAnAiToken
#[test]
fn ai_commands_switch_takes_every_command_with_ai_token() {
    let mut ai_count = 0usize;
    for action in hotkey_actions() {
        let expected = has_ai_token(action.symbol);
        assert_eq!(
            is_ai_command(action.symbol),
            expected,
            "mismatch for hotkey symbol {}",
            action.symbol
        );
        if expected {
            ai_count += 1;
        }
    }
    assert!(
        ai_count >= 11,
        "expected all AI hotkey actions, got {ai_count}"
    );
}
