use hikari_workspace::{
    Session, SessionTab, decode_session_bytes, parse_session, session_closed, write_legacy_session,
};
use std::path::PathBuf;

fn fixture(name: &str) -> Vec<u8> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/sessions")
        .join(name);
    std::fs::read(&path).unwrap_or_else(|e| panic!("failed to read {}: {e}", path.display()))
}

fn parse(bytes: &[u8]) -> Session {
    let text = decode_session_bytes(bytes).expect("decode session bytes");
    parse_session(&text).expect("parse session")
}

// parity: SessionFile.ReadsALegacyFileOnWindows
#[test]
fn reads_a_legacy_file_on_windows() {
    let s = parse(&fixture("legacy-two-tabs.txt"));
    assert_eq!(s.header, "[HikariSub v0.0.1]");
    assert!(s.closed);
    assert_eq!(s.tabs.len(), 2);
    let first = &s.tabs[0];
    assert_eq!(first.video, r"C:\Video\episode 1.mkv");
    assert_eq!(first.position, 1001);
    assert_eq!(first.subtitles, r"C:\Subs\episode 1.ass");
    assert_eq!(first.active, 3);
    assert_eq!(first.scroll, 1);
    assert_eq!(first.audio, r"C:\Audio\episode 1.flac");
    assert_eq!(first.keyframes, r"C:\Video\episode 1_keyframes.txt");
    assert_eq!(s.tabs[1].subtitles, "C:\\Subs\\żółw.srt");
    assert_eq!(s.tabs[1].video, "");
    assert_eq!(s.tabs[1].keyframes, "");
}

// parity: SessionFile.ALaterTabNeverInheritsAudio
#[test]
fn a_later_tab_never_inherits_audio() {
    let s = parse(&fixture("legacy-two-tabs.txt"));
    assert_eq!(s.tabs.len(), 2);
    assert_eq!(s.tabs[0].audio, r"C:\Audio\episode 1.flac");
    assert_eq!(s.tabs[1].audio, "");
}

// parity: SessionFile.ExplicitAudioStaysWithItsOwnTab
#[test]
fn explicit_audio_stays_with_its_own_tab() {
    let text = "[HikariSub v0.0.1]\nTab: 0\nSubtitles: a.ass\nTab: 1\nSubtitles: b.ass\nAudio: b.wav\n\
                Tab: 2\nSubtitles: c.ass\n";
    let s = parse_session(text).expect("parse session");
    assert_eq!(s.tabs.len(), 3);
    assert_eq!(s.tabs[0].audio, "");
    assert_eq!(s.tabs[1].audio, "b.wav");
    assert_eq!(s.tabs[2].audio, "");
}

// parity: SessionFile.CrlfFoldsOnEveryPlatform
#[test]
fn crlf_folds_on_every_platform() {
    let first = SessionTab {
        video: "/home/u/episode 1.mkv".to_owned(),
        position: 1001,
        subtitles: "/home/u/episode 1.ass".to_owned(),
        audio: "/home/u/episode 1.flac".to_owned(),
        ..SessionTab::default()
    };
    let second = SessionTab {
        subtitles: "/home/u/second.ass".to_owned(),
        ..SessionTab::default()
    };
    let written = write_legacy_session("HikariSub v0.1.0", true, &[first.clone(), second.clone()]);
    assert!(written.contains("\r\n"));
    let s = parse(written.as_bytes());
    assert_eq!(s.header, "[HikariSub v0.1.0]");
    assert!(s.closed);
    assert_eq!(s.tabs, vec![first, second]);
}

// parity: SessionFile.EachTabKeepsItsLayoutLine
#[test]
fn each_tab_keeps_its_layout_line() {
    let first = SessionTab {
        subtitles: "a.ass".to_owned(),
        layout: r#"{"schema":1,"preset":"Translation"}"#.to_owned(),
        ..SessionTab::default()
    };
    let second = SessionTab {
        subtitles: "b.ass".to_owned(),
        ..SessionTab::default()
    };
    let bytes = write_legacy_session("HikariSub v1", false, &[first.clone(), second.clone()]);
    let s = parse_session(&decode_session_bytes(bytes.as_bytes()).unwrap()).unwrap();
    assert_eq!(s.tabs, vec![first, second]);

    let last = parse_session("[HikariSub x]\nTab: 0\nSubtitles: c.ass\nLayout: {}").unwrap();
    assert_eq!(last.tabs.len(), 1);
    assert_eq!(last.tabs[0].layout, "{}");
}

// parity: SessionFile.ACorruptHeaderIsRefused
#[test]
fn a_corrupt_header_is_refused() {
    let text = decode_session_bytes(&fixture("corrupt.txt")).expect("decode corrupt fixture");
    assert_eq!(parse_session(&text), None);
    assert_eq!(parse_session("\n\n"), None);
    assert_eq!(decode_session_bytes(b""), None);
    assert_eq!(decode_session_bytes(b"\xEF\xBB\xBF"), None);
}

// parity: SessionFile.TheTokenizerQuirksAreKept
#[test]
fn the_tokenizer_quirks_are_kept() {
    let s = parse_session("[HikariSub v0.0.1]").unwrap();
    assert_eq!(s.tabs, vec![SessionTab::default()]);

    let s = parse_session(
        "[HikariSub x]\n\n\nTab: 0\nSubtitles: a.ass\nSubtitles: b.ass\nColour: red\nActive: 12abc\n\
         Scroll: x\nFFMS2: 0\nEditor: 0\nPosition: -5\nTab: 7\n",
    )
    .unwrap();
    assert_eq!(s.tabs.len(), 1);
    assert_eq!(s.tabs[0].subtitles, "b.ass");
    assert_eq!(s.tabs[0].active, 12);
    assert_eq!(s.tabs[0].scroll, 0);
    assert_eq!(s.tabs[0].position, -5);

    let s = parse_session(
        "[HikariSub x]\nSubtitles: a.ass\nTab: 1\nSubtitles: b.ass\nTab: 1\nSubtitles: c.ass",
    )
    .unwrap();
    assert_eq!(s.tabs.len(), 3);
    assert_eq!(s.tabs[0].subtitles, "a.ass");
    assert_eq!(s.tabs[1].subtitles, "b.ass");
    assert_eq!(s.tabs[2].subtitles, "c.ass");

    let s = parse_session("[HikariSub x]\n[Close session]\nTab: 0\nSubtitles: a.ass\n").unwrap();
    assert!(s.closed);
    assert_eq!(s.tabs.len(), 1);
}

// parity: SessionFile.ClosedSessionsAreRecognisedAsCheckLastSessionDid
#[test]
fn closed_sessions_are_recognised_as_check_last_session_did() {
    assert!(session_closed(
        "[HikariSub v0.0.1]\r\n[Close session]\r\nTab: 0\r\n"
    ));
    assert!(session_closed(
        "[HikariSub v0.0.1]\r[Close session]\rTab: 0\r"
    ));
    assert!(!session_closed(
        &decode_session_bytes(&fixture("legacy-crash.txt")).unwrap()
    ));
    assert!(!session_closed("[HikariSub v0.0.1]\n[Close session]"));
    assert!(!session_closed(
        "[HikariSub v0.0.1]\nTab: 0\n[Close session]\n"
    ));
}

// parity: SessionFile.DecodesAsWxConvAutoDid
#[test]
fn decodes_as_wx_conv_auto_did() {
    let utf16 = b"\xFF\xFE[\0H\0i\0k\0a\0r\0i\0S\0u\0b\0]\0\n\0";
    assert_eq!(
        decode_session_bytes(utf16),
        Some("[HikariSub]\n".to_owned())
    );
    assert_eq!(
        decode_session_bytes(b"Subtitles: \xE9.ass"),
        Some("Subtitles: é.ass".to_owned())
    );
    assert_eq!(
        decode_session_bytes(b"a\r\nb\rc"),
        Some("a\nb\rc".to_owned())
    );
}
