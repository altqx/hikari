use hikari_ass::load_ass;
use hikari_subtitle::{Document, SharedLine};
use hikari_workspace::{
    AssociationAnswer, MediaKind, MissingMedia, TabMediaPaths, VIDEO_EXTENSIONS, association_load,
    association_offer, find_same_named_file, resolve_media_associations,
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

// parity: SameNamedFile.FindsEveryVideoExtension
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

// parity: SameNamedFile.FindsTheVideoBesideTheSubtitles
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

// parity: SameNamedFile.FindsAWebmBesideTheSubtitles
#[test]
fn finds_a_webm_beside_the_subtitles() {
    let dir = TempDir::new("webm");
    let subs = dir.touch("clip.ass");
    dir.touch("clip.webm");
    let found = find_same_named_file(&subs, true).expect("webm");
    assert_eq!(found.file_name().unwrap(), "clip.webm");
}

// parity: SameNamedFile.AY4mBesideTheSubtitlesIsItsVideo
#[test]
fn a_y4m_beside_the_subtitles_is_its_video() {
    let dir = TempDir::new("y4m");
    let subs = dir.touch("ep.ass");
    dir.touch("ep.y4m");
    let found = find_same_named_file(&subs, true).expect("y4m");
    assert_eq!(found.file_name().unwrap(), "ep.y4m");
}

// parity: SameNamedFile.FindsTheSubtitlesBesideAVideo
#[test]
fn finds_the_subtitles_beside_a_video() {
    let dir = TempDir::new("subs");
    let video = dir.touch("movie.mkv");
    dir.touch("movie.srt");
    let found = find_same_named_file(&video, false).expect("subs");
    assert_eq!(found.file_name().unwrap(), "movie.srt");
}

// parity: SameNamedFile.ExtensionsAndNamesAreCaseSensitive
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

// parity: AssociationOffer.ListsWhatTheTabDoesNotHave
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

// parity: AssociationOffer.TheAudioFileAssociationOpensItsOwnAudio
#[test]
fn the_audio_file_association_opens_its_own_audio() {
    let doc = parse("[Script Info]\nVideo File: ep1.mkv\nAudio File: audio/ep1.flac\n");
    let files: BTreeSet<&str> = ["/subs/ep1.mkv", "/subs/audio/ep1.flac"]
        .into_iter()
        .collect();
    let a = resolve_media_associations(&doc, "/subs/ep1.ass", |p| files.contains(p), false);
    let offer = association_offer(&a, "", &TabMediaPaths::default());
    assert!(!offer.audio_is_video);
    let load = association_load(&offer, AssociationAnswer::LoadAssociated);
    assert_eq!(load.video, "/subs/ep1.mkv");
    assert!(!load.video_audio);
    assert_eq!(load.audio, "/subs/audio/ep1.flac");

    let audio_only = parse("[Script Info]\nAudio File: audio/ep1.flac\n");
    let b = resolve_media_associations(&audio_only, "/subs/x.ass", |p| files.contains(p), false);
    let l = association_load(
        &association_offer(&b, "", &TabMediaPaths::default()),
        AssociationAnswer::LoadAssociated,
    );
    assert_eq!(l.video, "");
    assert_eq!(l.audio, "/subs/audio/ep1.flac");

    let dummy =
        parse("[Script Info]\nAudio File: dummy-audio:silence?sr=44100&bd=16&ch=1&ln=396900000\n");
    let c = resolve_media_associations(&dummy, "/subs/x.ass", |_| false, false);
    let o = association_offer(&c, "", &TabMediaPaths::default());
    assert_eq!(
        o.audio,
        "dummy-audio:silence?sr=44100&bd=16&ch=1&ln=396900000"
    );
    assert_eq!(
        association_load(&o, AssociationAnswer::LoadAssociated).audio,
        o.audio
    );
}

// parity: AssociationOffer.TheTimecodesFileLoadsAfterTheVideo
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

// parity: AssociationOffer.ReportsLinkedFilesThatAreMissing
#[test]
fn reports_linked_files_that_are_missing() {
    let doc = parse(
        "[Script Info]\nVideo File: ep1.mkv\nAudio File: audio/ep1.flac\nKeyframes File: kf.txt\n",
    );
    let files: BTreeSet<&str> = ["/subs/kf.txt"].into_iter().collect();
    let a = resolve_media_associations(&doc, "/subs/ep1.ass", |p| files.contains(p), false);
    let offer = association_offer(&a, "", &TabMediaPaths::default());
    assert_eq!(offer.keyframes, "/subs/kf.txt");
    assert_eq!(
        offer.missing,
        vec![
            MissingMedia {
                kind: MediaKind::Video,
                path: "ep1.mkv".to_owned(),
            },
            MissingMedia {
                kind: MediaKind::Audio,
                path: "audio/ep1.flac".to_owned(),
            },
        ]
    );
    assert!(offer.loads());
    assert_eq!(
        association_load(&offer, AssociationAnswer::LoadAssociated).keyframes,
        "/subs/kf.txt"
    );

    let none = association_offer(
        &resolve_media_associations(&doc, "/subs/ep1.ass", |_| false, false),
        "",
        &TabMediaPaths::default(),
    );
    assert!(!none.loads());
    assert!(none.asks());
    assert_eq!(none.missing.len(), 3);

    let open = association_offer(
        &resolve_media_associations(&doc, "/subs/ep1.ass", |_| false, false),
        "",
        &TabMediaPaths {
            video: "/v/other.mkv".to_owned(),
            ..TabMediaPaths::default()
        },
    );
    assert_eq!(
        open.missing,
        vec![
            MissingMedia {
                kind: MediaKind::Audio,
                path: "audio/ep1.flac".to_owned(),
            },
            MissingMedia {
                kind: MediaKind::Keyframes,
                path: "kf.txt".to_owned(),
            },
        ]
    );

    let with_tc = parse(
        "[Script Info]\nVideo File: ep1.mkv\nAudio File: audio/ep1.flac\nKeyframes File: kf.txt\n\n\
         [Aegisub Project Garbage]\nTimecodes File: tc/ep1.txt\n",
    );
    let gone = resolve_media_associations(&with_tc, "/subs/ep1.ass", |_| false, false);
    assert_eq!(
        association_offer(&gone, "", &TabMediaPaths::default())
            .missing
            .len(),
        4
    );
    assert_eq!(
        association_offer(
            &gone,
            "",
            &TabMediaPaths {
                timecodes: "/v/other.txt".to_owned(),
                ..TabMediaPaths::default()
            }
        )
        .missing
        .len(),
        3
    );

    let tc_only = association_offer(
        &resolve_media_associations(
            &parse("[Script Info]\nTimecodes File: tc/ep1.txt\n"),
            "/subs/b.ass",
            |_| false,
            false,
        ),
        "",
        &TabMediaPaths::default(),
    );
    assert!(!tc_only.loads());
    assert!(tc_only.asks());
    assert_eq!(
        tc_only.missing,
        vec![MissingMedia {
            kind: MediaKind::Timecodes,
            path: "tc/ep1.txt".to_owned(),
        }]
    );
}

// parity: AssociationOffer.AMissingVideosOwnAudioAndDummyAudioAreNotReportedTwice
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

// parity: AssociationOffer.TheFoldersVideo
#[test]
fn the_folders_video() {
    let doc = parse("[Script Info]\nAudio File: ep1.wav\n");
    let files: BTreeSet<&str> = ["/subs/ep1.wav"].into_iter().collect();
    let a = resolve_media_associations(&doc, "/subs/ep1.ass", |p| files.contains(p), false);
    let offer = association_offer(&a, "/subs/ep1.mkv", &TabMediaPaths::default());
    assert!(offer.associated());
    assert_eq!(offer.directory_video, "/subs/ep1.mkv");

    let load = association_load(&offer, AssociationAnswer::LoadAssociated);
    assert_eq!(load.video, "/subs/ep1.mkv");
    assert_eq!(load.audio, "/subs/ep1.wav");
    assert!(!load.video_audio);

    let from_dir = association_load(&offer, AssociationAnswer::LoadFromDirectory);
    assert_eq!(from_dir.video, "/subs/ep1.mkv");
    assert!(from_dir.video_audio);
    assert_eq!(from_dir.audio, "");

    let none = association_offer(
        &a,
        "/subs/ep1.mkv",
        &TabMediaPaths {
            video: "/subs/ep1.mkv".to_owned(),
            ..TabMediaPaths::default()
        },
    );
    assert!(!none.asks());
    assert_eq!(
        association_load(&none, AssociationAnswer::LoadAssociated).audio,
        ""
    );
    assert!(
        !association_offer(
            &resolve_media_associations(&parse("[Script Info]\n"), "/subs/b.ass", |_| false, false),
            "",
            &TabMediaPaths::default()
        )
        .asks()
    );
}

// parity: AssociationOffer.Fixtures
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
