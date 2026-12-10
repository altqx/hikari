//! Checks of the owner types against FFMS2 on the test fixtures. `ffms2_bridge_tests` runs each as a gtest case:
//! cargo can't link FFMS2, so they live here rather than in `#[test]`s.

use crate::media::{
    AudioProperties, AudioSource, Delay, Index, Indexer, Resampler, TrackText, VideoSource,
    chapters, pixel_format, subtitles,
};
use crate::sys::{TRACK_ATTACHMENT, TRACK_AUDIO, TRACK_SUBTITLE, TRACK_VIDEO};
use std::fmt::Debug;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;

type Check = fn(&Fixtures) -> Result<(), String>;

pub struct Fixtures<'a> {
    pub generated: &'a Path,
    pub webm: &'a Path,
}

impl Fixtures<'_> {
    fn path(&self, name: &str) -> Vec<u8> {
        utf8(&self.generated.join(name))
    }
}

fn utf8(path: &Path) -> Vec<u8> {
    path.to_string_lossy().into_owned().into_bytes()
}

pub const CHECKS: &[(&str, Check)] = &[
    (
        "ConstantRateVideoIndexesAndDecodesExactFrames",
        constant_rate_video,
    ),
    ("AnIndexFileRoundTripsAndBelongsOnlyToItsSource", index_file),
    ("AudioReadsSamplesAndConvertsForDisplay", audio),
    ("AResamplerConvertsToFloatAndFlushes", resampler),
    (
        "TracksGiveTheirNamesLanguagesCodecsAndChapters",
        tracks_and_chapters,
    ),
    (
        "SubtitleTracksGiveTheirPacketsAndExtradata",
        subtitle_packets,
    ),
    ("AttachmentsComeWithTheirNamesAndBytes", attachments),
    ("AMissingFileFailsWithFfms2sText", missing_file),
    ("ACancelledIndexingFails", cancelled_indexing),
    (
        "APanicInACallbackStopsTheOperationAndComesBackAfterIt",
        panicking_callback,
    ),
    ("EveryWebmFileDecodesItsFirstFrame", webm_files),
];

fn expect<T: PartialEq + Debug>(what: &str, got: T, want: T) -> Result<(), String> {
    if got == want {
        Ok(())
    } else {
        Err(format!("{what}: got {got:?}, want {want:?}"))
    }
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

fn index(path: &[u8], audio: Option<Option<i32>>) -> Result<Index, String> {
    let mut indexer = Indexer::open(path).map_err(|e| text(&e.0))?;
    if let Some(track) = audio {
        indexer.index_audio(track);
    }
    indexer.index(false, |_, _| true).map_err(|e| text(&e.0))
}

/// The frame number the fixture generator draws as 16 cells of black or white.
fn barcode(pixels: &[u8], stride: usize, width: i32, height: i32) -> i32 {
    let mut value = 0;
    for by in 0..4 {
        for bx in 0..4 {
            let x = usize::try_from((2 * bx + 1) * width / 8).unwrap_or(0);
            let y = usize::try_from((2 * by + 1) * height / 8).unwrap_or(0);
            let at = y * stride + x * 4;
            let luma = pixels.get(at..at + 3).map_or(0, |p| {
                (i32::from(p[0]) + i32::from(p[1]) + i32::from(p[2])) / 3
            });
            if luma > 128 {
                value |= 1 << (by * 4 + bx);
            }
        }
    }
    value
}

fn constant_rate_video(fixtures: &Fixtures) -> Result<(), String> {
    let path = fixtures.path("cfr.mkv");
    let indexer = Indexer::open(&path).map_err(|e| text(&e.0))?;
    expect("track 0's type", indexer.track_type(0), TRACK_VIDEO)?;
    let mut progress = Vec::new();
    let index = indexer
        .index(false, |done, total| {
            progress.push((done, total));
            true
        })
        .map_err(|e| text(&e.0))?;
    let (done, total) = progress.last().copied().ok_or("no progress")?;
    expect("the last progress", done, total)?;
    expect(
        "the first video track",
        index.first_track(TRACK_VIDEO),
        Some(0),
    )?;
    expect(
        "the first audio track",
        index.first_track(TRACK_AUDIO),
        None,
    )?;

    let mut video = VideoSource::open(&path, 0, &index, 1).map_err(|e| text(&e.0))?;
    let properties = video.properties();
    expect("frames", properties.frames, 48)?;
    expect(
        "rate",
        (properties.fps_num, properties.fps_den),
        (24_000, 1001),
    )?;
    expect(
        "sample aspect",
        (properties.sar_num, properties.sar_den),
        (1, 1),
    )?;
    let keyframes: Vec<i32> = (0..properties.frames)
        .filter(|frame| {
            video
                .frame_info(*frame)
                .is_some_and(|(_, keyframe)| keyframe)
        })
        .collect();
    expect("keyframes", keyframes, vec![0, 12, 24, 36])?;
    expect("frame info past the end", video.frame_info(48), None)?;

    let first = video.frame(0).map_err(|e| text(&e.0))?;
    expect(
        "encoded size",
        (first.encoded_width, first.encoded_height),
        (320, 240),
    )?;
    expect(
        "colour",
        (
            first.color_space,
            first.color_range,
            first.primaries,
            first.transfer,
        ),
        (2, 0, 2, 2),
    )?;
    let format = pixel_format(first.encoded_pixel_format).ok_or("no pixel format")?;
    expect("pixel format", text(&format.name), "yuv420p".to_owned())?;
    expect(
        "pixel format shape",
        (
            format.rgb,
            format.components,
            format.chroma_shift_x,
            format.chroma_shift_y,
            format.bit_depth,
        ),
        (false, 3, 1, 1, 8),
    )?;

    video.output_bgra(320, 240).map_err(|e| text(&e.0))?;
    for frame in [0, 1, 23, 47, 12] {
        let view = video.frame(frame).map_err(|e| text(&e.0))?;
        expect("BGRA size", (view.width, view.height), (320, 240))?;
        if view.stride < 320 * 4 || view.pixels.len() < view.stride * 240 {
            return Err(format!(
                "frame {frame}: stride {} over {} bytes",
                view.stride,
                view.pixels.len()
            ));
        }
        expect(
            "barcode",
            barcode(view.pixels, view.stride, view.width, view.height),
            frame,
        )?;
    }
    if video.frame(48).is_ok() {
        return Err("frame 48 of 48 decoded".to_owned());
    }
    Ok(())
}

fn index_file(fixtures: &Fixtures) -> Result<(), String> {
    let source = fixtures.path("cfr.mkv");
    let file = std::env::temp_dir().join(format!(
        "hikari-ffms2-bridge-{}.ffindex",
        std::process::id()
    ));
    let result = (|| {
        index(&source, None)?
            .write(&utf8(&file))
            .map_err(|e| text(&e.0))?;
        let read = Index::read(&utf8(&file)).map_err(|e| text(&e.0))?;
        read.belongs_to(&source).map_err(|e| text(&e.0))?;
        if read.belongs_to(&fixtures.path("vfr.mkv")).is_ok() {
            return Err("cfr's index belongs to vfr.mkv".to_owned());
        }
        expect("tracks", read.track_count() >= 1, true)?;
        let mut video = VideoSource::open(&source, 0, &read, 1).map_err(|e| text(&e.0))?;
        video.frame(5).map(|_| ()).map_err(|e| text(&e.0))
    })();
    let _ = std::fs::remove_file(&file);
    if Index::read(b"").is_ok() {
        return Err("an empty index path read".to_owned());
    }
    result
}

fn audio(fixtures: &Fixtures) -> Result<(), String> {
    let path = fixtures.path("audio.mkv");
    let index = index(&path, Some(None))?;
    let track = index.first_track(TRACK_AUDIO).ok_or("no audio track")?;
    expect("audio track", track, 1)?;
    let mut audio =
        AudioSource::open(&path, track, &index, Delay::NoShift).map_err(|e| text(&e.0))?;
    let properties = audio.properties();
    expect(
        "audio properties",
        (
            properties.sample_rate,
            properties.channels,
            properties.sample_format,
            properties.bits_per_sample,
            properties.sample_count,
            properties.channel_layout,
        ),
        (48_000, 2, 1, 16, 96_256, 3),
    )?;
    expect("frame bytes", audio.frame_bytes(), 4)?;
    let mut samples = vec![0; 1024 * 4];
    audio.read(&mut samples, 0, 1024).map_err(|e| text(&e.0))?;
    if audio.read(&mut samples, 0, 1025).is_ok() {
        return Err("a read larger than its buffer went ahead".to_owned());
    }

    let mut display =
        AudioSource::open(&path, track, &index, Delay::FirstVideoTrack).map_err(|e| text(&e.0))?;
    expect(
        "display layout",
        display.output_display().map_err(|e| text(&e.0))?,
        3,
    )?;
    expect("display frame bytes", display.frame_bytes(), 4)?;
    let mut block = vec![0; 2048 * 4];
    display.read(&mut block, 0, 2048).map_err(|e| text(&e.0))
}

fn resampler(fixtures: &Fixtures) -> Result<(), String> {
    let path = fixtures.path("audio.mkv");
    let index = index(&path, Some(None))?;
    let mut audio = AudioSource::open(&path, 1, &index, Delay::NoShift).map_err(|e| text(&e.0))?;
    let mut resampler =
        Resampler::open(&audio.properties(), 2, 44_100).ok_or("swresample refused")?;
    let mut input = vec![0; 4096 * audio.frame_bytes()];
    audio.read(&mut input, 0, 4096).map_err(|e| text(&e.0))?;
    let mut out = vec![0.0; 8192 * 2];
    let mut written = resampler
        .convert(&mut out, Some(&input))
        .map_err(|e| text(&e.0))?;
    loop {
        let flushed = resampler.convert(&mut out, None).map_err(|e| text(&e.0))?;
        if flushed == 0 {
            break;
        }
        written += flushed;
    }
    if written.abs_diff(3763) > 1 {
        return Err(format!(
            "4096 frames at 48 kHz gave {written} at 44.1 kHz, not about 3763"
        ));
    }
    let odd = AudioProperties {
        sample_format: 99,
        ..AudioProperties::default()
    };
    expect(
        "an unknown sample format",
        Resampler::open(&odd, 2, 44_100).is_none(),
        true,
    )
}

fn tracks_and_chapters(fixtures: &Fixtures) -> Result<(), String> {
    let path = fixtures.path("tracks.mkv");
    let indexer = Indexer::open(&path).map_err(|e| text(&e.0))?;
    let read = |track, which| indexer.text(track, which).map(|bytes| text(&bytes));
    expect(
        "track 1",
        (read(1, TrackText::Name), read(1, TrackText::Language)),
        (Some("Main".into()), Some("eng".into())),
    )?;
    expect(
        "track 1's codec",
        read(1, TrackText::Codec),
        Some("pcm_s16le".into()),
    )?;
    expect(
        "track 2",
        (read(2, TrackText::Name), read(2, TrackText::Language)),
        (Some("Commentary".into()), Some("jpn".into())),
    )?;
    expect("track 3's type", indexer.track_type(3), TRACK_SUBTITLE)?;
    expect(
        "track 3's format",
        read(3, TrackText::SubtitleFormat),
        Some("srt".into()),
    )?;
    expect(
        "a track out of range",
        (indexer.track_type(99), read(99, TrackText::Name)),
        (-1, None),
    )?;

    let mut found = Vec::new();
    chapters(&path, |start, end, title| {
        found.push((start, end, text(title)));
        true
    })
    .map_err(|_| "cannot open")?;
    expect(
        "chapters",
        found,
        vec![
            (0, 1_000_000, "Opening".to_owned()),
            (1_000_000, 2_000_000, "Second".to_owned()),
        ],
    )?;
    let mut first_only = 0;
    chapters(&path, |_, _, _| {
        first_only += 1;
        false
    })
    .map_err(|_| "cannot open")?;
    expect("chapters after a stop", first_only, 1)
}

fn subtitle_packets(fixtures: &Fixtures) -> Result<(), String> {
    let path = fixtures.path("mkv-subs.mkv");
    let indexer = Indexer::open(&path).map_err(|e| text(&e.0))?;
    let extradata = |track| {
        indexer
            .text(track, TrackText::SubtitleExtradata)
            .map_or(0, |bytes| bytes.len())
    };
    expect("extradata", (extradata(0), extradata(1)), (826, 331))?;
    for (track, want) in [(0, 10), (1, 1), (2, 4), (3, 1)] {
        expect(
            "subtitle track type",
            indexer.track_type(track),
            TRACK_SUBTITLE,
        )?;
        let mut count = 0;
        subtitles(&path, track, |_| {
            count += 1;
            true
        })
        .map_err(|_| "cannot open")?;
        expect(&format!("track {track}'s packets"), count, want)?;
    }
    expect(
        "a stream out of range",
        subtitles(&path, 99, |_| true).is_err(),
        true,
    )
}

fn attachments(fixtures: &Fixtures) -> Result<(), String> {
    let indexer = Indexer::open(&fixtures.path("mkvextract.mkv")).map_err(|e| text(&e.0))?;
    let mut found = Vec::new();
    for track in 0..indexer.track_count() {
        if indexer.track_type(track) != TRACK_ATTACHMENT {
            continue;
        }
        let present = indexer.attachment(track, |view| {
            found.push((
                track,
                view.filename.map(text),
                text(view.mimetype),
                view.data.len(),
            ));
        });
        expect("an attachment track has its attachment", present, true)?;
    }
    expect(
        "attachments",
        found,
        vec![
            (
                3,
                Some("Extract Sans.ttf".to_owned()),
                "font/ttf".to_owned(),
                3000,
            ),
            (
                4,
                Some("fonts/Extract Serif.otf".to_owned()),
                "application/vnd.ms-opentype".to_owned(),
                2000,
            ),
        ],
    )?;
    expect(
        "a track out of range",
        indexer.attachment(-1, |_| ()),
        false,
    )
}

fn missing_file(fixtures: &Fixtures) -> Result<(), String> {
    let path = fixtures.path("missing.mkv");
    match Indexer::open(&path) {
        Ok(_) => return Err("a missing file opened".to_owned()),
        Err(error) if !text(&error.0).starts_with("Can't open") => {
            return Err(format!("FFMS2's text: {}", text(&error.0)));
        }
        Err(_) => {}
    }
    expect("chapters", chapters(&path, |_, _, _| true).is_err(), true)?;
    expect("subtitles", subtitles(&path, 0, |_| true).is_err(), true)
}

fn cancelled_indexing(fixtures: &Fixtures) -> Result<(), String> {
    let indexer = Indexer::open(&fixtures.path("long.mkv")).map_err(|e| text(&e.0))?;
    let mut calls = 0;
    let result = indexer.index(false, |_, _| {
        calls += 1;
        false
    });
    expect("a cancelled index", result.is_err(), true)?;
    expect("progress calls after the cancel", calls, 1)
}

fn panicking_callback(fixtures: &Fixtures) -> Result<(), String> {
    let path = fixtures.path("cfr.mkv");
    let indexer = Indexer::open(&path).map_err(|e| text(&e.0))?;
    let mut calls = 0;
    let caught = catch_unwind(AssertUnwindSafe(|| {
        indexer.index(false, |_, _| {
            calls += 1;
            panic!("from the progress callback")
        })
    }));
    let message = caught
        .err()
        .and_then(|payload| {
            payload
                .downcast_ref::<&str>()
                .map(|text| (*text).to_owned())
        })
        .ok_or("the panic didn't come back")?;
    expect("the panic", message.as_str(), "from the progress callback")?;
    expect("progress calls", calls, 1)?;
    index(&path, None).map(|_| ())
}

fn webm_files(fixtures: &Fixtures) -> Result<(), String> {
    let mut decoded = 0;
    let entries = std::fs::read_dir(fixtures.webm).map_err(|e| e.to_string())?;
    let mut files: Vec<_> = entries
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "webm")
        })
        .collect();
    files.sort();
    for file in files {
        let path = utf8(&file);
        let index = index(&path, None)?;
        let track = index
            .first_track(TRACK_VIDEO)
            .ok_or_else(|| format!("{}: no video", file.display()))?;
        let mut video = VideoSource::open(&path, track, &index, 2).map_err(|e| text(&e.0))?;
        let (width, height) = {
            let first = video.frame(0).map_err(|e| text(&e.0))?;
            (first.encoded_width, first.encoded_height)
        };
        video.output_bgra(width, height).map_err(|e| text(&e.0))?;
        let view = video.frame(0).map_err(|e| text(&e.0))?;
        let row = usize::try_from(width).unwrap_or(0) * 4;
        if view.stride < row
            || view.pixels.len() < view.stride * usize::try_from(height).unwrap_or(0)
        {
            return Err(format!(
                "{}: stride {} for width {width}",
                file.display(),
                view.stride
            ));
        }
        decoded += 1;
    }
    expect("webm files decoded", decoded >= 5, true)
}
