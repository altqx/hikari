#![forbid(unsafe_code)]

use hikari_helper_framing::{encode, Header};

/// The "Mixed" script of `tests/support/perf/generated_scripts.cpp`, byte for byte.
pub fn mixed_ass(lines: usize) -> Vec<u8> {
    let mut s = String::from(
        "[Script Info]\nScriptType: v4.00+\nPlayResX: 1920\nPlayResY: 1080\n\n\
         [V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, \
         BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, \
         Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n\
         Style: Default,Arial,48,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,1,\
         2,20,20,20,1\n\n\
         [Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
    );
    for i in 0..lines {
        let start = i as u64 * 1_000;
        s += if i.is_multiple_of(50) {
            "Comment: 0,"
        } else {
            "Dialogue: 0,"
        };
        s += &format!(
            "{},{},Default,,0,0,0,,",
            timestamp(start),
            timestamp(start + 900)
        );
        s += &mixed_text(i);
        s.push('\n');
    }
    s.into_bytes()
}

/// [`mixed_ass`] with an embedded `[Fonts]` attachment of `font_bytes` raw bytes, matching `core_perf.cpp`.
pub fn mixed_ass_with_fonts(lines: usize, font_bytes: usize) -> Vec<u8> {
    let mut out = mixed_ass(lines);
    if font_bytes == 0 {
        return out;
    }
    out.extend_from_slice(b"\n[Fonts]\nfontname: generated_0.ttf\n");
    let font: Vec<u8> = (0..font_bytes)
        .map(|i| ((i as u32).wrapping_mul(2_654_435_761) >> 24) as u8)
        .collect();
    let mut col = 0usize;
    let mut put = |v: u8, out: &mut Vec<u8>| {
        if col == 80 {
            out.push(b'\n');
            col = 0;
        }
        out.push((v & 63) + 33);
        col += 1;
    };
    for (pos, chunk) in font.chunks(3).enumerate().map(|(i, c)| (i * 3, c)) {
        let mut src = [0u8; 3];
        src[..chunk.len()].copy_from_slice(chunk);
        let dst = [
            src[0] >> 2,
            ((src[0] & 3) << 4) | (src[1] >> 4),
            ((src[1] & 15) << 2) | (src[2] >> 6),
            src[2] & 63,
        ];
        let chars = (font.len() - pos + 1).min(4);
        for &d in &dst[..chars] {
            put(d, &mut out);
        }
    }
    if col > 0 {
        out.push(b'\n');
    }
    out
}

/// TLMode ASS script matching `tests/perf/core_perf.cpp`'s `generateScript(lines, {.tlMode = true})`.
pub fn tlmode_ass(lines: usize) -> Vec<u8> {
    let mut s = String::from(
        "[Script Info]\nScriptType: v4.00+\nTLMode: Yes\nTLMode Style: TLMode Original\n\n\
         [Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
    );
    for i in 0..lines {
        let start = i as u64 * 1_000;
        let ts_start = timestamp(start);
        let ts_end = timestamp(start + 900);
        s += &format!(
            "Comment: 0,{ts_start},{ts_end},TLMode Original,,0,0,0,,Original {i}\n\
             Dialogue: 0,{ts_start},{ts_end},Default,,0,0,0,,{{\\i1}}Line {i}{{\\i0}} with some text\n"
        );
    }
    s.into_bytes()
}

fn timestamp(ms: u64) -> String {
    format!(
        "{}:{:02}:{:02}.{:02}",
        ms / 3_600_000,
        ms / 60_000 % 60,
        ms / 1_000 % 60,
        ms / 10 % 100
    )
}

fn mixed_text(i: usize) -> String {
    let mut text = String::new();
    if i.is_multiple_of(10) {
        text += &format!(
            "{{\\pos({},{})\\c&H{}&}}",
            320 + i % 640,
            40 + i % 600,
            100_000 + i % 800_000
        );
    }
    if i.is_multiple_of(13) {
        text += &format!("{{hidden note {i}}}");
    }
    text += &format!("{{\\i1}}Line {i}{{\\i0}} with some text");
    if i.is_multiple_of(7) {
        for _ in 0..6 {
            text += " and a longer clause that wraps across the Grid column";
        }
    }
    if i.is_multiple_of(17) {
        text += "\\Nsecond row";
    }
    text
}

/// An Aegisub keyframe file listing every 12th of `frames` frames.
pub fn aegisub_keyframes(frames: usize) -> Vec<u8> {
    let mut s = String::from("# keyframe format v1\nfps 0\n");
    for frame in (0..frames).step_by(12) {
        s += &format!("{frame}\n");
    }
    s.into_bytes()
}

/// An After Effects 6.0 keyframe file of `frames` frames, laid out as Mocha exports a 1080p track.
pub fn ae_motion_data(frames: usize) -> Vec<u8> {
    let mut s = String::from(
        "Adobe After Effects 6.0 Keyframe Data\n\n\tUnits Per Second\t23.976\n\tSource Width\t1920\n\
         \tSource Height\t1080\n\tSource Pixel Aspect Ratio\t1\n\tComp Pixel Aspect Ratio\t1\n\n\
         Position\n\tFrame\tX pixels\tY pixels\tZ pixels\n",
    );
    for frame in 0..frames {
        let t = frame as f64;
        s += &format!(
            "\t{frame}\t{:.3}\t{:.3}\t0\n",
            960.0 + t * 0.731,
            540.0 - t * 0.417
        );
    }
    s += "\nScale\n\tFrame\tX percent\tY percent\tZ percent\n";
    for frame in 0..frames {
        let percent = 100.0 + frame as f64 * 0.01;
        s += &format!("\t{frame}\t{percent:.3}\t{percent:.3}\t0\n");
    }
    s += "\nRotation\n\tFrame\tDegrees\n";
    for frame in 0..frames {
        s += &format!("\t{frame}\t{:.3}\n", frame as f64 * 0.05 - 2.0);
    }
    s += "\nEnd of Keyframe Data\n";
    s.into_bytes()
}

/// `frames` helper frames back to back, each with a `payload_len`-byte payload.
pub fn framed_stream(frames: usize, payload_len: usize) -> Vec<u8> {
    let payload: Vec<u8> = (0..payload_len).map(|i| i as u8).collect();
    (0..frames)
        .flat_map(|i| {
            let header = Header {
                kind: 1,
                code: (i % 7) as u16,
                session: 1,
                run: 2,
                request: i as u64,
            };
            encode(&header, &payload).expect("a small payload fits")
        })
        .collect()
}

/// `lines` styled ASS dialogue texts with override blocks, transforms and inline formatting.
pub fn tagged_lines(lines: usize) -> Vec<String> {
    (0..lines)
        .map(|i| {
            format!(
                "{{\\an8\\pos({},{})\\bord2\\blur1.5\\c&H{:06X}&\\t(0,500,\\fscx120\\blur3)}}Line {i} {{\\i1}}styled{{\\i0}}{{note}}",
                320 + i % 640,
                40 + i % 600,
                (i * 7919) & 0xFF_FFFF
            )
        })
        .collect()
}

/// ASS script matching `tests/perf/tools_perf.cpp`'s `generateShiftScript`.
pub fn shift_times_ass(lines: usize) -> Vec<u8> {
    let mut s = String::with_capacity(lines * 96 + 128);
    s.push_str(
        "[Script Info]\nScriptType: v4.00+\n\n[Events]\n\
         Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
    );
    for i in 0..lines {
        let start_ms = i as u64 * 2000 + 100;
        let end_ms = start_ms + 1500;
        let style = if i.is_multiple_of(4) {
            "Sign"
        } else {
            "Default"
        };
        s += &format!(
            "Dialogue: 0,{},{},{style},,0,0,0,,{{\\i1}}Line {i}{{\\i0}} sample text\n",
            timestamp(start_ms),
            timestamp(end_ms),
        );
    }
    s.into_bytes()
}

/// ASS script matching `tests/perf/tools_perf.cpp`'s `generateResampleScript`.
pub fn resample_ass(lines: usize, tagged: bool) -> Vec<u8> {
    let mut s = String::with_capacity(lines * 112 + 512);
    s.push_str(
        "[Script Info]\nScriptType: v4.00+\nPlayResX: 1280\nPlayResY: 720\n\n\
         [V4+ Styles]\n\
         Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, \
         Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, \
         MarginR, MarginV, Encoding\n\
         Style: Default,Arial,40,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,1,2,20,20,20,1\n\n\
         [Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
    );
    for i in 0..lines {
        let start_ms = i as u64 * 1000;
        let end_ms = start_ms + 900;
        if tagged {
            s += &format!(
                "Dialogue: 0,{},{},Default,,10,10,15,,{{\\pos({},{})\\fs36\\bord2.5}}Line {i}\n",
                timestamp(start_ms),
                timestamp(end_ms),
                100 + (i % 800),
                80 + (i % 500),
            );
        } else {
            s += &format!(
                "Dialogue: 0,{},{},Default,,0,0,0,,Plain dialogue line {i}\n",
                timestamp(start_ms),
                timestamp(end_ms),
            );
        }
    }
    s.into_bytes()
}

/// One `bytes`-byte JSON line followed by `\n`, for chunked line-framing benchmarks.
pub fn long_json_line(bytes: usize) -> Vec<u8> {
    let mut out = vec![b'x'; bytes];
    out.push(b'\n');
    out
}

/// `lines` newline-delimited JSON-RPC notifications concatenated into one burst buffer.
pub fn json_lines_burst(lines: usize) -> Vec<u8> {
    let line =
        b"{\"jsonrpc\":\"2.0\",\"method\":\"session/update\",\"params\":{\"text\":\"ok\"}}\n";
    let mut out = Vec::with_capacity(lines * line.len());
    for _ in 0..lines {
        out.extend_from_slice(line);
    }
    out
}

/// The `core_perf.cpp` script generator (plain or TLMode), byte for byte.
pub fn core_perf_ass(lines: usize, tl_mode: bool) -> Vec<u8> {
    let mut s = String::from("[Script Info]\nScriptType: v4.00+\n");
    if tl_mode {
        s += "TLMode: Yes\nTLMode Style: TLMode Original\n";
    }
    s += "\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n";
    for i in 0..lines {
        let start = i as u64 * 1_000;
        let end = start + 900;
        if tl_mode {
            s += &format!(
                "Comment: 0,{},{},TLMode Original,,0,0,0,,Original {i}\n",
                timestamp(start),
                timestamp(end)
            );
        }
        s += &format!(
            "Dialogue: 0,{},{},Default,,0,0,0,,{{\\i1}}Line {i}{{\\i0}} with some text\n",
            timestamp(start),
            timestamp(end)
        );
    }
    s.into_bytes()
}

/// Equivalent `.hss` script matching [`core_perf_ass`] (`tl_mode = false`) line for line.
pub fn core_perf_hss(lines: usize) -> Vec<u8> {
    const BASE32: &[u8; 32] = b"abcdefghijklmnopqrstuvwxyz234567";
    let mut s = String::with_capacity(lines * 96 + 64);
    s.push_str("HikariSub Source 1\nseed: a2b3c4d5\n");
    for i in 0..lines {
        let mut id = [b'a'; 8];
        let mut v = i;
        for slot in id.iter_mut().rev() {
            *slot = BASE32[v & 31];
            v >>= 5;
        }
        let id_str = std::str::from_utf8(&id).expect("ASCII base32");
        let start = i as u64 * 1_000;
        let end = start + 900;
        let ts = |ms: u64| {
            let secs = ms / 1_000;
            let frac = ms % 1_000;
            let h = secs / 3_600;
            let m = (secs / 60) % 60;
            let sc = secs % 60;
            let mut out = if h > 0 {
                format!("{h}:{m:02}:{sc:02}")
            } else if m > 0 {
                format!("{m}:{sc:02}")
            } else {
                format!("{sc}")
            };
            if frac > 0 {
                let mut f = format!("{frac:03}");
                while f.ends_with('0') {
                    f.pop();
                }
                out.push('.');
                out.push_str(&f);
            }
            out
        };
        s += &format!(
            "\n@{id_str} {} {}\nstyle: Default\n> {{\\i1}}Line {i}{{\\i0}} with some text\n",
            ts(start),
            ts(end)
        );
    }
    s.into_bytes()
}

/// Deterministic payload matching `base64_perf.cpp`.
pub fn base64_payload(size: usize) -> Vec<u8> {
    let mut out = vec![0u8; size];
    let mut s = 0x1704_2026_u32;
    for byte in &mut out {
        s = s.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        *byte = (s >> 24) as u8;
    }
    out
}

/// x264 2-pass stats file of at least `target_bytes`, matching `keyframes_perf.cpp`.
pub fn x264_stats(target_bytes: usize) -> Vec<u8> {
    let mut text = String::with_capacity(target_bytes + 256);
    text.push_str("#options: 1920x1080 fps=24000/1001 keyint=250 min-keyint=23\n");
    let mut frame = 0usize;
    while text.len() < target_bytes {
        let kind = if frame.is_multiple_of(250) {
            'I'
        } else if frame.is_multiple_of(3) {
            'P'
        } else {
            'b'
        };
        text.push_str(&format!(
            "in:{frame} out:{frame} type:{kind} dur:2 cpbdur:2 q:23.00 aq:22.00 tex:123456 mv:7890 misc:1234 imb:56 pmb:78 smb:90 d:- ref:0 ;\n"
        ));
        frame += 1;
    }
    text.into_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_mixed_script_round_trips_and_matches_the_cpp_generator() {
        let bytes = mixed_ass(100);
        let text = String::from_utf8(bytes.clone()).expect("ASCII");
        assert!(text.contains(
            "\nComment: 0,0:00:00.00,0:00:00.90,Default,,0,0,0,,{\\pos(320,40)\\c&H100000&}{hidden note 0}\
             {\\i1}Line 0{\\i0} with some text"
        ));
        assert!(text.contains(
            "\nDialogue: 0,0:00:01.00,0:00:01.90,Default,,0,0,0,,{\\i1}Line 1{\\i0} with some text\n"
        ));
        assert_eq!(
            text.lines()
                .filter(|l| l.starts_with("Dialogue: ") || l.starts_with("Comment: "))
                .count(),
            100
        );
        let loaded = hikari_ass::load_ass(&bytes);
        assert_eq!(
            hikari_ass::encode_ass(&loaded.document, hikari_ass::SaveOptions::default()),
            bytes
        );
        let with_fonts = mixed_ass_with_fonts(10, 256);
        let loaded_fonts = hikari_ass::load_ass(&with_fonts);
        assert_eq!(
            hikari_ass::encode_ass(&loaded_fonts.document, hikari_ass::SaveOptions::default()),
            with_fonts
        );
    }

    #[test]
    fn every_input_parses_in_full() {
        assert_eq!(
            hikari_keyframes::parse(&aegisub_keyframes(120)).len(),
            10 + 1
        );
        let stream = framed_stream(5, 16);
        let mut decoder = hikari_helper_framing::Decoder::new();
        decoder.feed(&stream);
        let mut frames = 0;
        while decoder.take_frame().is_some() {
            frames += 1;
        }
        assert_eq!(frames, 5);
        assert!(!decoder.failed());
        let lines = tagged_lines(5);
        assert_eq!(lines.len(), 5);
        assert!(!hikari_override_tags::tokenize(&lines[0]).is_empty());

        let long = long_json_line(256);
        let mut framer = hikari_helper_framing::LineFramer::new(1024);
        for chunk in long.chunks(64) {
            framer.feed(chunk);
            while let Some(item) = framer.take_line() {
                assert_eq!(framer.line(&item).len(), 256);
            }
        }
        assert!(!framer.exceeded());

        let burst = json_lines_burst(5);
        framer.reset();
        framer.feed(&burst);
        let mut seen = 0;
        while framer.take_line().is_some() {
            seen += 1;
        }
        assert_eq!(seen, 5);
    }
}
