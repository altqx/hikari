use hikari_ass::load_ass;
use hikari_subtitle::{Document, SharedLine};
use hikari_workspace::{
    AssociationAnswer, MediaKind, MissingMedia, TabMediaPaths, VIDEO_EXTENSIONS, association_load,
    association_offer, find_same_named_file, resolve_media_associations, saved_view,
};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static SEQ: AtomicU64 = AtomicU64::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "hikari-assoc-{tag}-{}-{stamp}-{seq}",
            std::process::id()
        ));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }

    fn touch(&self, name: &str) -> PathBuf {
        let path = self.0.join(name);
        std::fs::write(&path, b"x").unwrap();
        path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn parse(text: &str) -> Document<SharedLine> {
    Document::new(load_ass(text.as_bytes()).document)
}

#[test]
fn finds_every_video_extension() {
    let dir = TempDir::new("all-ext");
    let subs = dir.touch("ep.ass");
    for ext in VIDEO_EXTENSIONS {
        let video = dir.touch(&format!("ep.{ext}"));
        let found = find_same_named_file(&subs, true).unwrap_or_else(|| panic!("missing {ext}"));
        assert_eq!(found.file_name(), video.file_name());
        std::fs::remove_file(video).unwrap();
    }
}

#[test]
fn finds_the_video_beside_the_subtitles() {
    let dir = TempDir::new("beside");
    let subs = dir.touch("ep01.ass");
    assert_eq!(find_same_named_file(&subs, true), None);
    dir.touch("ep01.txt");
    assert_eq!(find_same_named_file(&subs, true), None);
    dir.touch("ep01.mkv");
    dir.touch("ep02.mkv");
    dir.touch("ep01.extra.mkv");
    std::fs::create_dir_all(dir.path().join("ep01.dir")).unwrap();
    let found = find_same_named_file(&subs, true).expect("video beside subs");
    let mut first = None;
    for entry in std::fs::read_dir(dir.path()).unwrap().flatten() {
        let name = entry.file_name();
        if first.is_none() && (name == "ep01.mkv" || name == "ep01.extra.mkv") {
            first = Some(name);
        }
    }
    assert_eq!(found.file_name(), first.as_deref());
}

#[test]
fn a_video_opens_the_hss_rather_than_the_ass_exported_from_it() {
    let dir = TempDir::new("source");
    let video = dir.touch("ep01.mkv");
    dir.touch("ep01.ass");
    dir.touch("ep01.signs.ass");
    dir.touch("ep01.srt");
    let source = dir.touch("ep01.hss");
    assert_eq!(find_same_named_file(&video, false), Some(source.clone()));
    assert_eq!(find_same_named_file(&source, true), Some(video));
}

#[test]
fn extensions_and_names_are_case_sensitive() {
    #[cfg(not(windows))]
    {
        let dir = TempDir::new("case");
        let subs = dir.touch("ep.ass");
        dir.touch("ep.MKV");
        assert_eq!(find_same_named_file(&subs, true), None);
        dir.touch("EP.mkv");
        assert_eq!(find_same_named_file(&subs, true), None);
        dir.touch(".hidden.mkv");
        dir.touch("ep.m2ts");
        assert_eq!(
            find_same_named_file(&subs, true)
                .unwrap()
                .file_name()
                .unwrap(),
            "ep.m2ts"
        );
    }
}

#[test]
fn lists_what_the_tab_does_not_have() {
    let doc =
        parse("[Script Info]\nVideo File: ep1.mkv\nAudio File: ep1.mkv\nKeyframes File: kf.txt\n");
    let files: BTreeSet<&str> = ["/subs/ep1.mkv", "/subs/kf.txt"].into_iter().collect();
    let a = resolve_media_associations(&doc, "/subs/ep1.ass", |p| files.contains(p), false);
    let offer = association_offer(&a, "", &TabMediaPaths::default());
    assert_eq!(offer.video, "/subs/ep1.mkv");
    assert_eq!(offer.audio, "/subs/ep1.mkv");
    assert!(offer.audio_is_video);
    assert_eq!(offer.keyframes, "/subs/kf.txt");
    assert!(offer.associated());

    let load = association_load(&offer, AssociationAnswer::LoadAssociated);
    assert_eq!(load.video, "/subs/ep1.mkv");
    assert!(load.video_audio);
    assert_eq!(load.audio, "");
    assert_eq!(load.keyframes, "/subs/kf.txt");

    let offer2 = association_offer(
        &a,
        "",
        &TabMediaPaths {
            video: "/subs/ep1.mkv".to_owned(),
            audio: String::new(),
            keyframes: "/subs/kf.txt".to_owned(),
            timecodes: String::new(),
        },
    );
    assert_eq!(offer2.video, "");
    assert_eq!(offer2.keyframes, "");
    assert!(offer2.associated());
    let load2 = association_load(&offer2, AssociationAnswer::LoadAssociated);
    assert_eq!(load2.video, "");
    assert_eq!(load2.audio, "");

    let declined = association_load(&offer, AssociationAnswer::No);
    assert_eq!(declined.video, "");
    assert_eq!(declined.keyframes, "");
}

#[test]
fn the_timecodes_file_loads_after_the_video() {
    let doc = parse(
        "[Script Info]\nVideo File: ep1.mkv\n\n[Aegisub Project Garbage]\nTimecodes File: tc/ep1.txt\n",
    );
    let files: BTreeSet<&str> = ["/subs/ep1.mkv", "/subs/tc/ep1.txt"].into_iter().collect();
    let exists = |p: &str| files.contains(p);
    let a = resolve_media_associations(&doc, "/subs/ep1.ass", exists, false);
    assert_eq!(a.timecodes.as_ref().unwrap().authored, "tc/ep1.txt");
    let offer = association_offer(&a, "", &TabMediaPaths::default());
    assert_eq!(offer.timecodes, "/subs/tc/ep1.txt");
    let load = association_load(&offer, AssociationAnswer::LoadAssociated);
    assert_eq!(load.video, "/subs/ep1.mkv");
    assert_eq!(load.timecodes, "/subs/tc/ep1.txt");
    assert!(load.loads_anything());

    let same = association_offer(
        &a,
        "",
        &TabMediaPaths {
            video: "/subs/ep1.mkv".to_owned(),
            audio: String::new(),
            keyframes: String::new(),
            timecodes: "/subs/tc/ep1.txt".to_owned(),
        },
    );
    assert!(!same.asks());

    let tc_only = association_offer(
        &resolve_media_associations(
            &parse("[Script Info]\nTimecodes File: tc/ep1.txt\n"),
            "/subs/b.ass",
            exists,
            false,
        ),
        "",
        &TabMediaPaths::default(),
    );
    assert!(tc_only.associated());
    assert_eq!(
        association_load(&tc_only, AssociationAnswer::LoadAssociated).timecodes,
        "/subs/tc/ep1.txt"
    );
    assert_eq!(
        association_load(
            &association_offer(&a, "/subs/ep1.mkv", &TabMediaPaths::default()),
            AssociationAnswer::LoadFromDirectory
        )
        .timecodes,
        ""
    );

    let missing =
        resolve_media_associations(&doc, "/subs/ep1.ass", |p| p == "/subs/ep1.mkv", false);
    assert!(missing.timecodes.as_ref().unwrap().resolved.is_none());
    let m_offer = association_offer(&missing, "", &TabMediaPaths::default());
    assert_eq!(m_offer.timecodes, "");
    assert_eq!(
        m_offer.missing,
        vec![MissingMedia {
            kind: MediaKind::Timecodes,
            path: "tc/ep1.txt".to_owned(),
        }]
    );
}

#[test]
fn a_missing_videos_own_audio_and_dummy_audio_are_not_reported_twice() {
    let same = parse("[Script Info]\nVideo File: ep1.mkv\nAudio File: ep1.mkv\n");
    let a = resolve_media_associations(&same, "/subs/ep1.ass", |_| false, false);
    assert_eq!(
        association_offer(&a, "", &TabMediaPaths::default()).missing,
        vec![MissingMedia {
            kind: MediaKind::Video,
            path: "ep1.mkv".to_owned(),
        }]
    );

    let dummy =
        parse("[Script Info]\nAudio File: dummy-audio:silence?sr=44100&bd=16&ch=1&ln=396900000\n");
    let b = resolve_media_associations(&dummy, "/subs/ep1.ass", |_| false, false);
    assert!(
        association_offer(&b, "", &TabMediaPaths::default())
            .missing
            .is_empty()
    );
}

#[test]
fn fixtures() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/associations");
    let windows = cfg!(windows);
    let exists = |p: &str| Path::new(p).is_file();

    let ep01_path = dir.join("ep01.ass");
    let ep01 = Document::new(load_ass(&std::fs::read(&ep01_path).unwrap()).document);
    let a = resolve_media_associations(&ep01, &ep01_path.to_string_lossy(), exists, windows);
    let dir_video = find_same_named_file(&ep01_path, true)
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    let offer = association_offer(&a, &dir_video, &TabMediaPaths::default());
    assert_eq!(Path::new(&offer.video).file_name().unwrap(), "ep01.mkv");
    assert_eq!(Path::new(&offer.audio).file_name().unwrap(), "ep01.flac");
    assert_eq!(
        Path::new(&offer.keyframes).file_name().unwrap(),
        "ep01_keyframes.txt"
    );
    assert_eq!(
        Path::new(&offer.directory_video).file_name().unwrap(),
        "ep01.mkv"
    );

    let ep02_path = dir.join("ep02.ass");
    let ep02 = Document::new(load_ass(&std::fs::read(&ep02_path).unwrap()).document);
    let b = resolve_media_associations(&ep02, &ep02_path.to_string_lossy(), exists, windows);
    assert!(b.video.as_ref().unwrap().resolved.is_none());
    assert!(b.audio.as_ref().unwrap().resolved.is_none());
    let dir_video2 = find_same_named_file(&ep02_path, true)
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    let offer2 = association_offer(&b, &dir_video2, &TabMediaPaths::default());
    assert!(!offer2.associated());
    assert_eq!(
        Path::new(&offer2.directory_video).file_name().unwrap(),
        "ep02.mp4"
    );
}

#[test]
fn media_on_a_windows_share_is_not_looked_for_beside_the_subtitles() {
    for share in ["//nas/share/ep01.mkv", r"\\nas\share\ep01.mkv"] {
        let doc = parse(&format!(
            "[Aegisub Project Garbage]\nVideo File: {share}\nAudio File: ep01.flac\n"
        ));
        let on_disk = |path: &str| path == share || path == r"C:\subs\ep01.flac";
        let found = resolve_media_associations(&doc, r"C:\subs\ep01.ass", on_disk, true);
        assert_eq!(found.video.unwrap().resolved.as_deref(), Some(share));
        assert!(found.audio.unwrap().resolved.is_some());
    }
}

#[test]
fn project_garbage_wins_over_script_info_and_restores_the_view() {
    let doc = parse(concat!(
        "[Script Info]\nScriptType: v4.00+\nVideo File: old.mkv\n\n",
        "[Aegisub Project Garbage]\nVideo File: D:\\Videos\\clip.mkv\nActive Line: 4\n",
        "Scroll Position: 12\nVideo Position: 99\nVideo AR Mode: 2\n",
    ));
    let view = saved_view(&doc);
    assert_eq!(view.active_line, Some(4));
    assert_eq!(view.scroll_position, Some(12));
    assert_eq!(view.video_position, Some(99));
    assert_eq!(view.aspect, Some(16.0 / 9.0));

    let clip = r"D:\Videos\clip.mkv";
    let found = resolve_media_associations(&doc, r"C:\Subs\a.ass", |path| path == clip, true);
    assert_eq!(found.video.unwrap().resolved.as_deref(), Some(clip));
}

#[test]
fn saved_view_reads_non_negative_audio_track() {
    let cases = [
        ("[Aegisub Project Garbage]\nAudio Track: 2\n", Some(2)),
        ("[Aegisub Project Garbage]\nAudio Track: 0\n", Some(0)),
        ("[Script Info]\nAudio Track: 3\n", Some(3)),
        (
            "[Script Info]\nAudio Track: 1\n\n[Aegisub Project Garbage]\nAudio Track: 4\n",
            Some(4),
        ),
        ("[Aegisub Project Garbage]\nAudio Track: -1\n", None),
        ("[Aegisub Project Garbage]\nAudio Track: \n", None),
        ("[Aegisub Project Garbage]\nAudio Track: invalid\n", None),
        ("[Aegisub Project Garbage]\nVideo File: ep1.mkv\n", None),
    ];
    for (text, expected) in cases {
        assert_eq!(saved_view(&parse(text)).audio_track, expected, "{text}");
    }
}
