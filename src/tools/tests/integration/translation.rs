use crate::common::{load, saved};
use hikari_document::{CommandRefusal, DocumentSession};
use hikari_subtitle::{SubtitleFormat, decode_styles};
use hikari_tools::translation_mode::{
    paste_translation, turn_off_translation_mode, turn_on_translation_mode_step,
};

const K_STYLES: &str = "\
[V4+ Styles]\n\
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, \
Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, \
MarginR, MarginV, Encoding\n\
Style: Default,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\n\
Style: O,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,8,10,10,10,1\n\n";

const TL_SCRIPT: &str = "\
[Script Info]
ScriptType: v4.00+

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,A
Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,B
Dialogue: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,C
Dialogue: 0,0:00:07.00,0:00:08.00,Default,,0,0,0,,D
";

fn pairs_script() -> String {
    format!(
        "[Script Info]\nScriptType: v4.00+\nTLMode: Yes\nTLMode Style: O\n\n{K_STYLES}\
         [Events]\n\
         Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,O,,0,0,0,\x0cD,Gate\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,Brama\n\
         Dialogue: 0,0:00:03.00,0:00:04.00,O,,0,0,0,,Tower\n\
         Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,Wieza\n\
         Dialogue: 0,0:00:05.00,0:00:06.00,O,,0,0,0,,Wall\n\
         Dialogue: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,\n"
    )
}

fn plain_script() -> String {
    format!(
        "[Script Info]\nScriptType: v4.00+\n\n{K_STYLES}\
         [Events]\n\
         Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,A\n\
         Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,B\n"
    )
}

fn events_from(file: &str) -> &str {
    &file[file.find("Format: Layer").unwrap()..]
}

#[test]
fn turning_on_is_one_step_and_undo_takes_it_back() {
    let plain = plain_script();
    let mut session = DocumentSession::new(load(&plain), false);
    let steps = session.history_size();
    turn_on_translation_mode_step(&mut session).unwrap();
    assert_eq!(session.history_size(), steps + 1);
    assert_eq!(
        session.history_steps().last().unwrap().name,
        b"Turning on translator mode"
    );
    let d = session.document();
    assert_eq!(d.script_info(b"TLMode"), Some(&b"Yes"[..]));
    assert_eq!(d.script_info(b"TLMode Style"), Some(&b"TLmode"[..]));
    let styles = decode_styles(d);
    assert_eq!(styles.len(), 3);
    assert_eq!(styles.last().unwrap().name, b"TLmode");
    assert_eq!(styles.last().unwrap().alignment, b"8");
    assert_eq!(styles.last().unwrap().fontname, b"Arial");
    assert_eq!(
        turn_on_translation_mode_step(&mut session).unwrap_err(),
        CommandRefusal::Invalid
    );
    assert!(session.undo());
    assert!(session.document().script_info(b"TLMode").is_none());
    assert!(session.document().script_info(b"TLMode Style").is_none());
    assert_eq!(decode_styles(session.document()).len(), 2);
    assert_eq!(saved(session.document()), plain);
}

#[test]
fn an_ass_file_without_script_info_gets_the_section() {
    let plain = plain_script();
    let sectionless = format!("{K_STYLES}{}", &plain[plain.find("[Events]").unwrap()..]);
    let mut session = DocumentSession::new(load(&sectionless), false);
    turn_on_translation_mode_step(&mut session).unwrap();
    assert_eq!(session.document().script_info(b"TLMode"), Some(&b"Yes"[..]));
    let file = saved(session.document());
    assert_eq!(
        &file[..file.find("[V4+ Styles]").unwrap()],
        "[Script Info]\nTLMode Style: TLmode\nTLMode: Yes\n\n"
    );
    assert!(session.undo());
    assert_eq!(saved(session.document()), sectionless);

    let mut pasted = DocumentSession::new(load(&sectionless), false);
    paste_translation(&mut pasted, b"a\nb\n", b"txt", None).unwrap();
    assert_eq!(
        pasted.document().script_info(b"TLMode Showtl"),
        Some(&b"Yes"[..])
    );
    assert_eq!(
        pasted.document().lines().next().unwrap().translation(),
        b"a"
    );
    assert!(
        saved(pasted.document()).starts_with(
            "[Script Info]\nTLMode Style: TLmode\nTLMode: Yes\nTLMode Showtl: Yes\n\n"
        )
    );
}

#[test]
fn plain_text_is_refused() {
    let mut doc = load("[Events]\nDialogue: 0,0:00:00.00,0:00:00.00,Default,,0,0,0,,first line\n");
    doc.set_format(SubtitleFormat::PlainText);
    assert_eq!(doc.parts().format, SubtitleFormat::PlainText);
    let mut session = DocumentSession::new(doc.clone(), false);
    let steps = session.history_size();
    assert_eq!(
        turn_on_translation_mode_step(&mut session).unwrap_err(),
        CommandRefusal::Invalid
    );
    assert_eq!(
        paste_translation(&mut session, b"a\nb\n", b"txt", None).unwrap_err(),
        CommandRefusal::Invalid
    );
    assert_eq!(session.history_size(), steps);
    assert!(session.document().script_info(b"TLMode").is_none());
    assert!(!doc.set_script_info(b"TLMode", b"Yes".to_vec()));
}

#[test]
fn turning_off_and_on_round_trips_the_tl_mode_file() {
    let pairs = pairs_script();
    let mut session = DocumentSession::new(load(&pairs), false);
    {
        let lines: Vec<_> = session.document().lines().collect();
        assert_eq!(lines.len(), 3);
        assert!(lines[0].unconfirmed);
        assert_eq!(lines[1].translation(), b"Wieza");
        assert!(lines[2].translation().is_empty());
        assert_eq!(saved(session.document()), pairs);
    }

    let steps = session.history_size();
    turn_off_translation_mode(&mut session).unwrap();
    assert_eq!(session.history_size(), steps + 1);
    assert_eq!(
        session.history_steps().last().unwrap().name,
        b"Turning off translator mode"
    );
    let off = saved(session.document());
    assert_eq!(
        events_from(&off),
        "Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,Brama\n\
         Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,Wieza\n\
         Dialogue: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,Wall\n"
    );
    assert!(!off.contains("TLMode"));
    assert!(!off.contains("Style: O,"));
    {
        let reloaded = load(&off);
        assert_eq!(reloaded.lines().count(), 3);
        for l in reloaded.lines() {
            assert!(!l.unconfirmed);
            assert!(l.translation().is_empty());
        }
    }

    assert!(session.undo());
    assert_eq!(saved(session.document()), pairs);
    assert!(session.document().lines().next().unwrap().unconfirmed);
}

#[test]
fn turned_off_then_on_again_makes_a_new_tl_mode_style() {
    let mut session = DocumentSession::new(load(&pairs_script()), false);
    turn_off_translation_mode(&mut session).unwrap();
    turn_on_translation_mode_step(&mut session).unwrap();
    assert_eq!(
        session.document().script_info(b"TLMode Style"),
        Some(&b"TLmode"[..])
    );
    assert_eq!(session.document().script_info(b"TLMode"), Some(&b"Yes"[..]));
    assert_eq!(
        events_from(&saved(session.document())),
        "Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,Brama\n\
         Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,Wieza\n\
         Dialogue: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,Wall\n"
    );
}

fn tl_texts(session: &DocumentSession) -> Vec<String> {
    let lines = session.document().lines();
    lines
        .map(|l| {
            let text = |t: &[u8]| String::from_utf8(t.to_vec()).unwrap();
            format!("{}/{}", text(&l.text), text(l.translation()))
        })
        .collect()
}

fn pasted(text: &str, extension: &str) -> Vec<String> {
    let mut session = DocumentSession::new(load(&plain_script()), false);
    paste_translation(&mut session, text.as_bytes(), extension.as_bytes(), None).unwrap();
    tl_texts(&session)
}

#[test]
fn fills_shown_lines_then_appends_and_turns_on_translation_mode() {
    let mut session = DocumentSession::new(load(TL_SCRIPT), false);
    let steps = session.history_size();
    paste_translation(
        &mut session,
        b"one\ntwo\n\nthree\nfour\nfive\n",
        b"txt",
        None,
    )
    .unwrap();
    assert_eq!(session.history_size(), steps + 1);
    assert_eq!(
        session.history_steps().last().unwrap().name,
        b"Pasting translation"
    );
    assert_eq!(
        tl_texts(&session),
        ["A/one", "B/two", "C/three", "D/four", "/five"]
    );
    let d = session.document();
    let appended = d.lines().nth(4).unwrap();
    assert_eq!(appended.start.value.microseconds(), 0);
    assert_eq!(appended.end.value.microseconds(), 0);
    assert_eq!(appended.style, b"Default");
    assert_eq!(d.script_info(b"TLMode"), Some(&b"Yes"[..]));
    assert_eq!(d.script_info(b"TLMode Style"), Some(&b"TLmode"[..]));
    assert_eq!(d.script_info(b"TLMode Showtl"), Some(&b"Yes"[..]));
    let styles = decode_styles(d);
    assert_eq!(styles.len(), 2);
    assert_eq!(styles[1].name, b"TLmode");
    assert_eq!(styles[1].alignment, b"8");
    let file = saved(d);
    assert!(
        file.contains(
            "ScriptType: v4.00+\nTLMode Style: TLmode\nTLMode: Yes\nTLMode Showtl: Yes\n\n"
        ),
        "{file}"
    );
    assert!(
        file.contains(
            "Style: Default,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\n\
             Style: TLmode,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,8,10,10,10,1\n"
        ),
        "{file}"
    );
    assert!(
        file.contains(
            "Dialogue: 0,0:00:01.00,0:00:02.00,TLmode,,0,0,0,,A\n\
             Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,one\n"
        ),
        "{file}"
    );
    assert!(
        file.contains(
            "Dialogue: 0,0:00:00.00,0:00:00.00,TLmode,,0,0,0,,\n\
             Dialogue: 0,0:00:00.00,0:00:00.00,Default,,0,0,0,,five"
        ),
        "{file}"
    );
    assert!(session.undo());
    assert!(session.document().script_info(b"TLMode").is_none());
    assert_eq!(decode_styles(session.document()).len(), 1);
    assert_eq!(tl_texts(&session)[0], "A/");
}

#[test]
fn pasted_srt_blocks_give_their_text_up_to_the_last_block() {
    assert_eq!(
        pasted(
            "1\n00:00:01,000 --> 00:00:02,000\nHello\nthere\n\n\
             2\n00:00:03,000 --> 00:00:04,000\nWorld\n",
            "srt"
        ),
        ["A/Hello\\Nthere", "B/World"]
    );
    assert_eq!(
        pasted(
            "1\r\n00:00:01,000 --> 00:00:02,000\r\nHello\r\n\r\n\
             2\r\n00:00:03,000 --> 00:00:04,000\r\nWorld\r\n\r\n",
            "SRT"
        ),
        ["A/Hello", "B/World"]
    );
    assert_eq!(pasted("one\r\n\r\n", "txt"), ["A/one", "B/"]);
    assert_eq!(
        pasted(
            "[Events]\nDialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,Hello\n",
            "ASS"
        ),
        ["A/Hello", "B/"]
    );
}
