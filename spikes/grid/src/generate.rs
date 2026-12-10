use std::fmt::Write as _;
use std::fs;
use std::io;
use std::path::Path;

fn format_ass_time(ms: u64, out: &mut String) {
    let h = ms / 3_600_000;
    let m = (ms / 60_000) % 60;
    let s = (ms / 1_000) % 60;
    let cs = (ms / 10) % 100;
    let _ = write!(out, "{h}:{m:02}:{s:02}.{cs:02}");
}

const MULTILINGUAL: [&str; 7] = [
    "日本語の字幕テスト",
    "한국어 자막 테스트",
    "اختبار الترجمة العربية",
    "ทดสอบซับไตเติลภาษาไทย",
    "தமிழ் துணைத்தலைப்பு",
    "Cafe\u{0301} pin\u{0303}ata na\u{0308}ive",
    "Scene cue 🎬✨",
];

const KARAOKE: [&str; 11] = [
    "ka", "ra", "o", "ke", "no", "u", "ta", "wo", "ki", "mi", "ni",
];

const STYLES: [&str; 4] = ["Default", "Sign", "Top", "Song"];
const ACTORS: [&str; 5] = ["", "Haruka", "Kenji", "Narrator", "Choir"];

/// Deterministically generates a synthetic ASS script with `lines` events.
/// Modelled on `tests/support/perf/generated_scripts.cpp` (`ScriptKind::Mixed`)
/// plus CJK, RTL, Thai, Tamil, combining-mark, emoji, and karaoke lines.
pub fn generate_ass(lines: usize) -> String {
    let mut out = String::with_capacity(lines * 140 + 512);
    out.push_str(
        "[Script Info]\n\
         ScriptType: v4.00+\n\
         PlayResX: 1920\n\
         PlayResY: 1080\n\n\
         [V4+ Styles]\n\
         Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n\
         Style: Default,Arial,48,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,1,2,20,20,20,1\n\
         Style: Sign,Arial,42,&H00E8F0FF,&H000000FF,&H00000000,&H00000000,1,0,0,0,100,100,0,0,1,2,0,8,20,20,20,1\n\
         Style: Top,Arial,44,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,1,8,20,20,20,1\n\
         Style: Song,Arial,44,&H00FFE080,&H00FFFFFF,&H00000000,&H00000000,0,1,0,0,100,100,0,0,1,2,1,2,20,20,20,1\n\n\
         [Events]\n\
         Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
    );

    for i in 0..lines {
        let start = (i as u64) * 1_000;
        let end = start + 900 + ((i % 7) as u64) * 350;
        let comment = i % 50 == 0;
        let layer = i % 3;
        let style = STYLES[i % STYLES.len()];
        let actor = ACTORS[i % ACTORS.len()];
        let effect = if i % 29 == 0 { "fx" } else { "" };

        if comment {
            out.push_str("Comment: ");
        } else {
            out.push_str("Dialogue: ");
        }
        let _ = write!(out, "{layer},");
        format_ass_time(start, &mut out);
        out.push(',');
        format_ass_time(end, &mut out);
        let _ = write!(out, ",{style},{actor},0,0,0,{effect},");

        if i % 11 == 0 {
            for s in 0..8 {
                let _ = write!(
                    out,
                    "{{\\k{}}}{}",
                    15 + (i + s) % 20,
                    KARAOKE[(i + s) % KARAOKE.len()]
                );
            }
        } else {
            if i % 10 == 0 {
                let _ = write!(
                    out,
                    "{{\\pos({},{})\\c&H{:06X}&}}",
                    320 + i % 640,
                    40 + i % 600,
                    100_000 + (i * 997) % 800_000
                );
            }
            if i % 13 == 0 {
                let _ = write!(out, "{{hidden note {i}}}");
            }
            let _ = write!(out, "{{\\i1}}Line {i}{{\\i0}} with some text");
            if i % 19 == 0 {
                out.push(' ');
                out.push_str(MULTILINGUAL[(i / 19) % MULTILINGUAL.len()]);
            }
            if i % 7 == 0 {
                for _ in 0..6 {
                    out.push_str(" and a longer clause that wraps across the Grid column");
                }
            }
            if i % 17 == 0 {
                out.push_str("\\Nsecond row");
            }
        }
        out.push('\n');
    }

    out
}

pub fn write_generated_ass(path: &Path, lines: usize) -> io::Result<(usize, String)> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let content = generate_ass(lines);
    let sha = crate::metrics::sha256_hex(content.as_bytes());
    let len = content.len();
    fs::write(path, content.as_bytes())?;
    Ok((len, sha))
}
