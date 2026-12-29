mod common;

use common::fake::{Fake, FakeFile, FakeTrack, sample};
use common::{Answer, Host};
use hikari_helper_framing::Outcome;
use hikari_media_helper::backend::track;
use hikari_media_protocol::reply::{self, Answer as Kind, Value, layout};
use hikari_media_protocol::{Command, Request};
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::time::{Duration, SystemTime};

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
    let fields = fields(Command::Index, answer);
    let (Value::U8(stage), Value::Str(text)) = (&fields["stage"], &fields["text"]) else {
        panic!("staged")
    };
    (*stage, text.to_vec())
}

fn index_request<'a>(path: &'a [u8], index_file: &'a [u8], handoff_file: &'a [u8]) -> Request<'a> {
    Request::Index {
        path,
        audio_track: 1,
        index_file,
        handoff_file,
    }
}

const FIRST_SAMPLE: Request<'static> = Request::DisplayRead {
    start: 0,
    frames: 1,
    decode: 1,
    fresh: true,
};

#[test]
fn index_writes_what_display_audio_reads_and_opens_nothing() {
    let fake = Fake::with(MOVIE, FakeFile::video());
    let mut host = Host::start(fake.clone());
    let index = temp("indexed.ffindex");
    let indexed = host.ask(&index_request(MOVIE, &bytes(&index), b""));
    assert_eq!(indexed.outcome, Outcome::Ok);
    assert_eq!(indexed.progress.len(), 5, "only permille changes are sent");
    assert!(indexed.terminal.is_empty());
    assert!(index.exists());
    let unopened = host.ask(&FIRST_SAMPLE);
    assert_eq!(staged(&unopened), (5, b"not open".to_vec()));

    let again = host.ask(&index_request(MOVIE, &bytes(&index), b""));
    assert_eq!(again.outcome, Outcome::Ok);
    assert!(again.progress.is_empty());

    let opened = host.ask(&Request::OpenDisplayAudio {
        path: MOVIE,
        track: 1,
        index_file: &bytes(&index),
    });
    assert_eq!(
        fields(Command::OpenDisplayAudio, &opened)["newIndex"],
        Value::U8(0)
    );
    assert_eq!(fake.counts.indexings.load(Ordering::SeqCst), 1);
}

#[test]
fn an_index_older_than_its_source_or_from_another_file_is_made_again() {
    let source = temp("source.mkv");
    fs::write(&source, b"media").unwrap();
    let source = bytes(&source);
    let fake = Fake::with(&source, FakeFile::video());
    fake.files
        .lock()
        .unwrap()
        .insert(b"other.mkv".to_vec(), FakeFile::video());
    let mut host = Host::start(fake.clone());
    let index = temp("aged.ffindex");
    assert_eq!(
        host.ask(&index_request(&source, &bytes(&index), b""))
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
    let aged = host.ask(&index_request(&source, &bytes(&index), b""));
    assert_eq!((aged.outcome, aged.progress.len()), (Outcome::Ok, 5));

    fs::write(&index, b"other.mkv").unwrap();
    fs::File::options()
        .write(true)
        .open(&index)
        .unwrap()
        .set_modified(later + Duration::from_secs(60))
        .unwrap();
    let foreign = host.ask(&index_request(&source, &bytes(&index), b""));
    assert_eq!((foreign.outcome, foreign.progress.len()), (Outcome::Ok, 5));
    assert_eq!(fake.counts.indexings.load(Ordering::SeqCst), 3);
}

#[test]
fn an_index_that_cannot_be_saved_is_handed_off() {
    let mut host = Host::start(Fake::with(MOVIE, FakeFile::video()));
    let blocker = temp("not-a-folder");
    fs::write(&blocker, b"").unwrap();
    let index = blocker.join("sub").join("movie.ffindex");
    let handoff = temp("handoff.ffindex");
    let answer = host.ask(&index_request(MOVIE, &bytes(&index), &bytes(&handoff)));
    assert_eq!(answer.outcome, Outcome::Ok);
    assert_eq!(fs::read(&handoff).unwrap(), MOVIE);
}

#[test]
fn index_failures_name_their_stage() {
    let mut host = Host::start(Fake::with(MOVIE, FakeFile::video()));
    let missing = host.ask(&index_request(b"missing.mkv", b"", b""));
    assert_eq!(
        (missing.outcome, staged(&missing)),
        (Outcome::InvalidInput, (0, b"no such file".to_vec()))
    );
    let cancelled = host.ask_cancelled(&index_request(MOVIE, b"", b""));
    assert_eq!(cancelled.outcome, Outcome::Cancelled);
    assert_eq!(staged(&cancelled), (1, b"Cancelled by the user".to_vec()));
}

#[test]
fn every_short_request_answers_as_the_cpp_helper_reads_it() {
    let mut host = Host::start(Fake::with(MOVIE, FakeFile::video()));
    let plain = [
        (
            Command::SubtitleTracks,
            b"malformed SubtitleTracks".as_slice(),
        ),
        (Command::Subtitles, b"malformed Subtitles"),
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
        (Command::OpenDisplayAudio, b"malformed open".as_slice()),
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
    for payload in [&[][..], &[0], &[1], &[10], &[200]] {
        let answer = host.ask_raw(payload);
        assert_eq!(
            (answer.outcome, answer.terminal.as_slice()),
            (Outcome::Unsupported, b"unknown command".as_slice())
        );
    }
}

#[test]
fn display_reads_keep_the_cpp_helpers_buffer_reuse() {
    let mut host = Host::start(Fake::with(MOVIE, FakeFile::video()));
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
fn probe_and_subtitles_read_the_container() {
    let mut file = FakeFile::video();
    file.tracks[1].name = Some(b"Main".to_vec());
    file.tracks[1].codec = b"aac".to_vec();
    let mut subs = FakeTrack::of(track::SUBTITLE);
    subs.language = Some(b"eng".to_vec());
    subs.codec = b"ass".to_vec();
    subs.extradata = b"[Script Info]".to_vec();
    subs.packets = vec![(1000, 500, b"one".to_vec()), (2000, 0, b"two".to_vec())];
    file.tracks.push(subs);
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

    let missing = host.ask(&Request::SubtitleTracks {
        path: b"missing.mkv",
    });
    assert_eq!(
        (missing.outcome, missing.terminal.as_slice()),
        (Outcome::Failed, b"no such file".as_slice())
    );
}

#[test]
fn close_forgets_the_source() {
    let mut host = Host::start(Fake::with(MOVIE, FakeFile::video()));
    host.ask(&Request::OpenDisplayAudio {
        path: MOVIE,
        track: 1,
        index_file: b"",
    });
    assert_eq!(host.ask(&FIRST_SAMPLE).outcome, Outcome::Ok);
    assert_eq!(host.ask(&Request::Close).outcome, Outcome::Ok);
    assert_eq!(staged(&host.ask(&FIRST_SAMPLE)), (5, b"not open".to_vec()));
}

#[test]
fn subtitles_over_frame_limit_stream_in_reply_chunks() {
    let mut file = FakeFile::video();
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
