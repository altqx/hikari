use hikari_ass::load_ass;
use hikari_document::SubtitleDocument;

pub const LINES_50K: usize = 50_000;

pub fn mixed_script_50k(play_res: &str, extra_events: &str) -> SubtitleDocument {
    let mut s = String::with_capacity(LINES_50K * 96 + 1024);
    s.push_str("[Script Info]\nScriptType: v4.00+\n");
    s.push_str(play_res);
    s.push_str(
        "\n[V4+ Styles]\n\
         Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, \
         Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, \
         Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n",
    );
    for name in ["Default", "Top", "Sign"] {
        s.push_str("Style: ");
        s.push_str(name);
        s.push_str(
            ",Arial,48,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\n",
        );
    }
    s.push_str(
        "\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
    );
    let styles = ["Default", "Top", "Sign"];
    let actors = ["Alice", "Bob", "Carol", ""];
    for i in 0..LINES_50K {
        let start_cs = (i as u64) * 180;
        let end_cs = start_cs + 160;
        let fmt_t = |cs: u64| {
            let h = cs / 360_000;
            let m = (cs / 6_000) % 60;
            let sec = (cs / 100) % 60;
            let c = cs % 100;
            format!("{h}:{m:02}:{sec:02}.{c:02}")
        };
        let kind = if i % 11 == 0 { "Comment" } else { "Dialogue" };
        let style = styles[i % styles.len()];
        let actor = actors[i % actors.len()];
        let text = match i % 5 {
            0 => format!("{{\\i1}}Line {i}{{\\i0}} with {{\\c&H00FF00&}}tags{{\\r}} and text"),
            1 => format!("Plain dialogue number {i} across two\\Nbalanced lines here"),
            2 => format!("{{\\k20}}ka{{\\k30}}ra{{\\k25}}oke {i} line"),
            3 => format!("日本語の字幕ライン {i} with mixed words"),
            _ => format!("Simple subtitle line {i} for editing"),
        };
        s.push_str(&format!(
            "{kind}: 0,{},{},{style},{actor},0,0,0,,{text}\n",
            fmt_t(start_cs),
            fmt_t(end_cs)
        ));
    }
    s.push_str(extra_events);
    SubtitleDocument::new(load_ass(s.as_bytes()).document)
}
