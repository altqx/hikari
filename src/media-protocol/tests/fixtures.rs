#![forbid(unsafe_code)]

//! Verifies that every generated media fixture is bit-exact across runs.
//!
//! `HIKARI_REQUIRE_BITEXACT_FIXTURES=1` fails if the system `ffmpeg` CLI is missing.
//! `HIKARI_UPDATE_FIXTURE_LINES=1` rewrites line 1 (`fixture <name> <len fnv1a:...>`) of the
//! corresponding `goldens/<name>.txt` files.

mod media_fixtures;

use media_fixtures::{
    FixtureDigest, ffmpeg_binary, generate_ffmpeg_all, generate_mpegts, generate_pure_ebml,
};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::{env, fs};

fn goldens_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("goldens")
}

fn webm_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("repo root")
        .join("tests/fixtures/webm")
}

fn golden_line_1(name: &str) -> String {
    let path = goldens_dir().join(format!("{name}.txt"));
    let text =
        fs::read_to_string(&path).unwrap_or_else(|e| panic!("cannot read {}: {e}", path.display()));
    text.lines()
        .find(|line| !line.starts_with('#'))
        .unwrap_or_else(|| panic!("{} has no fixture line", path.display()))
        .to_owned()
}

fn update_golden_line_1(digest: &FixtureDigest) {
    let path = goldens_dir().join(format!("{}.txt", digest.name));
    let text =
        fs::read_to_string(&path).unwrap_or_else(|e| panic!("cannot read {}: {e}", path.display()));
    let mut updated = false;
    let mut out = String::with_capacity(text.len());
    for line in text.lines() {
        if !updated && !line.starts_with('#') {
            assert!(
                line.starts_with("fixture "),
                "unexpected line 1 in {}: {line}",
                path.display()
            );
            out.push_str(&digest.golden_line());
            updated = true;
        } else {
            out.push_str(line);
        }
        out.push('\n');
    }
    assert!(updated, "no fixture line replaced in {}", path.display());
    fs::write(&path, out).unwrap_or_else(|e| panic!("cannot write {}: {e}", path.display()));
}

fn ffprobe_binary() -> Option<PathBuf> {
    let candidate = env::var_os("HIKARI_FFPROBE")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("ffprobe"));
    let ok = Command::new(&candidate)
        .arg("-version")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    ok.then_some(candidate)
}

fn ffprobe_output(ffprobe: &Path, args: &[&str], file: &Path) -> String {
    let out = Command::new(ffprobe)
        .args(["-hide_banner", "-loglevel", "error"])
        .args(args)
        .arg(file)
        .output()
        .unwrap_or_else(|e| panic!("cannot run ffprobe on {}: {e}", file.display()));
    assert!(
        out.status.success(),
        "ffprobe failed on {}: {}",
        file.display(),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn temp_root(tag: &str) -> PathBuf {
    let dir = env::temp_dir().join(format!(
        "hikari-media-fixtures-{tag}-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

#[test]
fn pure_ebml_fixtures_are_bit_exact_and_match_goldens() {
    let root = temp_root("ebml");
    let run1 = generate_pure_ebml(&root.join("run1"));
    let run2 = generate_pure_ebml(&root.join("run2"));
    assert_eq!(run1, run2, "pure EBML fixtures differed across runs");
    for digest in &run1 {
        assert!(digest.len > 0, "{} is empty", digest.name);
        assert_eq!(
            digest.golden_line(),
            golden_line_1(&digest.name),
            "pure EBML fixture {} drifted from recorded golden line 1",
            digest.name
        );
    }
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn mpegts_subtitle_fixture_is_bit_exact_and_matches_golden() {
    let root = temp_root("mpegts");
    let run1 = generate_mpegts(&root.join("run1"));
    let run2 = generate_mpegts(&root.join("run2"));
    assert_eq!(run1, run2, "subs-ts.ts differed across runs");
    assert!(run1.len > 0);
    if env::var_os("HIKARI_UPDATE_FIXTURE_LINES").is_some_and(|v| v == "1") {
        update_golden_line_1(&run1);
    } else {
        assert_eq!(
            run1.golden_line(),
            golden_line_1(&run1.name),
            "subs-ts.ts drifted from recorded golden line 1"
        );
    }
    if let Some(ffprobe) = ffprobe_binary() {
        let ts_path = root.join("run1/subs-ts.ts");
        let streams = ffprobe_output(
            &ffprobe,
            &[
                "-show_entries",
                "stream=codec_name,time_base",
                "-of",
                "default=nw=1",
            ],
            &ts_path,
        );
        assert!(
            streams.contains("codec_name=dvb_teletext"),
            "unexpected subs-ts.ts streams:\n{streams}"
        );
        let packets = ffprobe_output(
            &ffprobe,
            &[
                "-show_entries",
                "packet=pts,size",
                "-of",
                "compact=p=0:nk=1",
            ],
            &ts_path,
        );
        let lines: Vec<&str> = packets
            .lines()
            .map(|line| line.trim_end_matches('|'))
            .collect();
        assert_eq!(
            lines,
            vec!["111111|46", "222222|46", "8100045|46"],
            "unexpected subs-ts.ts packets:\n{packets}"
        );
    }
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn committed_webm_fixtures_match_goldens() {
    let dir = webm_dir();
    let mut checked = 0;
    for entry in fs::read_dir(&dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display())) {
        let path = entry.expect("webm entry").path();
        let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
            continue;
        };
        if ext == "sh" {
            continue;
        }
        let name = path
            .file_name()
            .expect("file name")
            .to_string_lossy()
            .into_owned();
        let digest = FixtureDigest::from_file(&name, &path);
        assert_eq!(
            digest.golden_line(),
            golden_line_1(&name),
            "committed fixture {name} drifted from recorded golden line 1"
        );
        checked += 1;
    }
    assert_eq!(checked, 7, "expected all 7 committed WebM/audio fixtures");
}

#[test]
fn ffmpeg_cli_fixtures_are_bit_exact_across_runs() {
    let Some(ffmpeg) = ffmpeg_binary() else {
        assert!(
            env::var_os("HIKARI_REQUIRE_BITEXACT_FIXTURES").is_none(),
            "HIKARI_REQUIRE_BITEXACT_FIXTURES is set, but `ffmpeg` was not found on PATH"
        );
        eprintln!("ffmpeg bit-exact fixture check skipped: `ffmpeg` not found on PATH");
        return;
    };
    let root = temp_root("ffmpeg");
    let run1 = generate_ffmpeg_all(&ffmpeg, &root.join("run1"), &root.join("scratch1"));
    let run2 = generate_ffmpeg_all(&ffmpeg, &root.join("run2"), &root.join("scratch2"));
    assert_eq!(run1.len(), run2.len());
    for (a, b) in run1.iter().zip(run2.iter()) {
        assert!(a.len > 0, "{} is empty", a.name);
        assert_eq!(
            a,
            b,
            "fixture {} is not bit-exact: run1={} vs run2={}",
            a.name,
            a.golden_line(),
            b.golden_line()
        );
    }
    if let Some(ffprobe) = ffprobe_binary() {
        let dir = root.join("run1");
        let sar = ffprobe_output(
            &ffprobe,
            &[
                "-select_streams",
                "v:0",
                "-show_entries",
                "stream=sample_aspect_ratio",
                "-of",
                "default=nw=1",
            ],
            &dir.join("sar.mkv"),
        );
        assert!(sar.contains("sample_aspect_ratio=32:27"), "sar.mkv:\n{sar}");

        let yuv10 = ffprobe_output(
            &ffprobe,
            &[
                "-select_streams",
                "v:0",
                "-show_entries",
                "stream=pix_fmt",
                "-of",
                "default=nw=1",
            ],
            &dir.join("yuv10.mkv"),
        );
        assert!(yuv10.contains("pix_fmt=yuv420p10le"), "yuv10.mkv:\n{yuv10}");

        let hdr = ffprobe_output(
            &ffprobe,
            &[
                "-select_streams",
                "v:0",
                "-show_entries",
                "stream=color_space,color_primaries,color_transfer,color_range",
                "-of",
                "default=nw=1",
            ],
            &dir.join("colorhdr.mkv"),
        );
        assert!(
            hdr.contains("color_space=bt2020nc")
                && hdr.contains("color_primaries=bt2020")
                && hdr.contains("color_transfer=smpte2084")
                && hdr.contains("color_range=tv"),
            "colorhdr.mkv:\n{hdr}"
        );

        let tracks = ffprobe_output(
            &ffprobe,
            &[
                "-show_streams",
                "-show_chapters",
                "-show_entries",
                "stream=codec_type,codec_name:stream_tags=language,title:chapter_tags=title",
                "-of",
                "default=nw=1",
            ],
            &dir.join("tracks.mkv"),
        );
        assert!(
            tracks.contains("TAG:title=Main")
                && tracks.contains("TAG:title=Commentary")
                && tracks.contains("TAG:title=Opening")
                && tracks.contains("TAG:title=Second")
                && tracks.contains("codec_name=subrip"),
            "tracks.mkv:\n{tracks}"
        );

        let extract = ffprobe_output(
            &ffprobe,
            &[
                "-show_entries",
                "stream=codec_type,codec_name:stream_tags=filename,language,title",
                "-of",
                "default=nw=1",
            ],
            &dir.join("mkvextract.mkv"),
        );
        assert!(
            extract.contains("codec_name=ass")
                && extract.contains("codec_name=subrip")
                && extract.contains("TAG:filename=Extract Sans.ttf")
                && extract.contains("TAG:filename=fonts/Extract Serif.otf"),
            "mkvextract.mkv:\n{extract}"
        );

        for name in ["subs-mp4.mp4", "subs-mov.mov"] {
            let subs = ffprobe_output(
                &ffprobe,
                &["-show_entries", "stream=codec_name", "-of", "default=nw=1"],
                &dir.join(name),
            );
            assert!(subs.contains("codec_name=mov_text"), "{name}:\n{subs}");
        }
    }
    if env::var_os("HIKARI_UPDATE_FIXTURE_LINES").is_some_and(|v| v == "1") {
        for digest in &run1 {
            update_golden_line_1(digest);
        }
    }
    let _ = fs::remove_dir_all(&root);
}
