#![forbid(unsafe_code)]

use super::ebml::{K_MKV_EXTRACT_HEADER, mkv_extract_fonts};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub const FFMPEG_FIXTURES: &[&str] = &[
    "cfr.mkv",
    "vfr.mkv",
    "bframes.mkv",
    "longgop.mkv",
    "slowseek.mkv",
    "8k.mkv",
    "long.mkv",
    "longaudio.mkv",
    "audio.mkv",
    "audiodelay.mkv",
    "audioonly.mkv",
    "tracks.mkv",
    "unknown.mkv",
    "sar.mkv",
    "mkvextract.mkv",
    "yuv10.mkv",
    "keypoint.mkv",
    "fade.mkv",
    "color601.mkv",
    "color709.mkv",
    "color709full.mkv",
    "colorhd.mkv",
    "colorhdr.mkv",
    "subs-mp4.mp4",
    "subs-mov.mov",
    "dshow-cfr.avi",
    "dshow-vfr.wmv",
    "dshow-mpg.mpg",
];

const BITEXACT_ARGS: &[&str] = &[
    "-threads",
    "1",
    "-map_metadata:g",
    "-1",
    "-fflags",
    "+bitexact",
    "-flags:v",
    "+bitexact",
    "-flags:a",
    "+bitexact",
];

const VFR_FILTER: &str =
    "settb=1/1000,setpts=(150*floor(N/3)+30*gte(mod(N\\,3)\\,1)+50*gte(mod(N\\,3)\\,2))/(1000*TB)";

const COLOR_PATCHES: [[u8; 3]; 4] = [[180, 60, 200], [81, 90, 240], [145, 54, 34], [41, 240, 110]];

#[derive(Clone, Copy)]
enum Pattern {
    Index8,
    Index10,
    Color,
    KeyPoint,
    Fade,
    Sweep,
}

fn fill_index_8(buf: &mut [u8], w: usize, h: usize, index: usize) {
    let y_len = w * h;
    let uv_len = (w / 2) * (h / 2);
    for y in 0..h {
        let row = y * w;
        let by = (y * 4) / h;
        for x in 0..w {
            let bit = by * 4 + (x * 4) / w;
            buf[row + x] = if (index >> bit) & 1 != 0 { 235 } else { 16 };
        }
    }
    buf[y_len..y_len + 2 * uv_len].fill(128);
}

fn fill_index_10(buf: &mut [u8], w: usize, h: usize, index: usize) {
    let y_samples = w * h;
    let uv_samples = (w / 2) * (h / 2);
    for y in 0..h {
        let by = (y * 4) / h;
        for x in 0..w {
            let bit = by * 4 + (x * 4) / w;
            let sample: u16 = if (index >> bit) & 1 != 0 { 940 } else { 64 };
            let off = (y * w + x) * 2;
            buf[off..off + 2].copy_from_slice(&sample.to_le_bytes());
        }
    }
    let chroma = 512u16.to_le_bytes();
    for chunk in buf[y_samples * 2..(y_samples + 2 * uv_samples) * 2]
        .as_chunks_mut::<2>()
        .0
    {
        *chunk = chroma;
    }
}

fn fill_color(buf: &mut [u8], w: usize, h: usize) {
    let y_len = w * h;
    let cw = w / 2;
    let ch = h / 2;
    let uv_len = cw * ch;
    for y in 0..h {
        let qy = usize::from(y >= h / 2) * 2;
        for x in 0..w {
            let q = qy + usize::from(x >= w / 2);
            buf[y * w + x] = COLOR_PATCHES[q][0];
        }
    }
    for p in 0..2 {
        let base = y_len + p * uv_len;
        for y in 0..ch {
            let qy = usize::from(y >= ch / 2) * 2;
            for x in 0..cw {
                let q = qy + usize::from(x >= cw / 2);
                buf[base + y * cw + x] = COLOR_PATCHES[q][p + 1];
            }
        }
    }
}

fn fill_keypoint(buf: &mut [u8], w: usize, h: usize, index: usize) {
    let y_len = w * h;
    let uv_len = (w / 2) * (h / 2);
    let shown = (10..=21).contains(&index);
    for y in 0..h {
        let in_y = shown && (64..176).contains(&y);
        for x in 0..w {
            buf[y * w + x] = if in_y && (96..224).contains(&x) {
                235
            } else {
                16
            };
        }
    }
    buf[y_len..y_len + 2 * uv_len].fill(128);
}

fn fill_fade(buf: &mut [u8], w: usize, h: usize, index: usize) {
    let y_len = w * h;
    let uv_len = (w / 2) * (h / 2);
    let i = index as i32;
    let shown = if i < 9 {
        ((i - 4 + 1) as f64 / (9 - 4 + 1) as f64).max(0.0)
    } else if i >= 30 {
        (1.0 - (i - 30 + 1) as f64 / (35 - 30 + 1) as f64).max(0.0)
    } else {
        1.0
    };
    let box_val = (16.0 + (shown * 180.0).round()) as u8;
    for y in 0..h {
        let in_y = (64..176).contains(&y);
        for x in 0..w {
            buf[y * w + x] = if in_y && (96..224).contains(&x) {
                box_val
            } else {
                16
            };
        }
    }
    buf[y_len..y_len + 2 * uv_len].fill(128);
}

fn fill_sweep(buf: &mut [u8], w: usize, h: usize, index: usize) {
    let y_len = w * h;
    let cw = w / 2;
    let ch = h / 2;
    let uv_len = cw * ch;
    for y in 0..h {
        let row = y * w;
        let yi = y + 3 * index;
        for x in 0..w {
            buf[row + x] = (((x + 5 * index) ^ yi) & 0xFF) as u8;
        }
    }
    for p in 1..=2 {
        let base = y_len + (p - 1) * uv_len;
        for y in 0..ch {
            let row = base + y * cw;
            for x in 0..cw {
                buf[row + x] = ((x * p + y + index) & 0xFF) as u8;
            }
        }
    }
}

fn sawtooth_pcm(samples: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(samples * 4);
    for s in 0..samples {
        let v = (s % 32_768) as i16;
        out.extend_from_slice(&v.to_le_bytes());
        out.extend_from_slice(&v.wrapping_neg().to_le_bytes());
    }
    out
}

fn audio_only_pcm(samples: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(samples * 4);
    for s in 0..samples {
        let v = ((((s as i64) * 37) % 65_536) - 32_768) as i16;
        out.extend_from_slice(&v.to_le_bytes());
        out.extend_from_slice(&(v / 2).to_le_bytes());
    }
    out
}

fn run_ffmpeg_with_stdin<F>(ffmpeg: &Path, args: &[String], writer: F)
where
    F: FnOnce(&mut dyn Write) -> std::io::Result<()>,
{
    let mut child = Command::new(ffmpeg)
        .args(["-hide_banner", "-loglevel", "error", "-y"])
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap_or_else(|e| panic!("cannot start {}: {e}", ffmpeg.display()));

    let mut stdin = child.stdin.take().expect("piped stdin");
    let write_res = writer(&mut stdin);
    drop(stdin);

    let output = child.wait_with_output().expect("wait ffmpeg");
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        panic!(
            "ffmpeg failed ({}) for args {args:?}:\n{stderr}",
            output.status
        );
    }
    if let Err(e) = write_res {
        panic!("writing ffmpeg stdin failed for args {args:?}: {e}");
    }
}

fn run_ffmpeg_no_stdin(ffmpeg: &Path, args: &[String]) {
    let output = Command::new(ffmpeg)
        .args(["-nostdin", "-hide_banner", "-loglevel", "error", "-y"])
        .args(args)
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .output()
        .unwrap_or_else(|e| panic!("cannot start {}: {e}", ffmpeg.display()));
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        panic!(
            "ffmpeg failed ({}) for args {args:?}:\n{stderr}",
            output.status
        );
    }
}

fn push_all(args: &mut Vec<String>, items: &[&str]) {
    args.extend(items.iter().map(|s| (*s).to_owned()));
}

fn write_temp(scratch: &Path, name: &str, bytes: &[u8]) -> PathBuf {
    let path = scratch.join(name);
    fs::write(&path, bytes).unwrap_or_else(|e| panic!("cannot write {}: {e}", path.display()));
    path
}

fn generate_audio_only(ffmpeg: &Path, out: &Path) {
    let pcm = audio_only_pcm(96_256);
    let mut args = Vec::new();
    push_all(
        &mut args,
        &[
            "-f",
            "s16le",
            "-ar",
            "48000",
            "-ac",
            "2",
            "-i",
            "pipe:0",
            "-c:a",
            "pcm_s16le",
        ],
    );
    push_all(&mut args, BITEXACT_ARGS);
    push_all(&mut args, &["-f", "matroska"]);
    args.push(out.to_string_lossy().into_owned());
    run_ffmpeg_with_stdin(ffmpeg, &args, |stdin| stdin.write_all(&pcm));
}

fn generate_timed_subtitles(ffmpeg: &Path, name: &str, out: &Path, scratch: &Path) {
    let (format, srt) = match name {
        "subs-mp4.mp4" => (
            "mp4",
            "1\n00:00:01,668 --> 00:00:01,680\none\n\n2\n00:00:05,000 --> 00:00:06,502\ntwo\n",
        ),
        "subs-mov.mov" => (
            "mov",
            "1\n00:00:01,235 --> 00:00:01,735\none\n\n2\n00:00:02,469 --> 00:00:03,469\ntwo\n",
        ),
        other => panic!("unexpected timed subtitle fixture {other}"),
    };
    let srt_path = write_temp(scratch, &format!("{name}.srt"), srt.as_bytes());
    let mut args = Vec::new();
    push_all(&mut args, &["-i"]);
    args.push(srt_path.to_string_lossy().into_owned());
    push_all(&mut args, &["-c:s", "mov_text"]);
    push_all(&mut args, BITEXACT_ARGS);
    push_all(&mut args, &["-f", format]);
    args.push(out.to_string_lossy().into_owned());
    run_ffmpeg_no_stdin(ffmpeg, &args);
    let _ = fs::remove_file(&srt_path);
}

pub fn generate_ffmpeg_fixture(ffmpeg: &Path, name: &str, out: &Path, scratch: &Path) {
    match name {
        "audioonly.mkv" => {
            generate_audio_only(ffmpeg, out);
            return;
        }
        "subs-mp4.mp4" | "subs-mov.mov" => {
            generate_timed_subtitles(ffmpeg, name, out, scratch);
            return;
        }
        _ => {}
    }

    let (w, h): (usize, usize) = match name {
        "slowseek.mkv" => (1920, 1080),
        "colorhd.mkv" => (1280, 720),
        "8k.mkv" => (7680, 4320),
        "long.mkv" | "longaudio.mkv" => (64, 48),
        _ => (320, 240),
    };
    let frames: usize = match name {
        "8k.mkv" => 3,
        "long.mkv" => 24_000,
        "longaudio.mkv" => 480,
        "longgop.mkv" => 300,
        "slowseek.mkv" => 600,
        "color601.mkv" | "color709.mkv" | "color709full.mkv" | "colorhd.mkv" | "colorhdr.mkv" => 12,
        _ => 48,
    };
    let pattern = match name {
        "yuv10.mkv" => Pattern::Index10,
        "color601.mkv" | "color709.mkv" | "color709full.mkv" | "colorhd.mkv" | "colorhdr.mkv" => {
            Pattern::Color
        }
        "keypoint.mkv" => Pattern::KeyPoint,
        "fade.mkv" => Pattern::Fade,
        "slowseek.mkv" => Pattern::Sweep,
        _ => Pattern::Index8,
    };
    let pix_fmt = if matches!(pattern, Pattern::Index10) {
        "yuv420p10le"
    } else {
        "yuv420p"
    };

    let mut args = Vec::new();
    let mut temps = Vec::new();
    push_all(
        &mut args,
        &[
            "-f",
            "rawvideo",
            "-pix_fmt",
            pix_fmt,
            "-s",
            &format!("{w}x{h}"),
            "-r",
            "24000/1001",
            "-i",
            "pipe:0",
        ],
    );

    let has_audio = matches!(
        name,
        "audio.mkv" | "audiodelay.mkv" | "longaudio.mkv" | "tracks.mkv"
    );
    if has_audio {
        let samples = if name == "longaudio.mkv" {
            961_536
        } else {
            96_256
        };
        let pcm_path = write_temp(scratch, &format!("{name}.a0.pcm"), &sawtooth_pcm(samples));
        if name == "audiodelay.mkv" {
            push_all(&mut args, &["-itsoffset", "0.5"]);
        }
        push_all(
            &mut args,
            &["-f", "s16le", "-ar", "48000", "-ac", "2", "-i"],
        );
        args.push(pcm_path.to_string_lossy().into_owned());
        temps.push(pcm_path);
    }

    if name == "tracks.mkv" {
        let silence = vec![0u8; 96_256 * 4];
        let pcm2_path = write_temp(scratch, "tracks.a1.pcm", &silence);
        push_all(
            &mut args,
            &["-f", "s16le", "-ar", "48000", "-ac", "2", "-i"],
        );
        args.push(pcm2_path.to_string_lossy().into_owned());
        temps.push(pcm2_path);

        let srt_path = write_temp(
            scratch,
            "tracks.srt",
            b"1\n00:00:00,500 --> 00:00:01,500\nHello\n",
        );
        push_all(&mut args, &["-i"]);
        args.push(srt_path.to_string_lossy().into_owned());
        temps.push(srt_path);

        let meta = "\
;FFMETADATA1
[CHAPTER]
TIMEBASE=1/1000
START=0
END=1000
title=Opening
[CHAPTER]
TIMEBASE=1/1000
START=1000
END=2000
title=Second
";
        let meta_path = write_temp(scratch, "tracks.meta", meta.as_bytes());
        push_all(&mut args, &["-i"]);
        args.push(meta_path.to_string_lossy().into_owned());
        temps.push(meta_path);

        push_all(
            &mut args,
            &[
                "-map",
                "0:v",
                "-map",
                "1:a",
                "-map",
                "2:a",
                "-map",
                "3:s",
                "-map_chapters",
                "4",
            ],
        );
    } else if name == "mkvextract.mkv" {
        let ass = format!(
            "{K_MKV_EXTRACT_HEADER}\
Dialogue: 0,0:00:00.20,0:00:00.60,Default,,0,0,0,,Sign one\r\n\
Dialogue: 1,0:00:01.23,0:00:01.73,Default,Actor,0,0,0,,Sign two\r\n"
        );
        let ass_path = write_temp(scratch, "mkvextract.ass", ass.as_bytes());
        let srt_path = write_temp(
            scratch,
            "mkvextract.srt",
            b"1\n00:00:00,500 --> 00:00:01,500\nPierwsza\n",
        );
        push_all(&mut args, &["-i"]);
        args.push(ass_path.to_string_lossy().into_owned());
        push_all(&mut args, &["-i"]);
        args.push(srt_path.to_string_lossy().into_owned());
        temps.push(ass_path);
        temps.push(srt_path);
        push_all(&mut args, &["-map", "0:v", "-map", "1:s", "-map", "2:s"]);
    }

    if name == "vfr.mkv" || name == "dshow-vfr.wmv" {
        push_all(
            &mut args,
            &[
                "-vf",
                VFR_FILTER,
                "-fps_mode",
                "passthrough",
                "-enc_time_base",
                "1/1000",
            ],
        );
    } else if name == "sar.mkv" {
        push_all(&mut args, &["-vf", "setsar=32/27"]);
    }

    match name {
        "yuv10.mkv" => push_all(
            &mut args,
            &["-c:v", "ffv1", "-pix_fmt", "yuv420p10le", "-g", "12"],
        ),
        "dshow-vfr.wmv" => push_all(&mut args, &["-c:v", "wmv2", "-b:v", "2M", "-g", "12"]),
        "dshow-mpg.mpg" => push_all(
            &mut args,
            &["-c:v", "mpeg1video", "-b:v", "2M", "-g", "12", "-bf", "0"],
        ),
        _ => {
            let bitrate = match name {
                "long.mkv" | "longaudio.mkv" => "32k",
                "color601.mkv" | "color709.mkv" | "color709full.mkv" | "colorhd.mkv"
                | "keypoint.mkv" | "fade.mkv" => "8M",
                _ => "2M",
            };
            let gop = if name == "longgop.mkv" || name == "slowseek.mkv" {
                "600"
            } else {
                "12"
            };
            let bf = if name == "bframes.mkv" { "2" } else { "0" };
            push_all(
                &mut args,
                &["-c:v", "mpeg4", "-b:v", bitrate, "-g", gop, "-bf", bf],
            );
            if name == "dshow-cfr.avi" {
                push_all(&mut args, &["-vtag", "XVID"]);
            }
        }
    }

    match name {
        "color601.mkv" => push_all(
            &mut args,
            &[
                "-vf",
                "setparams=color_primaries=smpte170m:color_trc=smpte170m:colorspace=smpte170m:range=tv",
                "-colorspace",
                "smpte170m",
                "-color_primaries",
                "smpte170m",
                "-color_trc",
                "smpte170m",
                "-color_range",
                "tv",
            ],
        ),
        "color709.mkv" | "keypoint.mkv" | "fade.mkv" => push_all(
            &mut args,
            &[
                "-vf",
                "setparams=color_primaries=bt709:color_trc=bt709:colorspace=bt709:range=tv",
                "-colorspace",
                "bt709",
                "-color_primaries",
                "bt709",
                "-color_trc",
                "bt709",
                "-color_range",
                "tv",
            ],
        ),
        "color709full.mkv" => push_all(
            &mut args,
            &[
                "-vf",
                "setparams=color_primaries=bt709:color_trc=bt709:colorspace=bt709:range=pc",
                "-colorspace",
                "bt709",
                "-color_primaries",
                "bt709",
                "-color_trc",
                "bt709",
                "-color_range",
                "pc",
            ],
        ),
        "colorhdr.mkv" => push_all(
            &mut args,
            &[
                "-vf",
                "setparams=color_primaries=bt2020:color_trc=smpte2084:colorspace=bt2020nc:range=tv",
                "-colorspace",
                "bt2020nc",
                "-color_primaries",
                "bt2020",
                "-color_trc",
                "smpte2084",
                "-color_range",
                "tv",
            ],
        ),
        _ => {}
    }

    if has_audio {
        push_all(&mut args, &["-c:a", "pcm_s16le"]);
    }
    if name == "tracks.mkv" {
        push_all(
            &mut args,
            &[
                "-c:s",
                "srt",
                "-metadata:s:a:0",
                "language=eng",
                "-metadata:s:a:0",
                "title=Main",
                "-metadata:s:a:1",
                "language=jpn",
                "-metadata:s:a:1",
                "title=Commentary",
                "-metadata:s:s:0",
                "language=eng",
            ],
        );
    } else if name == "mkvextract.mkv" {
        push_all(
            &mut args,
            &[
                "-c:s:0",
                "ass",
                "-c:s:1",
                "srt",
                "-metadata:s:s:0",
                "language=eng",
                "-metadata:s:s:0",
                "title=Signs",
                "-metadata:s:s:1",
                "language=pol",
                "-metadata:s:s:1",
                "title=Full",
            ],
        );
        for (i, font) in mkv_extract_fonts().into_iter().enumerate() {
            let font_path = write_temp(scratch, &format!("mkvextract-font-{i}.bin"), &font.data);
            push_all(&mut args, &["-attach"]);
            args.push(font_path.to_string_lossy().into_owned());
            args.push(format!("-metadata:s:t:{i}"));
            args.push(format!("filename={}", font.filename));
            args.push(format!("-metadata:s:t:{i}"));
            args.push(format!("mimetype={}", font.mimetype));
            temps.push(font_path);
        }
    }

    if name == "unknown.mkv" {
        push_all(&mut args, &["-live", "1"]);
    }

    push_all(&mut args, BITEXACT_ARGS);

    let container = match name {
        "dshow-cfr.avi" => "avi",
        "dshow-vfr.wmv" => "asf",
        "dshow-mpg.mpg" => "mpeg",
        _ => "matroska",
    };
    push_all(&mut args, &["-f", container]);
    args.push(out.to_string_lossy().into_owned());

    let frame_bytes = if matches!(pattern, Pattern::Index10) {
        (w * h + 2 * (w / 2) * (h / 2)) * 2
    } else {
        w * h + 2 * (w / 2) * (h / 2)
    };
    let mut frame_buf = vec![0u8; frame_bytes];
    if matches!(pattern, Pattern::Color) {
        fill_color(&mut frame_buf, w, h);
    }

    run_ffmpeg_with_stdin(ffmpeg, &args, |stdin| {
        for i in 0..frames {
            match pattern {
                Pattern::Index8 => fill_index_8(&mut frame_buf, w, h, i),
                Pattern::Index10 => fill_index_10(&mut frame_buf, w, h, i),
                Pattern::Color => {}
                Pattern::KeyPoint => fill_keypoint(&mut frame_buf, w, h, i),
                Pattern::Fade => fill_fade(&mut frame_buf, w, h, i),
                Pattern::Sweep => fill_sweep(&mut frame_buf, w, h, i),
            }
            stdin.write_all(&frame_buf)?;
        }
        Ok(())
    });

    for temp in temps {
        let _ = fs::remove_file(temp);
    }
}
