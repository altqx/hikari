use std::env;
use std::fs::{self};
use std::io::Write;
use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, Weak, mpsc};
use std::time::Duration;

use hikari_audio_core::helper_client::{HelperAudioClient, IndexedFrame};
use hikari_audio_core::port::{
    AudioBlock, AudioFailure, AudioInfo, BlockRead, DisplayAudioOpened, DisplayAudioPort,
    IndexRequest, MediaProbe, OpenedCallback, ProbedCallback, ProgressCallback, ReadCallback,
    SampleFormat, SourceError, SourceTimeline,
};
use hikari_audio_core::{AudioBox, AudioBoxState, AudioCacheSettings, LogLevel};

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

#[derive(Debug)]
enum Fixtures {
    Given(PathBuf),
    Generated(Arc<TempFolder>),
}

impl Deref for Fixtures {
    type Target = Path;

    fn deref(&self) -> &Path {
        match self {
            Self::Given(dir) => dir,
            Self::Generated(folder) => &folder.dir,
        }
    }
}

fn fixtures() -> Option<Fixtures> {
    if let Some(p) = env::var_os("HIKARI_MEDIA_FIXTURES") {
        let path = PathBuf::from(p);
        if path.is_dir() {
            return Some(Fixtures::Given(path));
        }
    }
    find_ffmpeg()?;
    static GENERATED: Mutex<Weak<TempFolder>> = Mutex::new(Weak::new());
    let mut generated = GENERATED.lock().unwrap();
    let folder = generated.upgrade().unwrap_or_else(|| {
        let folder = Arc::new(TempFolder::new("fixtures"));
        *generated = Arc::downgrade(&folder);
        folder
    });
    Some(Fixtures::Generated(folder))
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

fn require_env() -> Option<(PathBuf, Fixtures)> {
    let required = env::var_os("HIKARI_REQUIRE_BITEXACT_FIXTURES").is_some()
        || env::var_os("HIKARI_REQUIRE_MEDIA_GOLDENS").is_some();
    let helper = helper_binary();
    let fixtures = fixtures();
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

#[derive(Debug)]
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

type AudioReply = Result<AudioBlock, SourceError>;

/// Reads whose replies cannot arrive until the returned sender is dropped.
fn reads_behind_a_held_reply(
    client: &HelperAudioClient,
) -> (mpsc::Sender<()>, Vec<mpsc::Receiver<AudioReply>>) {
    let (arrived, first_reply) = mpsc::channel();
    let (release, held) = mpsc::channel::<()>();
    client.audio(
        0,
        4,
        Box::new(move |reply| {
            let _ = arrived.send(reply);
            let _ = held.recv();
        }),
    );
    first_reply.recv_timeout(TIMEOUT).unwrap().unwrap();
    let reads = (0..16)
        .map(|_| {
            let (tx, rx) = mpsc::channel();
            client.audio(
                0,
                48_000,
                Box::new(move |reply| {
                    let _ = tx.send(reply);
                }),
            );
            rx
        })
        .collect();
    (release, reads)
}

#[test]
fn audio_fixture_cancelled_and_superseded_ranges_never_deliver_samples() {
    let Some((helper, fixtures)) = require_env() else {
        return;
    };
    let client = HelperAudioClient::new(helper);
    let t = open_sync(&client, &fixture(&fixtures, "audio")).unwrap();
    open_audio_sync(&client, t.first_audio_track).unwrap();

    let (release, reads) = reads_behind_a_held_reply(&client);
    client.cancel_reads();
    drop(release);
    for read in reads {
        let reply = read.recv_timeout(TIMEOUT).unwrap();
        assert_eq!(reply.unwrap_err(), SourceError::Cancelled);
    }
    audio_sync(&client, 0, 4).unwrap();

    let (release, reads) = reads_behind_a_held_reply(&client);
    let (tx_reopen, rx_reopen) = mpsc::channel();
    client.open(
        &fixture(&fixtures, "audio"),
        None,
        Box::new(move |r| {
            let _ = tx_reopen.send(r);
        }),
    );
    drop(release);
    for read in reads {
        let reply = read.recv_timeout(TIMEOUT).unwrap();
        assert_eq!(reply.unwrap_err(), SourceError::Stale);
    }
    rx_reopen.recv_timeout(TIMEOUT).unwrap().unwrap();
    assert_eq!(audio_sync(&client, 0, 4).unwrap_err(), SourceError::NotOpen);
}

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

/// Ends the helper process at the first read.
struct HelperThatEnds {
    client: HelperAudioClient,
    ended: AtomicBool,
}

impl DisplayAudioPort for HelperThatEnds {
    fn probe(&self, path: &str, done: ProbedCallback) {
        self.client.probe(path, done);
    }

    fn open_display_audio(
        &self,
        path: &str,
        track: i32,
        index_file: &str,
        progress: ProgressCallback,
        done: OpenedCallback,
    ) {
        self.client
            .open_display_audio(path, track, index_file, progress, done);
    }

    fn display_audio(&self, read: BlockRead, done: ReadCallback) {
        if !self.ended.swap(true, Ordering::SeqCst) {
            let pid = self
                .client
                .helper_pid()
                .expect("running helper")
                .to_string();
            let mut end = if cfg!(windows) {
                let mut end = Command::new("taskkill");
                end.args(["/F", "/PID", &pid]);
                end
            } else {
                let mut end = Command::new("kill");
                end.args(["-9", &pid]);
                end
            };
            assert!(end.stdout(Stdio::null()).status().unwrap().success());
        }
        self.client.display_audio(read, done);
    }

    fn cancel_display(&self) {
        self.client.cancel_display();
    }

    fn close_display(&self) {
        self.client.close_display();
    }
}

#[test]
fn audio_opens_again_after_its_helper_ended_while_reading() {
    let Some((helper, fixtures)) = require_env() else {
        return;
    };
    let folder = TempFolder::new("ended");
    let path = folder.copy(&fixtures, "tracks");
    let audio_box = AudioBox::new(Arc::new(HelperThatEnds {
        client: HelperAudioClient::new(helper),
        ended: AtomicBool::new(false),
    }));
    let settings = AudioCacheSettings {
        cache_dir: folder.dir.join("AudioCache"),
        index_dir: folder.dir.join("Indices"),
        ..AudioCacheSettings::default()
    };
    audio_box.set_settings(Some(Arc::new(move || settings.clone())));
    let messages = Arc::new(Mutex::new(Vec::new()));
    let shown = Arc::clone(&messages);
    audio_box.set_log(Some(Arc::new(move |text, level| {
        if level == LogLevel::Shown {
            shown.lock().unwrap().push(text.to_owned());
        }
    })));
    let (changed, changes) = mpsc::channel();
    audio_box.set_observer(Some(Arc::new(move || {
        let _ = changed.send(());
    })));
    let open = || {
        audio_box.open(&path);
        while matches!(
            audio_box.state(),
            AudioBoxState::Opening | AudioBoxState::Loading
        ) {
            changes.recv_timeout(TIMEOUT).expect("audio box timeout");
        }
    };

    open();
    assert_eq!(audio_box.state(), AudioBoxState::Closed);
    assert_eq!(audio_box.error(), Some(SourceError::HelperLost));
    assert_eq!(
        *messages.lock().unwrap(),
        [format!("Cannot open audio {path}")]
    );

    open();
    assert_eq!(audio_box.state(), AudioBoxState::Ready);
    assert!(!audio_box.cache_reused());
    let audio = audio_box.audio().unwrap();
    assert_eq!(audio.sample_count(), 96_256);
    let mut frame = vec![0i16; audio.channels() as usize];
    audio.read_frames(1000, 1, &mut frame);
    assert_eq!(frame[0], 1000);
}
