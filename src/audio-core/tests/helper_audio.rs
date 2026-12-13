use std::env;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, mpsc};
use std::time::{Duration, Instant};

use hikari_audio_core::audio_box::{index_file, legacy_index_name};
use hikari_audio_core::helper_client::{HelperAudioClient, IndexedFrame};
use hikari_audio_core::port::{
    AudioBlock, AudioFailure, AudioInfo, AudioStage, BlockRead, DisplayAudioOpened,
    DisplayAudioPort, IndexRequest, MediaProbe, PcmChunk, PcmStream, SampleFormat, SourceError,
    SourceTimeline,
};

const TIMEOUT: Duration = Duration::from_secs(30);

fn helper_binary() -> Option<PathBuf> {
    if let Some(p) = env::var_os("HIKARI_MEDIA_HELPER") {
        let path = PathBuf::from(p);
        if path.is_file() {
            return Some(path);
        }
    }
    let exe_name = if cfg!(windows) {
        "hikari-media-helper.exe"
    } else {
        "hikari-media-helper"
    };
    if let Ok(cur) = env::current_exe() {
        for ancestor in cur.ancestors().skip(1).take(6) {
            let candidate = ancestor.join(exe_name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .map(|root| root.join("target").join("debug").join(exe_name))
        .filter(|p| p.is_file())
}

fn find_ffmpeg() -> Option<PathBuf> {
    let exe_name = if cfg!(windows) {
        "ffmpeg.exe"
    } else {
        "ffmpeg"
    };
    let mut candidates = Vec::new();
    if let Some(explicit) = env::var_os("HIKARI_FFMPEG") {
        candidates.push(PathBuf::from(explicit));
    } else {
        if let Some(prefix) = env::var_os("HIKARI_VCPKG_INSTALLED") {
            let tool = PathBuf::from(prefix)
                .join("tools")
                .join("ffmpeg")
                .join(exe_name);
            if tool.is_file() {
                candidates.push(tool);
            }
        }
        candidates.push(PathBuf::from(exe_name));
    }
    candidates.into_iter().find(|cand| {
        Command::new(cand)
            .arg("-version")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    })
}

fn webm_dir() -> PathBuf {
    if let Some(p) = env::var_os("HIKARI_WEBM_FIXTURES") {
        return PathBuf::from(p);
    }
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join("tests/fixtures/webm")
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
    let mut stdin = child.stdin.take().unwrap();
    let wres = writer(&mut stdin);
    drop(stdin);
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "ffmpeg failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    wres.unwrap();
}

fn generate_fixture(ffmpeg: &Path, dir: &Path, kind: &str) -> PathBuf {
    let out = dir.join(format!("{kind}.mkv"));
    if out.is_file() {
        return out;
    }
    let tmp = dir.join(format!("{kind}.tmp.mkv"));
    let bitexact = [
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
    if kind == "audioonly" {
        let pcm = audio_only_pcm(96_256);
        let mut args: Vec<String> = [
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
        ]
        .into_iter()
        .map(str::to_owned)
        .collect();
        args.extend(bitexact.into_iter().map(str::to_owned));
        args.extend([
            "-f".into(),
            "matroska".into(),
            tmp.to_string_lossy().into_owned(),
        ]);
        run_ffmpeg_with_stdin(ffmpeg, &args, |stdin| stdin.write_all(&pcm));
        let _ = fs::rename(&tmp, &out);
        return out;
    }

    let (w, h, frames) = (320usize, 240usize, 48usize);
    let mut args: Vec<String> = [
        "-f",
        "rawvideo",
        "-pix_fmt",
        "yuv420p",
        "-s",
        "320x240",
        "-r",
        "24000/1001",
        "-i",
        "pipe:0",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect();
    let mut temps = Vec::new();
    let has_audio = matches!(kind, "audio" | "audiodelay" | "tracks");
    if has_audio {
        let pcm_path = dir.join(format!("{kind}.a0.pcm"));
        fs::write(&pcm_path, sawtooth_pcm(96_256)).unwrap();
        args.extend([
            "-f".into(),
            "s16le".into(),
            "-ar".into(),
            "48000".into(),
            "-ac".into(),
            "2".into(),
            "-i".into(),
            pcm_path.to_string_lossy().into_owned(),
        ]);
        temps.push(pcm_path);
    }
    if kind == "tracks" {
        let pcm2_path = dir.join("tracks.a1.pcm");
        fs::write(&pcm2_path, vec![0u8; 96_256 * 4]).unwrap();
        let srt_path = dir.join("tracks.srt");
        fs::write(&srt_path, b"1\n00:00:00,500 --> 00:00:01,500\nHello\n").unwrap();
        args.extend([
            "-f".into(),
            "s16le".into(),
            "-ar".into(),
            "48000".into(),
            "-ac".into(),
            "2".into(),
            "-i".into(),
            pcm2_path.to_string_lossy().into_owned(),
            "-i".into(),
            srt_path.to_string_lossy().into_owned(),
            "-map".into(),
            "0:v".into(),
            "-map".into(),
            "1:a".into(),
            "-map".into(),
            "2:a".into(),
            "-map".into(),
            "3:s".into(),
        ]);
        temps.push(pcm2_path);
        temps.push(srt_path);
    }
    args.extend([
        "-c:v".into(),
        "mpeg4".into(),
        "-b:v".into(),
        "2M".into(),
        "-g".into(),
        "12".into(),
        "-bf".into(),
        "0".into(),
    ]);
    if has_audio {
        args.extend(["-c:a".into(), "pcm_s16le".into()]);
        if kind == "audiodelay" {
            args.extend(["-af".into(), "asetpts=PTS+0.5/TB".into()]);
        }
    }
    if kind == "tracks" {
        args.extend([
            "-c:s".into(),
            "srt".into(),
            "-metadata:s:a:0".into(),
            "language=eng".into(),
            "-metadata:s:a:0".into(),
            "title=Main".into(),
            "-metadata:s:a:1".into(),
            "language=jpn".into(),
            "-metadata:s:a:1".into(),
            "title=Commentary".into(),
            "-metadata:s:s:0".into(),
            "language=eng".into(),
        ]);
    }
    args.extend(bitexact.into_iter().map(str::to_owned));
    args.extend([
        "-f".into(),
        "matroska".into(),
        tmp.to_string_lossy().into_owned(),
    ]);
    run_ffmpeg_with_stdin(ffmpeg, &args, |stdin| {
        let mut frame = vec![0u8; w * h * 3 / 2];
        for i in 0..frames {
            fill_index_8(&mut frame, w, h, i);
            stdin.write_all(&frame)?;
        }
        Ok(())
    });
    for t in temps {
        let _ = fs::remove_file(t);
    }
    let _ = fs::rename(&tmp, &out);
    out
}

fn fixtures_dir() -> Option<PathBuf> {
    if let Some(p) = env::var_os("HIKARI_MEDIA_FIXTURES") {
        let path = PathBuf::from(p);
        if path.is_dir() {
            return Some(path);
        }
    }
    static GENERATED: OnceLock<Option<PathBuf>> = OnceLock::new();
    GENERATED
        .get_or_init(|| {
            find_ffmpeg()?;
            let dir =
                env::temp_dir().join(format!("hikari-audio-core-fixtures-{}", std::process::id()));
            fs::create_dir_all(&dir).ok()?;
            Some(dir)
        })
        .clone()
}

fn ensure_fixture(dir: &Path, kind: &str) -> PathBuf {
    let out = dir.join(format!("{kind}.mkv"));
    if out.is_file() {
        return out;
    }
    static GEN_LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    let _guard = GEN_LOCK.get_or_init(|| Mutex::new(())).lock().unwrap();
    if out.is_file() {
        return out;
    }
    let ffmpeg = find_ffmpeg().expect("ffmpeg available");
    generate_fixture(&ffmpeg, dir, kind)
}

fn require_env() -> Option<(PathBuf, PathBuf)> {
    let required = env::var_os("HIKARI_REQUIRE_BITEXACT_FIXTURES").is_some()
        || env::var_os("HIKARI_REQUIRE_MEDIA_GOLDENS").is_some();
    let helper = helper_binary();
    let fixtures = fixtures_dir();
    match (helper, fixtures) {
        (Some(h), Some(f)) => Some((h, f)),
        (h, f) => {
            if required {
                panic!(
                    "missing hikari-media-helper ({h:?}) or media fixtures ({f:?}) while required"
                );
            }
            None
        }
    }
}

fn fixture(dir: &Path, kind: &str) -> String {
    ensure_fixture(dir, kind).to_string_lossy().into_owned()
}

fn left(b: &AudioBlock, i: i64) -> i16 {
    b.sample_i16(i, 0)
}

fn right(b: &AudioBlock, i: i64) -> i16 {
    b.sample_i16(i, 1)
}

fn barcode(f: &IndexedFrame) -> i32 {
    let mut value = 0i32;
    for bit in 0..16 {
        let bx = bit % 4;
        let by = bit / 4;
        let x = ((bx * 2 + 1) * f.width as usize) / 8;
        let y = ((by * 2 + 1) * f.height as usize) / 8;
        let off = y * f.stride as usize + x * 4;
        let g = f.bgra[off + 1];
        if g > 128 {
            value |= 1 << bit;
        }
    }
    value
}

fn open_sync(client: &HelperAudioClient, path: &str) -> Result<SourceTimeline, SourceError> {
    let (tx, rx) = mpsc::channel();
    client.open(
        path,
        None,
        Box::new(move |r| {
            let _ = tx.send(r);
        }),
    );
    rx.recv_timeout(TIMEOUT).expect("open timeout")
}

fn open_indexed_sync(
    client: &HelperAudioClient,
    path: &str,
    track: i32,
    index_path: &str,
    progress: Option<&Arc<Mutex<Vec<i64>>>>,
) -> Result<SourceTimeline, SourceError> {
    let (tx, rx) = mpsc::channel();
    let prog = progress.map(|p| {
        let p = Arc::clone(p);
        Box::new(move |done: i64, _total: i64| p.lock().unwrap().push(done))
            as Box<dyn FnMut(i64, i64) + Send>
    });
    client.open_indexed(
        path,
        IndexRequest {
            audio_track: track,
            index_file: index_path.to_owned(),
        },
        prog,
        Box::new(move |r| {
            let _ = tx.send(r);
        }),
    );
    rx.recv_timeout(TIMEOUT).expect("open_indexed timeout")
}

fn open_audio_sync(client: &HelperAudioClient, track: i32) -> Result<AudioInfo, SourceError> {
    let (tx, rx) = mpsc::channel();
    client.open_audio(
        track,
        Box::new(move |r| {
            let _ = tx.send(r);
        }),
    );
    rx.recv_timeout(TIMEOUT).expect("open_audio timeout")
}

fn audio_sync(
    client: &HelperAudioClient,
    start: i64,
    count: i64,
) -> Result<AudioBlock, SourceError> {
    let (tx, rx) = mpsc::channel();
    client.audio(
        start,
        count,
        Box::new(move |r| {
            let _ = tx.send(r);
        }),
    );
    rx.recv_timeout(TIMEOUT).expect("audio timeout")
}

fn frame_sync(client: &HelperAudioClient, index: i32) -> Result<IndexedFrame, SourceError> {
    let (tx, rx) = mpsc::channel();
    client.frame(
        index,
        Box::new(move |r| {
            let _ = tx.send(r);
        }),
    );
    rx.recv_timeout(TIMEOUT).expect("frame timeout")
}

fn probe_sync(client: &HelperAudioClient, path: &str) -> Result<MediaProbe, AudioFailure> {
    let (tx, rx) = mpsc::channel();
    client.probe(
        path,
        Box::new(move |r| {
            let _ = tx.send(r);
        }),
    );
    rx.recv_timeout(TIMEOUT).expect("probe timeout")
}

fn open_display_sync(
    client: &HelperAudioClient,
    path: &str,
    track: i32,
    index_path: &str,
    progress: Option<&Arc<Mutex<Vec<i64>>>>,
) -> Result<DisplayAudioOpened, AudioFailure> {
    let (tx, rx) = mpsc::channel();
    let p_opt = progress.cloned();
    client.open_display_audio(
        path,
        track,
        index_path,
        Box::new(move |done, _| {
            if let Some(ref p) = p_opt {
                p.lock().unwrap().push(done);
            }
        }),
        Box::new(move |r| {
            let _ = tx.send(r);
        }),
    );
    rx.recv_timeout(TIMEOUT).expect("open_display timeout")
}

fn display_sync(client: &HelperAudioClient, read: BlockRead) -> Result<AudioBlock, AudioFailure> {
    let (tx, rx) = mpsc::channel();
    client.display_audio(
        read,
        Box::new(move |r| {
            let _ = tx.send(r);
        }),
    );
    rx.recv_timeout(TIMEOUT).expect("display_audio timeout")
}

struct TempFolder {
    dir: PathBuf,
}

impl TempFolder {
    fn new(name: &str) -> Self {
        static SEQ: AtomicU64 = AtomicU64::new(1);
        let id = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = env::temp_dir().join(format!(
            "hikari-a1-index-{name}-{}-{id}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Self { dir }
    }

    fn copy(&self, fixtures: &Path, kind: &str) -> String {
        let src = ensure_fixture(fixtures, kind);
        let to = self.dir.join(format!("{kind}.mkv"));
        fs::copy(src, &to).unwrap();
        to.to_string_lossy().into_owned()
    }

    fn index(&self, name: &str) -> String {
        self.dir
            .join("Indices")
            .join(name)
            .to_string_lossy()
            .into_owned()
    }
}

impl Drop for TempFolder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

// parity: AudioFixture.PcmRangesAreExact
#[test]
fn audio_fixture_pcm_ranges_are_exact() {
    let Some((helper, fixtures)) = require_env() else {
        return;
    };
    let client = HelperAudioClient::new(helper);
    let t = open_sync(&client, &fixture(&fixtures, "audio")).unwrap();
    assert!(t.first_audio_track >= 0);
    let info = open_audio_sync(&client, t.first_audio_track).unwrap();
    assert_eq!(info.sample_rate, 48_000);
    assert_eq!(info.channels, 2);
    assert_eq!(info.format, SampleFormat::S16);
    assert_eq!(info.bits_per_sample, 16);
    assert_eq!(info.sample_count, 96_256);
    assert_eq!(info.origin_microseconds, 0);
    for start in [0i64, 1000, 32_760, 50_000] {
        let b = audio_sync(&client, start, 32).unwrap();
        assert_eq!(b.count, 32);
        for i in 0..32 {
            assert_eq!(left(&b, i), ((start + i) % 32_768) as i16);
            assert_eq!(right(&b, i), -(((start + i) % 32_768) as i16));
        }
    }
}

// parity: AudioFixture.RangesEndAtTheSource
#[test]
fn audio_fixture_ranges_end_at_the_source() {
    let Some((helper, fixtures)) = require_env() else {
        return;
    };
    let client = HelperAudioClient::new(helper);
    open_sync(&client, &fixture(&fixtures, "audio")).unwrap();
    assert_eq!(audio_sync(&client, 0, 4).unwrap_err(), SourceError::NotOpen);
    let t = open_sync(&client, &fixture(&fixtures, "audio")).unwrap();
    open_audio_sync(&client, t.first_audio_track).unwrap();
    let tail = audio_sync(&client, 96_250, 100).unwrap();
    assert_eq!(tail.count, 6);
    assert_eq!(left(&tail, 5), (96_255 % 32_768) as i16);
    assert_eq!(
        audio_sync(&client, 96_256, 10).unwrap_err(),
        SourceError::EndOfStream
    );
    let empty = audio_sync(&client, 10, 0).unwrap();
    assert_eq!(empty.count, 0);
}

// parity: AudioFixture.CancelledAndSupersededRangesNeverDeliverSamples
#[test]
fn audio_fixture_cancelled_and_superseded_ranges_never_deliver_samples() {
    let Some((helper, fixtures)) = require_env() else {
        return;
    };
    let client = HelperAudioClient::new(helper);
    let t = open_sync(&client, &fixture(&fixtures, "audio")).unwrap();
    open_audio_sync(&client, t.first_audio_track).unwrap();

    let mut cancelled_rxs = Vec::new();
    for _ in 0..16 {
        let (tx, rx) = mpsc::channel();
        client.audio(
            0,
            48_000,
            Box::new(move |r| {
                let _ = tx.send(r);
            }),
        );
        cancelled_rxs.push(rx);
    }
    client.cancel_reads();
    let mut saw_cancelled = false;
    for rx in cancelled_rxs {
        match rx.recv_timeout(TIMEOUT).unwrap() {
            Ok(_) => assert!(!saw_cancelled, "delivered samples after cancellation"),
            Err(err) => {
                assert_eq!(err, SourceError::Cancelled);
                saw_cancelled = true;
            }
        }
    }
    assert!(saw_cancelled);

    let mut stale_rxs = Vec::new();
    for _ in 0..16 {
        let (tx, rx) = mpsc::channel();
        client.audio(
            0,
            48_000,
            Box::new(move |r| {
                let _ = tx.send(r);
            }),
        );
        stale_rxs.push(rx);
    }
    let (tx_reopen, rx_reopen) = mpsc::channel();
    client.open(
        &fixture(&fixtures, "audio"),
        None,
        Box::new(move |r| {
            let _ = tx_reopen.send(r);
        }),
    );
    let mut saw_stale = false;
    for rx in stale_rxs {
        match rx.recv_timeout(TIMEOUT).unwrap() {
            Ok(_) => assert!(!saw_stale, "delivered samples after open superseded reads"),
            Err(err) => {
                assert_eq!(err, SourceError::Stale);
                saw_stale = true;
            }
        }
    }
    assert!(saw_stale);
    rx_reopen.recv_timeout(TIMEOUT).unwrap().unwrap();
    assert_eq!(audio_sync(&client, 0, 4).unwrap_err(), SourceError::NotOpen);
}

// parity: AudioFixture.HelperLossDuringAudioRequestsIsExplicit
#[test]
fn audio_fixture_helper_loss_during_audio_requests_is_explicit() {
    let Some((helper, fixtures)) = require_env() else {
        return;
    };
    let client = HelperAudioClient::new(helper);
    let t = open_sync(&client, &fixture(&fixtures, "audio")).unwrap();
    open_audio_sync(&client, t.first_audio_track).unwrap();

    let mut pending_rxs = Vec::new();
    for _ in 0..16 {
        let (tx, rx) = mpsc::channel();
        client.audio(
            0,
            48_000,
            Box::new(move |r| {
                let _ = tx.send(r);
            }),
        );
        pending_rxs.push(rx);
    }
    client.stop();
    let mut saw_lost = false;
    for rx in pending_rxs {
        match rx.recv_timeout(TIMEOUT).unwrap() {
            Ok(_) => assert!(!saw_lost, "delivered samples after helper loss"),
            Err(err) => {
                assert_eq!(err, SourceError::HelperLost);
                saw_lost = true;
            }
        }
    }
    assert!(saw_lost);
    assert_eq!(
        audio_sync(&client, 0, 10).unwrap_err(),
        SourceError::HelperLost
    );
}

// parity: AudioFixture.SourcesWithoutAudioReportIt
#[test]
fn audio_fixture_sources_without_audio_report_it() {
    let Some((helper, fixtures)) = require_env() else {
        return;
    };
    let client = HelperAudioClient::new(helper);
    let t = open_sync(&client, &fixture(&fixtures, "cfr")).unwrap();
    assert_eq!(t.first_audio_track, -1);
    assert_eq!(
        open_audio_sync(&client, 0).unwrap_err(),
        SourceError::Unsupported
    );
}

// parity: DisplayAudioFixture.AudioWithoutVideoOpensInTheLegacyFormat
#[test]
fn display_audio_fixture_audio_without_video_opens_in_the_legacy_format() {
    let Some((helper, fixtures)) = require_env() else {
        return;
    };
    let client = HelperAudioClient::new(helper);
    let path = fixture(&fixtures, "audioonly");
    let tracks = probe_sync(&client, &path).unwrap();
    assert!(!tracks.has_video);
    assert_eq!(tracks.audio.len(), 1);
    let opened = open_display_sync(&client, &path, tracks.audio[0].index, "", None).unwrap();
    assert!(opened.new_index);
    let info = opened.info;
    assert_eq!(info.format, SampleFormat::S16);
    assert_eq!(info.bits_per_sample, 16);
    assert_eq!(info.channels, 2);
    assert_eq!(info.channel_layout, 3);
    assert_eq!(info.sample_rate, 48_000);
    assert_eq!(info.sample_count, 96_256);
    assert_eq!(info.origin_microseconds, 0);
    for start in [0i64, 1771, 50_000, 96_200] {
        let b = display_sync(
            &client,
            BlockRead {
                start,
                frames: 56,
                decode: 56,
                fresh: false,
            },
        )
        .unwrap();
        assert_eq!(b.count, 56);
        for i in 0..56 {
            let v = ((((start + i) * 37) % 65_536) - 32_768) as i16;
            assert_eq!(left(&b, i), v);
            assert_eq!(right(&b, i), v / 2);
        }
    }
    assert_eq!(frame_sync(&client, 0).unwrap_err(), SourceError::NotOpen);
    assert_eq!(audio_sync(&client, 0, 4).unwrap_err(), SourceError::NotOpen);
    assert_eq!(
        display_sync(
            &client,
            BlockRead {
                start: 96_256,
                frames: 4,
                decode: 4,
                fresh: false,
            },
        )
        .unwrap_err()
        .error,
        SourceError::EndOfStream
    );
}

// parity: DisplayAudioFixture.SampleZeroIsTheFirstVideoFrame
#[test]
fn display_audio_fixture_sample_zero_is_the_first_video_frame() {
    let Some((helper, fixtures)) = require_env() else {
        return;
    };
    let client = HelperAudioClient::new(helper);
    let opened =
        open_display_sync(&client, &fixture(&fixtures, "audiodelay"), 1, "", None).unwrap();
    assert_eq!(opened.info.sample_count, 96_256 + 24_000);
    let before = display_sync(
        &client,
        BlockRead {
            start: 23_990,
            frames: 10,
            decode: 10,
            fresh: false,
        },
    )
    .unwrap();
    for i in 0..10 {
        assert_eq!(left(&before, i), 0);
    }
    let b = display_sync(
        &client,
        BlockRead {
            start: 24_000,
            frames: 40,
            decode: 40,
            fresh: false,
        },
    )
    .unwrap();
    for i in 0..40 {
        assert_eq!(left(&b, i), (i % 32_768) as i16);
        assert_eq!(right(&b, i), -((i % 32_768) as i16));
    }
}

// parity: DisplayAudioFixture.ProbeListsTheAudioTracks
#[test]
fn display_audio_fixture_probe_lists_the_audio_tracks() {
    let Some((helper, fixtures)) = require_env() else {
        return;
    };
    let client = HelperAudioClient::new(helper);
    let path = fixture(&fixtures, "tracks");
    let tracks = probe_sync(&client, &path).unwrap();
    assert!(tracks.has_video);
    assert_eq!(tracks.audio.len(), 2);
    assert_eq!(tracks.audio[0].index, 1);
    assert!(tracks.audio[0].has_name);
    assert_eq!(tracks.audio[0].name, "Main");
    assert_eq!(tracks.audio[0].language, "eng");
    assert_eq!(tracks.audio[0].codec, "pcm_s16le");
    assert_eq!(tracks.audio[1].index, 2);
    assert_eq!(tracks.audio[1].name, "Commentary");
    assert_eq!(tracks.audio[1].language, "jpn");

    open_display_sync(&client, &path, 2, "", None).unwrap();
    let b = display_sync(
        &client,
        BlockRead {
            start: 1000,
            frames: 8,
            decode: 8,
            fresh: false,
        },
    )
    .unwrap();
    assert_eq!(left(&b, 0), 0);

    open_display_sync(&client, &path, 1, "", None).unwrap();
    let b = display_sync(
        &client,
        BlockRead {
            start: 1000,
            frames: 8,
            decode: 8,
            fresh: false,
        },
    )
    .unwrap();
    assert_eq!(left(&b, 0), 1000);
}

// parity: DisplayAudioFixture.TheVideosIndexFileIsWrittenAndReadBack
#[test]
fn display_audio_fixture_the_videos_index_file_is_written_and_read_back() {
    let Some((helper, fixtures)) = require_env() else {
        return;
    };
    let folder = TempFolder::new("video");
    let client = HelperAudioClient::new(helper);
    let path = folder.copy(&fixtures, "tracks");
    let file = folder.index("tracks_2.ffindex");
    let progress = Arc::new(Mutex::new(Vec::new()));
    let first = open_indexed_sync(&client, &path, 2, &file, Some(&progress)).unwrap();
    assert!(first.new_index);
    assert!(!progress.lock().unwrap().is_empty());
    assert!(Path::new(&file).exists());
    assert!(first.handoff_index_file.is_empty());
    assert_eq!(first.first_audio_track, 1);
    assert_eq!(first.audio_tracks, vec![1, 2]);
    open_audio_sync(&client, 2).unwrap();

    progress.lock().unwrap().clear();
    let again = open_indexed_sync(&client, &path, 2, &file, Some(&progress)).unwrap();
    assert!(!again.new_index);
    assert!(progress.lock().unwrap().is_empty());
    assert_eq!(again.pts, first.pts);
    let f = frame_sync(&client, 3).unwrap();
    assert_eq!(barcode(&f), 3);
    client.stop();
}

// parity: DisplayAudioFixture.TheBoxReadsTheVideosIndexInItsOwnHelper
#[test]
fn display_audio_fixture_the_box_reads_the_videos_index_in_its_own_helper() {
    let Some((helper, fixtures)) = require_env() else {
        return;
    };
    let folder = TempFolder::new("box");
    let source = HelperAudioClient::new(&helper);
    let path = folder.copy(&fixtures, "tracks");
    let file = folder.index("tracks_1.ffindex");
    open_indexed_sync(&source, &path, 1, &file, None).unwrap();

    let box_client = HelperAudioClient::new(&helper);
    let progress = Arc::new(Mutex::new(Vec::new()));
    let opened = open_display_sync(&box_client, &path, 1, &file, Some(&progress)).unwrap();
    assert!(!opened.new_index);
    assert!(progress.lock().unwrap().is_empty());
    assert_eq!(opened.info.sample_count, 96_256);

    let (tx_b, rx_b) = mpsc::channel();
    let (tx_f, rx_f) = mpsc::channel();
    box_client.display_audio(
        BlockRead {
            start: 1000,
            frames: 4,
            decode: 4,
            fresh: false,
        },
        Box::new(move |r| {
            let _ = tx_b.send(r);
        }),
    );
    source.frame(
        5,
        Box::new(move |r| {
            let _ = tx_f.send(r);
        }),
    );
    let block = rx_b.recv_timeout(TIMEOUT).unwrap().unwrap();
    let shown = rx_f.recv_timeout(TIMEOUT).unwrap().unwrap();
    assert_eq!(left(&block, 0), 1000);
    assert_eq!(barcode(&shown), 5);
    assert_ne!(box_client.helper_pid(), source.helper_pid());

    let other_file = folder.index("tracks_2.ffindex");
    let other = open_display_sync(&box_client, &path, 2, &other_file, None).unwrap();
    assert!(other.new_index);
    assert!(Path::new(&other_file).exists());
    source.stop();
    box_client.stop();
}

// parity: DisplayAudioFixture.AStaleOrForeignIndexFileIsIndexedAgain
#[test]
fn display_audio_fixture_a_stale_or_foreign_index_file_is_indexed_again() {
    let Some((helper, fixtures)) = require_env() else {
        return;
    };
    let folder = TempFolder::new("stale");
    let client = HelperAudioClient::new(helper);
    let path = folder.copy(&fixtures, "tracks");
    let file = folder.index("tracks_1.ffindex");
    open_indexed_sync(&client, &path, 1, &file, None).unwrap();
    client.stop();

    let idx_mtime = fs::metadata(&file).unwrap().modified().unwrap();
    OpenOptions::new()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(idx_mtime + Duration::from_secs(5))
        .unwrap();
    let stale = open_indexed_sync(&client, &path, 1, &file, None).unwrap();
    assert!(stale.new_index);

    let other_path = folder.copy(&fixtures, "audio");
    open_indexed_sync(&client, &other_path, 1, &file, None).unwrap();
    let path_mtime = fs::metadata(&path).unwrap().modified().unwrap();
    OpenOptions::new()
        .write(true)
        .open(&file)
        .unwrap()
        .set_modified(path_mtime + Duration::from_secs(5))
        .unwrap();
    let foreign = open_indexed_sync(&client, &path, 1, &file, None).unwrap();
    assert!(foreign.new_index);
    assert_eq!(foreign.audio_tracks, vec![1, 2]);

    let plain = open_sync(&client, &fixture(&fixtures, "tracks")).unwrap();
    assert!(plain.new_index);
    open_audio_sync(&client, 1).unwrap();
    open_audio_sync(&client, 2).unwrap();
    client.stop();
}

// parity: DisplayAudioFixture.SameNamedVideosInTwoFoldersKeepTheirOwnIndexes
#[test]
fn display_audio_fixture_same_named_videos_in_two_folders_keep_their_own_indexes() {
    let Some((helper, fixtures)) = require_env() else {
        return;
    };
    let folder = TempFolder::new("same-name");
    let client = HelperAudioClient::new(helper);
    fs::create_dir_all(folder.dir.join("raws")).unwrap();
    fs::create_dir_all(folder.dir.join("encode")).unwrap();
    let raws = folder.dir.join("raws").join("Show - 01.mkv");
    let encode = folder.dir.join("encode").join("Show - 01.mkv");
    fs::copy(ensure_fixture(&fixtures, "tracks"), &raws).unwrap();
    fs::copy(ensure_fixture(&fixtures, "audio"), &encode).unwrap();
    let raws_s = raws.to_string_lossy().into_owned();
    let encode_s = encode.to_string_lossy().into_owned();
    let indices = folder.dir.join("Indices");

    for p in [&raws_s, &encode_s] {
        let idx = index_file(&indices, p, 1).to_string_lossy().into_owned();
        let first = open_indexed_sync(&client, p, 1, &idx, None).unwrap();
        assert!(first.new_index);
    }
    for _round in 0..2 {
        for p in [&raws_s, &encode_s] {
            let progress = Arc::new(Mutex::new(Vec::new()));
            let idx = index_file(&indices, p, 1).to_string_lossy().into_owned();
            let again = open_indexed_sync(&client, p, 1, &idx, Some(&progress)).unwrap();
            assert!(!again.new_index);
            assert!(progress.lock().unwrap().is_empty());
        }
    }
    client.stop();
}

// parity: DisplayAudioFixture.AnIndexUnderItsLegacyNameIsStillRead
#[test]
fn display_audio_fixture_an_index_under_its_legacy_name_is_still_read() {
    let Some((helper, fixtures)) = require_env() else {
        return;
    };
    let folder = TempFolder::new("legacy-name");
    let client = HelperAudioClient::new(helper);
    let path = folder.copy(&fixtures, "tracks");
    let indices = folder.dir.join("Indices");
    let legacy_idx = indices
        .join(legacy_index_name(&path, 1))
        .to_string_lossy()
        .into_owned();
    open_indexed_sync(&client, &path, 1, &legacy_idx, None).unwrap();
    let own_idx = index_file(&indices, &path, 1)
        .to_string_lossy()
        .into_owned();
    let again = open_indexed_sync(&client, &path, 1, &own_idx, None).unwrap();
    assert!(!again.new_index);

    let other = folder.dir.join("other");
    fs::create_dir_all(&other).unwrap();
    let same_name = other.join("tracks.mkv");
    fs::copy(ensure_fixture(&fixtures, "audio"), &same_name).unwrap();
    let same_s = same_name.to_string_lossy().into_owned();
    let other_idx = index_file(&indices, &same_s, 1)
        .to_string_lossy()
        .into_owned();
    let foreign = open_indexed_sync(&client, &same_s, 1, &other_idx, None).unwrap();
    assert!(foreign.new_index);

    let own_idx2 = index_file(&indices, &path, 1)
        .to_string_lossy()
        .into_owned();
    let mine = open_indexed_sync(&client, &path, 1, &own_idx2, None).unwrap();
    assert!(!mine.new_index);
    client.stop();
}

// parity: DisplayAudioFixture.BlocksAreReadIntoTheBlockBufferAsLegacyReadThem
#[test]
fn display_audio_fixture_blocks_are_read_into_the_block_buffer_as_legacy_read_them() {
    let Some((helper, fixtures)) = require_env() else {
        return;
    };
    let client = HelperAudioClient::new(helper);
    let path = fixture(&fixtures, "audioonly");
    let tracks = probe_sync(&client, &path).unwrap();
    assert_eq!(tracks.audio.len(), 1);
    let track = tracks.audio[0].index;
    open_display_sync(&client, &path, track, "", None).unwrap();

    let value = |i: i64| -> i16 { (((i * 37) % 65_536) - 32_768) as i16 };
    display_sync(
        &client,
        BlockRead {
            start: 0,
            frames: 56,
            decode: 56,
            fresh: false,
        },
    )
    .unwrap();
    let second = display_sync(
        &client,
        BlockRead {
            start: 1000,
            frames: 56,
            decode: 10,
            fresh: false,
        },
    )
    .unwrap();
    assert_eq!(second.count, 56);
    for i in 0..10 {
        assert_eq!(left(&second, i), value(1000 + i));
    }
    for i in 10..28 {
        assert_eq!(left(&second, i), 0);
    }
    for i in 28..56 {
        assert_eq!(left(&second, i), value(i));
        assert_eq!(right(&second, i), value(i) / 2);
    }
    let fresh = display_sync(
        &client,
        BlockRead {
            start: 1000,
            frames: 56,
            decode: 10,
            fresh: true,
        },
    )
    .unwrap();
    assert_eq!(left(&fresh, 0), value(1000));
    for i in 28..56 {
        assert_eq!(left(&fresh, i), 0);
    }
    let nothing = display_sync(
        &client,
        BlockRead {
            start: 0,
            frames: 56,
            decode: 4,
            fresh: false,
        },
    )
    .unwrap();
    assert_eq!(left(&nothing, 3), value(3));
    assert_eq!(left(&nothing, 4), 0);
    assert_eq!(right(&nothing, 27), 0);
    assert_eq!(left(&nothing, 40), value(40));

    let failed = display_sync(
        &client,
        BlockRead {
            start: 96_250,
            frames: 56,
            decode: 56,
            fresh: false,
        },
    )
    .unwrap_err();
    assert_eq!(failed.stage, AudioStage::Read);
    assert!(!failed.message.is_empty());
    assert_eq!(failed.samples, nothing.samples);

    open_display_sync(&client, &path, track, "", None).unwrap();
    let reopened = display_sync(
        &client,
        BlockRead {
            start: 0,
            frames: 56,
            decode: 0,
            fresh: false,
        },
    )
    .unwrap();
    assert!(reopened.samples.iter().all(|&b| b == 0));
}

// parity: DisplayAudioFixture.TheIndexIsHandedOverWhenItsFileCannotBeWritten
#[test]
fn display_audio_fixture_the_index_is_handed_over_when_its_file_cannot_be_written() {
    let Some((helper, fixtures)) = require_env() else {
        return;
    };
    let folder = TempFolder::new("handoff");
    let source = HelperAudioClient::new(&helper);
    let path = folder.copy(&fixtures, "tracks");
    let indices = folder.dir.join("Indices");
    fs::create_dir_all(&indices).unwrap();
    let file = folder.index("tracks_1.ffindex");
    // Place a directory at the index file path so writing it fails cross-platform (including as root).
    fs::create_dir_all(&file).unwrap();

    let progress = Arc::new(Mutex::new(Vec::new()));
    let video = open_indexed_sync(&source, &path, 1, &file, Some(&progress)).unwrap();
    assert!(video.new_index);
    assert!(!progress.lock().unwrap().is_empty());
    assert!(!Path::new(&file).is_file());
    let handoff = video.handoff_index_file.clone();
    assert!(!handoff.is_empty());
    assert!(Path::new(&handoff).is_file());
    assert_ne!(Path::new(&handoff).parent(), Some(indices.as_path()));

    let box_client = HelperAudioClient::new(&helper);
    progress.lock().unwrap().clear();
    let opened = open_display_sync(&box_client, &path, 1, &handoff, Some(&progress)).unwrap();
    assert!(!opened.new_index);
    assert!(progress.lock().unwrap().is_empty());
    let b = display_sync(
        &box_client,
        BlockRead {
            start: 1000,
            frames: 4,
            decode: 4,
            fresh: false,
        },
    )
    .unwrap();
    assert_eq!(left(&b, 0), 1000);
    box_client.stop();

    source.release_index_handoff(&format!("{handoff}.other"));
    assert!(Path::new(&handoff).exists());
    source.release_index_handoff(&handoff);
    assert!(!Path::new(&handoff).exists());

    let again = open_indexed_sync(&source, &path, 1, &file, None).unwrap();
    assert!(!again.handoff_index_file.is_empty());
    assert_ne!(again.handoff_index_file, handoff);
    assert!(Path::new(&again.handoff_index_file).exists());

    let cfr = folder.copy(&fixtures, "cfr");
    let elsewhere = folder
        .dir
        .join("elsewhere")
        .join("cfr_-1.ffindex")
        .to_string_lossy()
        .into_owned();
    let plain = open_indexed_sync(&source, &cfr, -1, &elsewhere, None).unwrap();
    assert!(plain.handoff_index_file.is_empty());
    assert!(!Path::new(&again.handoff_index_file).exists());

    let last_handoff = {
        let ending = HelperAudioClient::new(&helper);
        let res = open_indexed_sync(&ending, &path, 1, &file, None).unwrap();
        assert!(!res.handoff_index_file.is_empty());
        assert!(Path::new(&res.handoff_index_file).exists());
        res.handoff_index_file
    };
    assert!(!Path::new(&last_handoff).exists());
    source.stop();
}

// parity: DisplayAudioFixture.FailuresCarryTheStageAndFfms2sText
#[test]
fn display_audio_fixture_failures_carry_the_stage_and_ffms2s_text() {
    let Some((helper, fixtures)) = require_env() else {
        return;
    };
    let client = HelperAudioClient::new(helper);
    let missing = probe_sync(&client, "/nonexistent/missing.wav").unwrap_err();
    assert_eq!(missing.stage, AudioStage::Indexer);
    assert!(!missing.message.is_empty());
    let no_audio = open_display_sync(&client, &fixture(&fixtures, "cfr"), 0, "", None).unwrap_err();
    assert_eq!(no_audio.error, SourceError::Unsupported);
    open_display_sync(&client, &fixture(&fixtures, "audio"), 1, "", None).unwrap();
}

// parity: WebmAudio.TheToneOpensAsTheAudioBoxsWaveform
#[test]
fn webm_audio_the_tone_opens_as_the_audio_boxs_waveform() {
    let Some((helper, _fixtures)) = require_env() else {
        return;
    };
    let wdir = webm_dir();
    let client = HelperAudioClient::new(helper);
    for name in [
        "vp8-vorbis.webm",
        "vp9-opus.webm",
        "av1-opus.webm",
        "tone.opus",
        "tone.mka",
    ] {
        let path = wdir.join(name).to_string_lossy().into_owned();
        let tracks = probe_sync(&client, &path).unwrap_or_else(|e| panic!("{name}: {}", e.message));
        assert_eq!(tracks.audio.len(), 1, "{name}");
        let opened = open_display_sync(&client, &path, tracks.audio[0].index, "", None)
            .unwrap_or_else(|e| panic!("{name}: {}", e.message));
        let info = opened.info;
        assert_eq!(info.sample_rate, 48_000, "{name}");
        assert_eq!(info.channels, 2, "{name}");
        assert!((info.sample_count - 96_000).abs() <= 1000, "{name}");
        let b = display_sync(
            &client,
            BlockRead {
                start: 4800,
                frames: 4800,
                decode: 4800,
                fresh: false,
            },
        )
        .unwrap();
        let mut peak = 0i32;
        let mut crossings = 0i32;
        for i in 0..b.count {
            let l = i32::from(left(&b, i));
            let r = i32::from(right(&b, i));
            peak = peak.max(l.abs());
            if i > 0 && (left(&b, i - 1) < 0) != (left(&b, i) < 0) {
                crossings += 1;
            }
            assert!((l - r).abs() <= 64, "{name} frame {i}: l={l} r={r}");
        }
        assert!((peak - 2896).abs() <= 150, "{name}: peak={peak}");
        assert!((crossings - 88).abs() <= 2, "{name}: crossings={crossings}");
    }
}

#[cfg(target_os = "linux")]
fn helper_holds_file(pid: u32, target: &Path) -> bool {
    let Ok(canon) = fs::canonicalize(target) else {
        return false;
    };
    let Ok(entries) = fs::read_dir(format!("/proc/{pid}/fd")) else {
        return false;
    };
    for entry in entries.flatten() {
        if let Ok(link) = fs::read_link(entry.path())
            && link == canon
        {
            return true;
        }
    }
    false
}

// parity: DisplayAudioFixture.ClosingTheBoxLetsGoOfTheFile
#[test]
fn display_audio_fixture_closing_the_box_lets_go_of_the_file() {
    let Some((helper, fixtures)) = require_env() else {
        return;
    };
    let folder = TempFolder::new("close-file");
    let clip = folder.dir.join("audio.mka");
    fs::copy(ensure_fixture(&fixtures, "audioonly"), &clip).unwrap();
    let clip_s = clip.to_string_lossy().into_owned();

    let client = HelperAudioClient::new(helper);
    let tracks = probe_sync(&client, &clip_s).unwrap();
    assert_eq!(tracks.audio.len(), 1);
    let track = tracks.audio[0].index;
    open_display_sync(&client, &clip_s, track, "", None).unwrap();
    display_sync(
        &client,
        BlockRead {
            start: 0,
            frames: 56,
            decode: 56,
            fresh: false,
        },
    )
    .unwrap();
    #[cfg(target_os = "linux")]
    {
        let pid = client.helper_pid().unwrap();
        assert!(helper_holds_file(pid, &clip));
    }
    client.close_display();
    let deadline = Instant::now() + Duration::from_secs(5);
    #[cfg(target_os = "linux")]
    {
        let pid = client.helper_pid().unwrap();
        while helper_holds_file(pid, &clip) {
            assert!(
                Instant::now() < deadline,
                "helper still holds {}",
                clip.display()
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        let renamed = folder.dir.join("audio-renamed.mka");
        while fs::rename(&clip, &renamed).is_err() {
            assert!(
                Instant::now() < deadline,
                "helper still holds {}",
                clip.display()
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        fs::rename(&renamed, &clip).unwrap();
    }
    assert_eq!(
        display_sync(
            &client,
            BlockRead {
                start: 0,
                frames: 56,
                decode: 56,
                fresh: false,
            },
        )
        .unwrap_err()
        .error,
        SourceError::NotOpen
    );
    open_display_sync(&client, &clip_s, track, "", None).unwrap();
    client.stop();
}

fn begin_pcm_sync(
    client: &HelperAudioClient,
    start: i64,
    count: i64,
    out_rate: i32,
    out_channels: i32,
) -> Result<PcmStream, SourceError> {
    let (tx, rx) = mpsc::channel();
    client.begin_pcm(
        start,
        count,
        out_rate,
        out_channels,
        Box::new(move |r| {
            let _ = tx.send(r);
        }),
    );
    rx.recv_timeout(TIMEOUT).expect("begin_pcm timeout")
}

fn next_pcm_sync(client: &HelperAudioClient, max_frames: i64) -> Result<PcmChunk, SourceError> {
    let (tx, rx) = mpsc::channel();
    client.next_pcm(
        max_frames,
        Box::new(move |r| {
            let _ = tx.send(r);
        }),
    );
    rx.recv_timeout(TIMEOUT).expect("next_pcm timeout")
}

fn read_all_pcm(client: &HelperAudioClient, chunk_frames: i64) -> (Vec<f32>, usize) {
    let mut out = Vec::new();
    let mut chunks = 0usize;
    loop {
        let chunk = next_pcm_sync(client, chunk_frames).expect("next_pcm");
        if chunk.count > 0 {
            chunks += 1;
            out.extend_from_slice(&chunk.samples);
        }
        if chunk.end {
            break;
        }
    }
    (out, chunks)
}

fn open_pcm_fixture(helper: PathBuf, fixtures: &Path) -> HelperAudioClient {
    let client = HelperAudioClient::new(helper);
    let tl = open_sync(&client, &fixture(fixtures, "audio")).expect("open audio fixture");
    open_audio_sync(&client, tl.first_audio_track).expect("open audio track");
    client
}

// parity: PcmFixture.WithoutResamplingTheRangeIsSampleExact
#[test]
fn pcm_fixture_without_resampling_the_range_is_sample_exact() {
    let Some((helper, fixtures)) = require_env() else {
        return;
    };
    let client = open_pcm_fixture(helper, &fixtures);
    let stream = begin_pcm_sync(&client, 1000, 4800, 48_000, 2).expect("begin_pcm");
    assert_eq!(stream.total_frames, 4800);
    let (pcm, chunks) = read_all_pcm(&client, 1000);
    assert_eq!(pcm.len(), 4800 * 2);
    assert_eq!(chunks, 5);
    for k in 0..4800usize {
        let v = ((1000 + k) % 32_768) as f32 / 32_768.0;
        assert_eq!(pcm[2 * k], v, "left sample {k}");
        assert_eq!(pcm[2 * k + 1], -v, "right sample {k}");
    }
    client.stop();
}

// parity: PcmFixture.ResamplingKeepsTheExactLengthAndTheTimeline
#[test]
fn pcm_fixture_resampling_keeps_the_exact_length_and_the_timeline() {
    let Some((helper, fixtures)) = require_env() else {
        return;
    };
    let client = open_pcm_fixture(helper, &fixtures);
    let stream = begin_pcm_sync(&client, 1000, 4800, 44_100, 2).expect("begin_pcm");
    assert_eq!(stream.total_frames, 4410);
    let (pcm, _) = read_all_pcm(&client, 4410);
    assert_eq!(pcm.len(), 4410 * 2);
    let mut worst = 0.0f64;
    for k in 64..(4410 - 64) {
        let expected = (1000.0 + (k as f64) * 48_000.0 / 44_100.0) / 32_768.0;
        worst = worst.max((f64::from(pcm[2 * k]) - expected).abs());
    }
    assert!(
        worst * 32_768.0 < 1.0,
        "resampled ramp worst error {} steps",
        worst * 32_768.0
    );
    client.stop();
}

// parity: PcmFixture.ChunksJoinWithoutSeams
#[test]
fn pcm_fixture_chunks_join_without_seams() {
    let Some((helper, fixtures)) = require_env() else {
        return;
    };
    let client = open_pcm_fixture(helper, &fixtures);
    begin_pcm_sync(&client, 1000, 4800, 44_100, 2).expect("begin whole");
    let (whole, _) = read_all_pcm(&client, 4410);
    begin_pcm_sync(&client, 1000, 4800, 44_100, 2).expect("begin pieces");
    let (pieces, _) = read_all_pcm(&client, 333);
    assert_eq!(whole, pieces);
    client.stop();
}

// parity: PcmFixture.ChannelsAreMappedByLayout
#[test]
fn pcm_fixture_channels_are_mapped_by_layout() {
    let Some((helper, fixtures)) = require_env() else {
        return;
    };
    let client = open_pcm_fixture(helper, &fixtures);
    begin_pcm_sync(&client, 1000, 4800, 48_000, 1).expect("begin mono");
    let (mono, _) = read_all_pcm(&client, 4800);
    assert_eq!(mono.len(), 4800);
    for (i, v) in mono.iter().enumerate() {
        assert!(v.abs() < 1e-6, "mono sample {i} = {v}");
    }
    client.stop();
}

// parity: PcmFixture.RangesEndAtTheSource
#[test]
fn pcm_fixture_ranges_end_at_the_source() {
    let Some((helper, fixtures)) = require_env() else {
        return;
    };
    let client = open_pcm_fixture(helper, &fixtures);
    let stream = begin_pcm_sync(&client, 96_200, 1000, 48_000, 2).expect("begin tail");
    assert_eq!(stream.count, 56);
    assert_eq!(stream.total_frames, 56);
    let (pcm, _) = read_all_pcm(&client, 1000);
    assert_eq!(pcm.len(), 56 * 2);
    assert_eq!(
        begin_pcm_sync(&client, 96_256, 10, 48_000, 2),
        Err(SourceError::EndOfStream)
    );
    client.stop();
}
