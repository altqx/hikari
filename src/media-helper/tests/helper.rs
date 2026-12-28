mod common;

use common::fake::{Fake, FakeFile, FakeTrack, PADDING, pixel, sample};
use common::{Answer, Host};
use hikari_helper_framing::Outcome;
use hikari_media_helper::backend::track;
use hikari_media_helper::shrink::shrink_frame;
use hikari_media_protocol::reply::{self, Answer as Kind, Value, layout};
use hikari_media_protocol::{Command, Request};
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::thread;
use std::time::{Duration, Instant, SystemTime};

const MOVIE: &[u8] = b"movie.mkv";

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("hk-media-helper-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join(name);
    let _ = fs::remove_file(&path);
    path
}

fn bytes(path: &std::path::Path) -> Vec<u8> {
    path.to_str().unwrap().as_bytes().to_vec()
}

fn fields(command: Command, answer: &Answer) -> HashMap<&'static str, Value<'_>> {
    let shapes = layout(command, Kind::Terminal(answer.outcome)).unwrap();
    reply::read(shapes, &answer.terminal)
        .unwrap_or_else(|| panic!("{command:?} {:?} reads as its layout", answer.outcome))
        .into_iter()
        .map(|field| (field.name, field.value))
        .collect()
}

fn staged(answer: &Answer) -> (u8, Vec<u8>) {
    let fields = fields(Command::Open, answer);
    let (Value::U8(stage), Value::Str(text)) = (&fields["stage"], &fields["text"]) else {
        panic!("staged")
    };
    (*stage, text.to_vec())
}

fn open_request<'a>(path: &'a [u8], index_file: &'a [u8], handoff_file: &'a [u8]) -> Request<'a> {
    Request::Open {
        path,
        audio_track: -1,
        index_file,
        handoff_file,
        decode_threads: 1,
        batch_threads: 1,
    }
}

fn open(host: &mut Host) -> Answer {
    let answer = host.ask(&open_request(MOVIE, b"", b""));
    assert_eq!(answer.outcome, Outcome::Ok, "{:?}", answer.terminal);
    answer
}

fn batch(
    from: i32,
    to: i32,
    stride: i32,
    max_edge: i32,
    luma: bool,
    idle_ms: i32,
) -> Request<'static> {
    Request::FrameBatch {
        from,
        to,
        stride,
        max_edge,
        luma,
        decoders: 2,
        idle_ms,
    }
}

/// The fake frame as the helper would shrink it.
fn expected_shrunk(frame: i32, file: &FakeFile, max_edge: i32, luma: bool) -> Vec<u8> {
    let (w, h) = (file.width as usize, file.height as usize);
    let stride = w * 4 + PADDING;
    let mut pixels = vec![0xAB; stride * h];
    for y in 0..h {
        for x in 0..w {
            pixels[y * stride + x * 4..][..4].copy_from_slice(&pixel(frame, x, y));
        }
    }
    shrink_frame(&pixels, file.width, file.height, stride, max_edge, luma).bytes
}

fn i32_at(payload: &[u8], at: usize) -> i32 {
    i32::from_le_bytes(payload[at..at + 4].try_into().unwrap())
}

#[test]
fn open_reports_the_video_and_a_saved_index_skips_indexing() {
    let fake = Fake::with(MOVIE, FakeFile::video(10, 6, 4));
    let mut host = Host::start(fake.clone());
    let index = temp("open.ffindex");
    let first = host.ask(&open_request(MOVIE, &bytes(&index), b""));
    assert_eq!(first.outcome, Outcome::Ok);
    assert_eq!(first.progress.len(), 5, "only permille changes are sent");
    let f = fields(Command::Open, &first);
    assert_eq!(f["pts"], Value::I64s((0..10).map(|n| n * 40).collect()));
    assert_eq!(f["keyframes"], Value::I32s(vec![0, 4, 8]));
    assert_eq!(f["audioTracks"], Value::I32s(vec![1]));
    assert_eq!(f["firstAudioTrack"], Value::I32(1));
    assert_eq!(
        (&f["newIndex"], &f["handedOff"]),
        (&Value::U8(1), &Value::U8(0))
    );
    assert_eq!(
        (&f["width"], &f["height"]),
        (&Value::I32(6), &Value::I32(4))
    );
    assert_eq!(f["pixelFormat"], Value::Str(b"yuv420p"));
    assert!(index.exists());

    let again = host.ask(&open_request(MOVIE, &bytes(&index), b""));
    assert_eq!(fields(Command::Open, &again)["newIndex"], Value::U8(0));
    assert!(again.progress.is_empty());
    assert_eq!(fake.counts.indexings.load(Ordering::SeqCst), 1);
}

#[test]
fn index_writes_what_open_reads_and_opens_nothing() {
    let fake = Fake::with(MOVIE, FakeFile::video(10, 6, 4));
    let mut host = Host::start(fake.clone());
    let index = bytes(&temp("indexed.ffindex"));
    let indexed = host.ask(&Request::Index {
        path: MOVIE,
        audio_track: 1,
        index_file: &index,
        handoff_file: b"",
    });
    assert_eq!((indexed.outcome, indexed.progress.len()), (Outcome::Ok, 5));
    assert!(indexed.terminal.is_empty());
    let frame = host.ask(&Request::Frame { index: 0 });
    assert_eq!(frame.terminal, b"not open");

    let opened = host.ask(&open_request(MOVIE, &index, b""));
    assert_eq!(fields(Command::Open, &opened)["newIndex"], Value::U8(0));
    assert_eq!(fake.counts.indexings.load(Ordering::SeqCst), 1);
}

#[test]
fn an_index_older_than_its_source_or_from_another_file_is_made_again() {
    let source = temp("source.mkv");
    fs::write(&source, b"media").unwrap();
    let source = bytes(&source);
    let fake = Fake::with(&source, FakeFile::video(4, 2, 2));
    fake.files
        .lock()
        .unwrap()
        .insert(b"other.mkv".to_vec(), FakeFile::video(4, 2, 2));
    let mut host = Host::start(fake.clone());
    let index = temp("aged.ffindex");
    assert_eq!(
        host.ask(&open_request(&source, &bytes(&index), b""))
            .outcome,
        Outcome::Ok
    );

    let later = SystemTime::now() + Duration::from_secs(3600);
    fs::File::options()
        .write(true)
        .open(std::str::from_utf8(&source).unwrap())
        .unwrap()
        .set_modified(later)
        .unwrap();
    let aged = host.ask(&open_request(&source, &bytes(&index), b""));
    assert_eq!(fields(Command::Open, &aged)["newIndex"], Value::U8(1));

    fs::write(&index, b"other.mkv").unwrap();
    fs::File::options()
        .write(true)
        .open(&index)
        .unwrap()
        .set_modified(later + Duration::from_secs(60))
        .unwrap();
    let foreign = host.ask(&open_request(&source, &bytes(&index), b""));
    assert_eq!(fields(Command::Open, &foreign)["newIndex"], Value::U8(1));
    assert_eq!(fake.counts.indexings.load(Ordering::SeqCst), 3);
}

#[test]
fn an_index_that_cannot_be_saved_is_handed_off() {
    let fake = Fake::with(MOVIE, FakeFile::video(4, 2, 2));
    let mut host = Host::start(fake);
    let blocker = temp("not-a-folder");
    fs::write(&blocker, b"").unwrap();
    let index = blocker.join("sub").join("movie.ffindex");
    let handoff = temp("handoff.ffindex");
    let answer = host.ask(&open_request(MOVIE, &bytes(&index), &bytes(&handoff)));
    assert_eq!(fields(Command::Open, &answer)["handedOff"], Value::U8(1));
    assert_eq!(fs::read(&handoff).unwrap(), MOVIE);
}

#[test]
fn open_failures_name_their_stage() {
    let mut only_audio = FakeFile::video(4, 2, 2);
    only_audio.tracks = vec![FakeTrack::of(track::AUDIO)];
    let fake = Fake::with(MOVIE, FakeFile::video(4, 2, 2));
    fake.files
        .lock()
        .unwrap()
        .insert(b"audio.mka".to_vec(), only_audio);
    let mut host = Host::start(fake);

    let missing = host.ask(&open_request(b"missing.mkv", b"", b""));
    assert_eq!(
        (missing.outcome, staged(&missing)),
        (Outcome::InvalidInput, (0, b"no such file".to_vec()))
    );
    let no_video = host.ask(&open_request(b"audio.mka", b"", b""));
    assert_eq!(
        (no_video.outcome, staged(&no_video)),
        (Outcome::Unsupported, (5, b"no video track".to_vec()))
    );
    let cancelled = host.ask_cancelled(&open_request(MOVIE, b"", b""));
    assert_eq!(cancelled.outcome, Outcome::Cancelled);
    assert_eq!(staged(&cancelled), (1, b"Cancelled by the user".to_vec()));
    let threads = host.ask(&Request::Open {
        path: MOVIE,
        audio_track: -1,
        index_file: b"",
        handoff_file: b"",
        decode_threads: 0,
        batch_threads: 1,
    });
    assert_eq!(
        (threads.outcome, staged(&threads)),
        (Outcome::InvalidInput, (5, b"malformed open".to_vec()))
    );
}

#[test]
fn frame_sends_tight_rows_then_its_size_and_pts() {
    let mut host = Host::start(Fake::with(MOVIE, FakeFile::video(10, 6, 4)));
    let before = host.ask(&Request::Frame { index: 0 });
    assert_eq!(
        (before.outcome, before.terminal.as_slice()),
        (Outcome::InvalidInput, b"not open".as_slice())
    );
    open(&mut host);
    let answer = host.ask(&Request::Frame { index: 3 });
    assert_eq!(answer.outcome, Outcome::Ok);
    let pixels: Vec<u8> = answer.replies.concat();
    let expected: Vec<u8> = (0..4)
        .flat_map(|y| (0..6).flat_map(move |x| pixel(3, x, y)))
        .collect();
    assert_eq!(pixels, expected);
    let f = fields(Command::Frame, &answer);
    assert_eq!(
        [&f["width"], &f["height"], &f["stride"]],
        [&Value::I32(6), &Value::I32(4), &Value::I32(24)]
    );
    assert_eq!(f["pts"], Value::I64(120));
    for index in [-1, 10] {
        let eof = host.ask(&Request::Frame { index });
        assert_eq!(
            (eof.outcome, eof.terminal.as_slice()),
            (Outcome::InvalidInput, b"EOF".as_slice())
        );
    }
}

#[test]
fn every_short_request_answers_as_the_cpp_helper_reads_it() {
    let mut host = Host::start(Fake::with(MOVIE, FakeFile::video(4, 2, 2)));
    let plain = [
        (Command::Frame, b"not open".as_slice()),
        (Command::OpenAudio, b"not open"),
        (Command::Audio, b"not open"),
        (Command::InputMatrix, b"not open"),
        (Command::FrameBatch, b"not open"),
        (Command::Chapters, b"malformed Chapters"),
        (Command::SubtitleTracks, b"malformed SubtitleTracks"),
        (Command::Subtitles, b"malformed Subtitles"),
        (Command::Attachments, b"malformed Attachments"),
        (Command::PcmBegin, b"not open or invalid format"),
        (Command::PcmNext, b"no PCM session"),
    ];
    for (command, text) in plain {
        let answer = host.ask_raw(&[command as u8]);
        assert_eq!(
            (answer.outcome, answer.terminal.as_slice()),
            (Outcome::InvalidInput, text),
            "{command:?}"
        );
    }
    let staged_texts = [
        (Command::Open, b"malformed open".as_slice()),
        (Command::OpenDisplayAudio, b"malformed open"),
        (Command::Probe, b"malformed probe"),
        (Command::Index, b"malformed index"),
        (Command::DisplayRead, b"not open"),
    ];
    for (command, text) in staged_texts {
        let answer = host.ask_raw(&[command as u8]);
        assert_eq!(
            (answer.outcome, staged(&answer)),
            (Outcome::InvalidInput, (5, text.to_vec())),
            "{command:?}"
        );
    }
    for payload in [&[][..], &[0], &[10], &[200]] {
        let answer = host.ask_raw(payload);
        assert_eq!(
            (answer.outcome, answer.terminal.as_slice()),
            (Outcome::Unsupported, b"unknown command".as_slice())
        );
    }
}

#[test]
fn frame_batch_serves_shrunk_frames_in_order_and_reads_ahead() {
    let file = FakeFile::video(12, 6, 4);
    let fake = Fake::with(MOVIE, file.clone());
    let mut host = Host::start(fake);
    open(&mut host);
    for (max_edge, luma) in [(3, false), (2, true), (100, false)] {
        let answer = host.ask(&batch(1, 9, 2, max_edge, luma, 60_000));
        assert_eq!(answer.outcome, Outcome::Ok, "{:?}", answer.terminal);
        assert_eq!(fields(Command::FrameBatch, &answer)["count"], Value::I32(5));
        let frames: Vec<i32> = answer.replies.iter().map(|r| i32_at(r, 0)).collect();
        assert_eq!(frames, vec![1, 3, 5, 7, 9]);
        for reply in &answer.replies {
            let shape = layout(Command::FrameBatch, Kind::Reply).unwrap();
            let read = reply::read(shape, reply).unwrap();
            let Value::Bytes(pixels) = read[3].value else {
                panic!("pixels")
            };
            assert_eq!(
                pixels,
                expected_shrunk(i32_at(reply, 0), &file, max_edge, luma)
            );
        }
    }
    let decoders = host.ask(&Request::FrameBatchDecoders);
    assert!(matches!(
        fields(Command::FrameBatchDecoders, &decoders)["open"],
        Value::I32(1..=2)
    ));
}

#[test]
fn a_failed_batch_frame_is_named_and_bad_ranges_are_eof() {
    let mut file = FakeFile::video(12, 2, 2);
    file.broken = vec![5];
    let mut host = Host::start(Fake::with(MOVIE, file));
    open(&mut host);
    let failed = host.ask(&batch(4, 6, 1, 8, true, 60_000));
    assert_eq!(
        (failed.outcome, failed.terminal.as_slice()),
        (Outcome::Failed, b"frame 5: broken frame".as_slice())
    );
    assert_eq!(failed.replies.len(), 1);
    for request in [
        batch(-1, 2, 1, 8, true, 0),
        batch(3, 2, 1, 8, true, 0),
        batch(0, 12, 1, 8, true, 0),
        batch(0, 2, 0, 8, true, 0),
        batch(0, 2, 1, 0, true, 0),
    ] {
        let eof = host.ask(&request);
        assert_eq!(
            (eof.outcome, eof.terminal.as_slice()),
            (Outcome::InvalidInput, b"EOF".as_slice()),
            "{request:?}"
        );
    }
}

#[test]
fn an_input_matrix_reaches_later_batch_frames() {
    let mut host = Host::start(Fake::with(MOVIE, FakeFile::video(8, 2, 2)));
    open(&mut host);
    let before = host.ask(&batch(0, 0, 1, 100, false, 60_000));
    assert_eq!(before.replies[0][16 + 3], 255);
    assert_eq!(
        host.ask(&Request::InputMatrix {
            color_space: 5,
            color_range: 2
        })
        .outcome,
        Outcome::Ok
    );
    let after = host.ask(&batch(0, 0, 1, 100, false, 60_000));
    assert_eq!(after.replies[0][16 + 3], 5, "a new decoder has the matrix");
}

#[test]
fn idle_decoders_close_after_the_idle_time() {
    let fake = Fake::with(MOVIE, FakeFile::video(8, 2, 2));
    let mut host = Host::start(fake.clone());
    open(&mut host);
    assert_eq!(host.ask(&batch(0, 3, 1, 8, true, 50)).outcome, Outcome::Ok);
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let answer = host.ask(&Request::FrameBatchDecoders);
        let open = fields(Command::FrameBatchDecoders, &answer)["open"].clone();
        if open == Value::I32(0) {
            break;
        }
        assert!(Instant::now() < deadline, "decoders stayed open");
        thread::sleep(Duration::from_millis(20));
    }
    assert!(
        fake.counts.video_opens.load(Ordering::SeqCst) >= 2,
        "the helper's own source and a decoder"
    );
}

#[test]
fn audio_reads_clamped_samples() {
    let mut host = Host::start(Fake::with(MOVIE, FakeFile::video(4, 2, 2)));
    assert_eq!(
        host.ask(&Request::Audio { start: 0, count: 1 }).terminal,
        b"not open"
    );
    open(&mut host);
    let opened = host.ask(&Request::OpenAudio { track: 1 });
    let f = fields(Command::OpenAudio, &opened);
    assert_eq!(
        (&f["channels"], &f["sampleCount"], &f["originMicroseconds"]),
        (&Value::I32(2), &Value::I64(20_000), &Value::I64(-21))
    );
    let read = host.ask(&Request::Audio {
        start: 19_990,
        count: 100,
    });
    let f = fields(Command::Audio, &read);
    assert_eq!(f["count"], Value::I64(10));
    let Value::Bytes(samples) = f["samples"] else {
        panic!("samples")
    };
    assert_eq!(samples.len(), 40);
    assert_eq!(&samples[4..6], sample(19_991, 0).to_le_bytes());
    assert_eq!(
        host.ask(&Request::Audio {
            start: 20_000,
            count: 1
        })
        .terminal,
        b"EOF"
    );
    assert_eq!(
        host.ask(&Request::OpenAudio { track: 0 }).outcome,
        Outcome::Unsupported
    );
}

#[test]
fn a_pcm_session_makes_exactly_its_frames_with_the_tail_padded() {
    let mut host = Host::start(Fake::with(MOVIE, FakeFile::video(4, 2, 2)));
    open(&mut host);
    assert_eq!(
        host.ask(&Request::PcmNext { max_frames: 10 }).terminal,
        b"no PCM session"
    );
    host.ask(&Request::OpenAudio { track: 1 });
    let begun = host.ask(&Request::PcmBegin {
        start: 0,
        count: 8001,
        out_rate: 16_000,
        out_channels: 2,
    });
    assert_eq!(
        fields(Command::PcmBegin, &begun)["total"],
        Value::I64(16_002)
    );
    let mut total = 0;
    loop {
        let chunk = host.ask(&Request::PcmNext { max_frames: 5000 });
        let f = fields(Command::PcmNext, &chunk);
        let (Value::I64(frames), Value::U8(end), Value::Bytes(samples)) =
            (&f["frames"], &f["end"], &f["samples"])
        else {
            panic!("chunk")
        };
        assert_eq!(samples.len() as i64, frames * 2 * 4);
        total += frames;
        if *end == 1 {
            break;
        }
    }
    assert_eq!(total, 16_002);
    let bad = host.ask(&Request::PcmBegin {
        start: 0,
        count: 1,
        out_rate: 16_000,
        out_channels: 9,
    });
    assert_eq!(bad.terminal, b"not open or invalid format");
}

#[test]
fn display_reads_keep_the_cpp_helpers_buffer_reuse() {
    let mut host = Host::start(Fake::with(MOVIE, FakeFile::video(4, 2, 2)));
    let index = temp("display.ffindex");
    let opened = host.ask(&Request::OpenDisplayAudio {
        path: MOVIE,
        track: 1,
        index_file: &bytes(&index),
    });
    let f = fields(Command::OpenDisplayAudio, &opened);
    assert_eq!(
        (&f["channels"], &f["sampleFormat"], &f["newIndex"]),
        (&Value::I32(2), &Value::I32(1), &Value::U8(1))
    );
    let read = |host: &mut Host, start, frames, decode, fresh| {
        let answer = host.ask(&Request::DisplayRead {
            start,
            frames,
            decode,
            fresh,
        });
        let Value::Bytes(samples) = fields(Command::DisplayRead, &answer)["samples"] else {
            panic!("samples")
        };
        samples.to_vec()
    };
    let full = read(&mut host, 0, 4, 4, false);
    let ramp: Vec<u8> = (0..4)
        .flat_map(|n| (0..2).flat_map(move |c| sample(n, c).to_le_bytes()))
        .collect();
    assert_eq!(full, ramp);
    let reused = read(&mut host, 100, 4, 1, false);
    let mut expected = ramp.clone();
    expected[..4]
        .copy_from_slice(&[sample(100, 0).to_le_bytes(), sample(100, 1).to_le_bytes()].concat());
    expected[4..8].fill(0);
    assert_eq!(
        reused, expected,
        "only samples [decode, frames) are zeroed, and stereo has twice as many"
    );
    let fresh = read(&mut host, 100, 4, 1, true);
    assert_eq!(&fresh[4..], &[0; 12]);

    let failed = host.ask(&Request::DisplayRead {
        start: 10_000,
        frames: 4,
        decode: 4,
        fresh: false,
    });
    assert_eq!(failed.outcome, Outcome::Failed);
    let f = fields(Command::DisplayRead, &failed);
    assert_eq!(
        (&f["stage"], &f["text"]),
        (&Value::U8(4), &Value::Str(b"bad packet"))
    );
    let eof = host.ask(&Request::DisplayRead {
        start: 20_000,
        frames: 1,
        decode: 1,
        fresh: false,
    });
    assert_eq!(staged(&eof), (5, b"EOF".to_vec()));
    let bad_track = host.ask(&Request::OpenDisplayAudio {
        path: MOVIE,
        track: 0,
        index_file: b"",
    });
    assert_eq!(
        (bad_track.outcome, staged(&bad_track)),
        (Outcome::Unsupported, (5, b"no audio track".to_vec()))
    );
}

#[test]
fn probe_chapters_subtitles_and_attachments_read_the_container() {
    let mut file = FakeFile::video(4, 2, 2);
    file.tracks[1].name = Some(b"Main".to_vec());
    file.tracks[1].codec = b"aac".to_vec();
    let mut subs = FakeTrack::of(track::SUBTITLE);
    subs.language = Some(b"eng".to_vec());
    subs.codec = b"ass".to_vec();
    subs.extradata = b"[Script Info]".to_vec();
    subs.packets = vec![(1000, 500, b"one".to_vec()), (2000, 0, b"two".to_vec())];
    let mut font = FakeTrack::of(track::ATTACHMENT);
    font.attachment = Some((Some(b"a.ttf".to_vec()), b"font/ttf".to_vec(), vec![1, 2, 3]));
    file.tracks
        .extend([subs, font, FakeTrack::of(track::ATTACHMENT)]);
    file.chapters = vec![(0, 1_000_000, b"Opening".to_vec())];
    let mut host = Host::start(Fake::with(MOVIE, file));

    let probed = host.ask(&Request::Probe { path: MOVIE });
    let probe = fields(Command::Probe, &probed);
    assert_eq!(probe["hasVideo"], Value::U8(1));
    let Value::Records(tracks) = &probe["tracks"] else {
        panic!("tracks")
    };
    let values: Vec<&Value<'_>> = tracks[0].iter().map(|f| &f.value).collect();
    assert_eq!(
        values,
        [
            &Value::I32(1),
            &Value::U8(1),
            &Value::Str(b"Main"),
            &Value::U8(0),
            &Value::Str(b""),
            &Value::Str(b"aac")
        ]
    );

    let read_chapters = host.ask(&Request::Chapters { path: MOVIE });
    let chapters = fields(Command::Chapters, &read_chapters);
    let Value::Records(list) = &chapters["chapters"] else {
        panic!("chapters")
    };
    assert_eq!(list[0][2].value, Value::Str(b"Opening"));
    let unopenable = host.ask(&Request::Chapters {
        path: b"missing.mkv",
    });
    assert_eq!(
        (unopenable.outcome, unopenable.terminal.as_slice()),
        (Outcome::Failed, b"cannot open missing.mkv".as_slice())
    );

    let listing = host.ask(&Request::SubtitleTracks { path: MOVIE });
    let listed = fields(Command::SubtitleTracks, &listing);
    let Value::Records(subtitle_tracks) = &listed["tracks"] else {
        panic!("tracks")
    };
    assert_eq!(subtitle_tracks.len(), 1);
    assert_eq!(subtitle_tracks[0][3].value, Value::Str(b"ass"));

    let read = host.ask(&Request::Subtitles {
        path: MOVIE,
        track: 2,
    });
    assert_eq!(read.progress.len(), 2);
    let f = fields(Command::Subtitles, &read);
    assert_eq!(f["extradata"], Value::Str(b"[Script Info]"));
    let Value::Records(packets) = &f["packets"] else {
        panic!("packets")
    };
    assert_eq!(packets[1][2].value, Value::Str(b"two"));
    assert_eq!(
        host.ask(&Request::Subtitles {
            path: MOVIE,
            track: 1
        })
        .terminal,
        b"not a subtitle track"
    );
    assert_eq!(
        host.ask_cancelled(&Request::Subtitles {
            path: MOVIE,
            track: 2
        })
        .outcome,
        Outcome::Cancelled
    );

    let attachments = host.ask(&Request::Attachments { path: MOVIE });
    assert_eq!(
        fields(Command::Attachments, &attachments)["count"],
        Value::I32(1)
    );
    assert_eq!(attachments.replies.len(), 1);
    assert_eq!(i32_at(&attachments.replies[0], 0), 3);
    assert_eq!(
        host.ask_cancelled(&Request::Attachments { path: MOVIE })
            .outcome,
        Outcome::Cancelled
    );
    let missing = host.ask(&Request::Attachments {
        path: b"missing.mkv",
    });
    assert_eq!(
        (missing.outcome, missing.terminal.as_slice()),
        (Outcome::Failed, b"no such file".as_slice())
    );
}

#[test]
fn close_forgets_the_source() {
    let mut host = Host::start(Fake::with(MOVIE, FakeFile::video(4, 2, 2)));
    open(&mut host);
    assert_eq!(host.ask(&Request::Close).outcome, Outcome::Ok);
    assert_eq!(host.ask(&Request::Frame { index: 0 }).terminal, b"not open");
    assert_eq!(
        fields(
            Command::FrameBatchDecoders,
            &host.ask(&Request::FrameBatchDecoders)
        )["open"],
        Value::I32(0)
    );
}

#[test]
fn subtitles_over_frame_limit_stream_in_reply_chunks() {
    let mut file = FakeFile::video(4, 2, 2);
    let mut subs = FakeTrack::of(track::SUBTITLE);
    subs.language = Some(b"spa".to_vec());
    subs.codec = b"ass".to_vec();
    subs.extradata = b"[Script Info]\nScriptType: v4.00+\n".to_vec();
    let packet_count = 720usize;
    let payload_body = vec![b'x'; 100 * 1024];
    subs.packets = (0..packet_count)
        .map(|i| {
            let mut line = format!("{i},0,Default,,0,0,0,,").into_bytes();
            line.extend_from_slice(&payload_body);
            (i as i64 * 100, 50, line)
        })
        .collect();
    file.tracks.push(subs);

    let mut host = Host::start(Fake::with(MOVIE, file));
    let read = host.ask(&Request::Subtitles {
        path: MOVIE,
        track: 2,
    });
    assert_eq!(read.outcome, Outcome::Ok);
    assert!(read.replies.len() >= 8, "replies={}", read.replies.len());
    assert_eq!(read.progress.len(), packet_count);

    let reply_layout = layout(Command::Subtitles, reply::Answer::Reply).expect("reply layout");
    let mut reassembled = Vec::with_capacity(packet_count);
    for chunk in &read.replies {
        assert!(chunk.len() < 64 << 20);
        let parsed = reply::read(reply_layout, chunk).expect("valid subtitle reply chunk");
        let Value::Records(records) = &parsed[0].value else {
            panic!("packets");
        };
        for record in records {
            let Value::I64(start) = record[0].value else {
                panic!("start");
            };
            let Value::I64(duration) = record[1].value else {
                panic!("duration");
            };
            let Value::Str(line) = record[2].value else {
                panic!("line");
            };
            reassembled.push((start, duration, line.to_vec()));
        }
    }

    let term = fields(Command::Subtitles, &read);
    assert_eq!(
        term["extradata"],
        Value::Str(b"[Script Info]\nScriptType: v4.00+\n")
    );
    let Value::Records(tail) = &term["packets"] else {
        panic!("tail packets");
    };
    for record in tail {
        let Value::I64(start) = record[0].value else {
            panic!("start");
        };
        let Value::I64(duration) = record[1].value else {
            panic!("duration");
        };
        let Value::Str(line) = record[2].value else {
            panic!("line");
        };
        reassembled.push((start, duration, line.to_vec()));
    }

    assert_eq!(reassembled.len(), packet_count);
    assert_eq!(reassembled[0].0, 0);
    assert!(reassembled[0].2.starts_with(b"0,0,Default,,0,0,0,,"));
    assert_eq!(
        reassembled[packet_count - 1].0,
        (packet_count as i64 - 1) * 100
    );
    assert!(
        reassembled[packet_count - 1]
            .2
            .starts_with(format!("{},0,Default,,0,0,0,,", packet_count - 1).as_bytes())
    );
}
