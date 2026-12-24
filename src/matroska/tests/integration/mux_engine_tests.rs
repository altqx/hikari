use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use hikari_matroska::mux::chapters::{
    ChapterEdition, chapters_every_interval, chapters_from_marked_lines, parse_chapters_ogm,
    parse_chapters_xml, shift_chapters, snap_chapters_to_frames, write_chapters_xml,
};
use hikari_matroska::mux::cli::{MuxCli, MuxCliTask};
use hikari_matroska::mux::identify::parse_mkvmerge_identify_json;
use hikari_matroska::mux::in_place::{InPlaceEdit, TrackChange, VideoChange};
use hikari_matroska::mux::presets::{NamePatterns, preset_from_plan};
use hikari_matroska::mux::queue::MuxJobState;
use hikari_matroska::mux::recipes::{
    AddedSubtitle, MuxInputs, MuxPreset, build_mkvmerge_options, build_plan_from_preset,
};
use hikari_matroska::mux::runner::{GuiMessage, parse_gui_line, run_mkvmerge};
use hikari_matroska::mux::{
    ChapterSourceChoice, ENABLED_FLAG_MIN_VERSION, LEGACY_FONT_TYPES_MIN_VERSION,
    MIN_MKVTOOLNIX_VERSION, MayReplace, MkvToolNixTools, MkvToolNixVersion, MuxAttachmentPlan,
    MuxError, MuxMismatch, MuxPlan, MuxSource, MuxTrackPlan, OutputTokens, TrackFlag,
    TrackMismatch, TrackType, TypedName, VideoHashCache, compute_mux_input_hash,
    deterministic_seed, expand_output_pattern, find_mkvtoolnix, font_mime_type, mkvmerge_version,
    parse_mkvmerge_version, read_source, verify_muxed_output,
};
use hikari_matroska::timecodes::Timecodes;

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(tag: &str) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("hikari-mux-{tag}-{}-{id}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Self { path }
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

const NEWEST: MkvToolNixVersion = MkvToolNixVersion::new(104, 0);

fn plan_with(
    preset: &MuxPreset,
    source_file: &Path,
    subtitles: &[AddedSubtitle<'_>],
    hss_chapters: Option<&Path>,
    output: impl Into<PathBuf>,
) -> MuxPlan {
    let source = parse_mkvmerge_identify_json(IDENTIFY_104_JSON.as_bytes()).unwrap();
    let inputs = MuxInputs {
        source_file,
        source: &source,
        subtitles,
        hss_chapters,
        tokens: &tokens(),
    };
    build_plan_from_preset(preset, inputs, output.into()).unwrap()
}

fn tokens() -> OutputTokens {
    OutputTokens {
        video: "ep04".to_owned(),
        hss: "ep04".to_owned(),
        episode: "04".to_owned(),
        title: "Show".to_owned(),
        lang: "en".to_owned(),
        height: "1080".to_owned(),
        crc32: None,
    }
}

fn has_pair(options: &[String], option: &str, value: &str) -> bool {
    options.windows(2).any(|pair| pair == [option, value])
}

const IDENTIFY_54_JSON: &str = r#"{
  "file_name": "ep01.mkv",
  "container": {
    "type": "Matroska",
    "properties": { "title": "Episode 1", "duration": 1440000000000 }
  },
  "tracks": [
    {
      "id": 0, "type": "video", "codec": "MPEG-4p10/AVC/H.264",
      "properties": { "pixel_dimensions": "1920x1080", "language": "und", "default_track": true, "enabled_track": true }
    },
    {
      "id": 1, "type": "audio", "codec": "AAC",
      "properties": { "track_name": "Japanese", "language": "jpn", "default_track": true, "enabled_track": true }
    }
  ],
  "attachments": [
    { "id": 1, "file_name": "OpenSans.ttf", "content_type": "application/x-truetype-font", "size": 4096, "properties": { "uid": 9991 } }
  ],
  "chapters": [ { "num_entries": 4 } ],
  "global_tags": []
}"#;

const IDENTIFY_104_JSON: &str = r#"{
  "file_name": "ep04.mkv",
  "container": {
    "type": "Matroska",
    "properties": { "title": "Show – 04", "duration": 1440000000000 }
  },
  "tracks": [
    {
      "id": 0, "type": "video", "codec": "HEVC/H.265/MPEG-H",
      "properties": { "pixel_dimensions": "1920x1080", "language": "und", "language_ietf": "und", "default_track": true, "enabled_track": true }
    },
    {
      "id": 1, "type": "audio", "codec": "FLAC",
      "properties": { "track_name": "Japanese", "language": "jpn", "language_ietf": "ja", "default_track": true, "enabled_track": true, "flag_original": true }
    },
    {
      "id": 2, "type": "subtitles", "codec": "SubStationAlpha",
      "properties": { "track_name": "Old Hikari", "language": "eng", "language_ietf": "en", "default_track": false, "codec_private_data": "5b53637269707420496e666f5d0a3b2048696b61726953756220536f757263653a20657030342e6873730a" }
    }
  ],
  "attachments": [
    { "id": 1, "file_name": "NotoSans.otf", "content_type": "font/otf", "size": 8192, "properties": { "uid": 4242 } }
  ],
  "chapters": [ { "num_entries": 6 } ],
  "global_tags": [ { "num_entries": 1 } ]
}"#;

#[test]
fn identify_parses_mkvtoolnix_54_and_104_schemas_and_versions() {
    let v54 = parse_mkvmerge_version("mkvmerge v54.0.0 ('Fopp') 64-bit\n").unwrap();
    assert!(v54 >= MIN_MKVTOOLNIX_VERSION);
    assert!(v54 < LEGACY_FONT_TYPES_MIN_VERSION);
    let v104 = parse_mkvmerge_version("mkvmerge v104.0 ('Test') 64-bit\n").unwrap();
    assert!(v104 >= LEGACY_FONT_TYPES_MIN_VERSION);
    assert!(parse_mkvmerge_version("mkvmerge v53.0 64-bit").unwrap() < MIN_MKVTOOLNIX_VERSION);

    let s54 = parse_mkvmerge_identify_json(IDENTIFY_54_JSON.as_bytes()).unwrap();
    assert!(s54.has_video());
    assert_eq!(s54.video_height(), Some(1080));
    assert_eq!(s54.tracks[1].effective_language(), "jpn");
    assert_eq!(s54.attachments[0].uid, Some(9991));

    let s104 = parse_mkvmerge_identify_json(IDENTIFY_104_JSON.as_bytes()).unwrap();
    assert_eq!(s104.tracks[1].effective_language(), "ja");
    assert_eq!(s104.tracks[1].flags.original, Some(true));
    assert!(s104.tracks[2].from_earlier_hikarisub_mux);
}

#[test]
fn chapters_xml_ogm_marked_lines_interval_and_frame_snapping_round_trip() {
    let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<Chapters>
  <EditionEntry>
    <EditionUID>100</EditionUID>
    <EditionFlagDefault>1</EditionFlagDefault>
    <EditionFlagHidden>0</EditionFlagHidden>
    <EditionFlagOrdered>1</EditionFlagOrdered>
    <EditionDisplay><EditionString>Main</EditionString><EditionLanguageIETF>en</EditionLanguageIETF></EditionDisplay>
    <ChapterAtom>
      <ChapterUID>1</ChapterUID>
      <ChapterTimeStart>00:00:00.000000000</ChapterTimeStart>
      <ChapterTimeEnd>00:01:30.000000000</ChapterTimeEnd>
      <ChapterFlagHidden>0</ChapterFlagHidden>
      <ChapterFlagEnabled>1</ChapterFlagEnabled>
      <ChapterDisplay>
        <ChapterString>Opening</ChapterString>
        <ChapLanguageIETF>en</ChapLanguageIETF>
        <ChapterLanguage>eng</ChapterLanguage>
      </ChapterDisplay>
      <ChapterAtom>
        <ChapterTimeStart>00:00:10.000000000</ChapterTimeStart>
        <ChapterDisplay>
          <ChapterString>Title &amp; Card&#x21;</ChapterString>
          <ChapLanguageIETF>ja</ChapLanguageIETF>
        </ChapterDisplay>
      </ChapterAtom>
    </ChapterAtom>
  </EditionEntry>
</Chapters>"#;

    let parsed = parse_chapters_xml(xml.as_bytes()).unwrap();
    assert_eq!(parsed.editions.len(), 1);
    assert!(parsed.editions[0].default);
    assert!(parsed.editions[0].ordered);
    assert_eq!(parsed.editions[0].atoms[0].children.len(), 1);
    assert_eq!(
        parsed.editions[0].atoms[0].children[0].displays[0].title,
        "Title & Card!"
    );
    let written = write_chapters_xml(&parsed, NEWEST).unwrap();
    let round_tripped = parse_chapters_xml(written.as_bytes()).unwrap();
    assert_eq!(round_tripped, parsed);
    assert_eq!(parsed.editions[0].displays[0].title, "Main");
    let for_54 = write_chapters_xml(&parsed, MIN_MKVTOOLNIX_VERSION).unwrap();
    assert!(!for_54.contains("EditionDisplay"));
    let mut with_empty_edition = parsed.clone();
    with_empty_edition.editions.push(ChapterEdition::default());
    let written = write_chapters_xml(&with_empty_edition, NEWEST).unwrap();
    assert_eq!(parse_chapters_xml(written.as_bytes()).unwrap(), parsed);

    let ogm = "CHAPTER01=00:00:00.000\nCHAPTER01NAME=Intro\nCHAPTER02=00:01:30.050\nCHAPTER02NAME=Part A\n";
    let mut from_ogm = parse_chapters_ogm(ogm, "en").unwrap();
    assert_eq!(from_ogm.editions[0].atoms.len(), 2);
    assert_eq!(from_ogm.editions[0].atoms[1].displays[0].title, "Part A");

    let tc = Timecodes::from_fps(24000.0 / 1001.0).unwrap();
    snap_chapters_to_frames(&mut from_ogm, &tc);
    assert_eq!(from_ogm.editions[0].atoms[0].start_ns, 0);
    assert_eq!(from_ogm.editions[0].atoms[1].start_ns, 90_048_000_000);

    shift_chapters(&mut from_ogm, 1000);
    assert_eq!(from_ogm.editions[0].atoms[0].start_ns, 1_000_000_000);

    let marked = chapters_from_marked_lines(
        &[
            (0, "chapter", "Prologue"),
            (90_000, "Chptr\u{3000}OP", "ignored text"),
            (120_000, "chapters", "not a chapter"),
        ],
        "en",
    );
    assert_eq!(marked.editions[0].atoms.len(), 2);
    assert_eq!(marked.editions[0].atoms[0].displays[0].title, "Prologue");
    assert_eq!(marked.editions[0].atoms[1].displays[0].title, "OP");

    let interval = chapters_every_interval(900_000, 300_000, "Chapter {n}", "en");
    assert_eq!(interval.editions[0].atoms.len(), 3);
    assert_eq!(interval.editions[0].atoms[2].displays[0].title, "Chapter 3");
}

#[test]
fn presets_tokens_options_safety_and_export_work() {
    let preset = r#"
output = "mux/{video}_{height}p_{crc32}.mkv"
title = "{title} – {episode}"
chapters = "hss"
legacy-font-types = false

[[rule]]
type = "audio"
language = "ja"
keep = true
name = "Japanese"
default = true

[[rule]]
type = "subtitles"
from = "source"
keep = false
"#;
    let preset: MuxPreset = toml::from_str(preset).unwrap();
    let tokens = tokens();
    let expanded = expand_output_pattern(preset.output.as_deref().unwrap(), &tokens).unwrap();
    assert_eq!(expanded, "mux/ep04_1080p_{crc32}.mkv");
    assert_eq!(
        expand_output_pattern("{resolution}.mkv", &tokens),
        Err(MuxError::UnknownNamePart {
            part: "resolution".to_owned()
        })
    );
    let typed = |typed| {
        let shown = "/raws {BD}/mux/ep04_{crc32}.mkv";
        TypedName { typed, shown }.output(&tokens)
    };
    assert_eq!(
        typed("/raws {BD}/mux/{title} {episode}_{crc32}.mkv").unwrap(),
        "/raws {BD}/mux/Show 04_{crc32}.mkv"
    );
    let unknown = |part: &str| {
        Err(MuxError::UnknownNamePart {
            part: part.to_owned(),
        })
    };
    assert_eq!(typed("/raws {BD}/{resolution}.mkv"), unknown("resolution"));
    assert_eq!(typed("/raws {BD}/{hss.mkv"), unknown("hss.mkv"));
    let climbing = OutputTokens {
        title: "../../a:b".to_owned(),
        episode: "..".to_owned(),
        ..tokens
    };
    assert_eq!(
        expand_output_pattern("mux/{episode}/{title}.mkv", &climbing).unwrap(),
        "mux/__/.._.._a_b.mkv"
    );

    let subtitle = AddedSubtitle {
        file: Path::new("ep04.ass"),
        name: Some("English"),
        language: Some("en"),
    };
    let mut plan = plan_with(&preset, Path::new("ep04.mkv"), &[subtitle], None, &expanded);
    assert_eq!(plan.title.as_deref(), Some("Show – 04"));
    assert!(!plan.tracks[2].keep);
    assert!(plan.tracks[3].keep);
    plan.deterministic_seed = Some(deterministic_seed("series-seed", "04"));
    assert_eq!(
        plan.deterministic_seed,
        Some(deterministic_seed("series-seed", "04"))
    );
    plan.attachments.push(MuxAttachmentPlan {
        path: PathBuf::from("fonts/OpenSans.ttf"),
        name: "OpenSans.ttf".to_owned(),
        mime_type: font_mime_type("OpenSans.ttf", false).to_owned(),
        description: Some("for subtitles".to_owned()),
        keep: true,
        is_font: true,
    });

    let opts = build_mkvmerge_options(&plan, NEWEST).unwrap();
    assert!(opts.contains(&"--deterministic".to_owned()));
    assert!(opts.contains(&"font/ttf".to_owned()));
    assert!(opts.contains(&"--track-order".to_owned()));

    let mut bad_hss = plan.clone();
    bad_hss.attachments[0].path = PathBuf::from("ep04.hss");
    assert_eq!(
        build_mkvmerge_options(&bad_hss, NEWEST),
        Err(MuxError::HssForbidden {
            file: PathBuf::from("ep04.hss")
        })
    );

    let mut bad_overwrite = plan.clone();
    bad_overwrite.output_path = PathBuf::from("ep04.mkv");
    assert_eq!(
        build_mkvmerge_options(&bad_overwrite, NEWEST),
        Err(MuxError::OutputReplacesInput)
    );
}

#[test]
fn verifier_queue_and_cli_work() {
    assert_eq!(
        parse_gui_line("#GUI#progress 42%"),
        GuiMessage::Progress(42)
    );
    assert_eq!(
        parse_gui_line("#GUI#warning minor gap"),
        GuiMessage::Warning("minor gap".to_owned())
    );

    let tmp = TempDir::new("runner");
    let src_mkv = tmp.path.join("src.mkv");
    fs::write(&src_mkv, b"fake-video").unwrap();
    let sub_ass = tmp.path.join("ep01.ass");
    fs::write(&sub_ass, b"[Script Info]\n").unwrap();

    #[cfg(unix)]
    let fake_merge = {
        use std::os::unix::fs::PermissionsExt;
        let merge = tmp.path.join("mkvmerge");
        let script = "#!/bin/sh\necho \"mkvmerge v104.0 ('Fake') 64-bit\"\n";
        fs::write(&merge, script).unwrap();
        fs::set_permissions(&merge, fs::Permissions::from_mode(0o755)).unwrap();
        merge
    };
    #[cfg(windows)]
    let fake_merge = {
        let merge = tmp.path.join("mkvmerge.cmd");
        let script = "@echo off\r\necho mkvmerge v104.0 ('Fake') 64-bit\r\n";
        fs::write(&merge, script).unwrap();
        merge
    };

    let tools = MkvToolNixTools {
        mkvmerge: fake_merge,
        mkvextract: tmp.path.join("mkvextract"),
        mkvpropedit: None,
        version: NEWEST,
        bundled: false,
    };
    assert_eq!(mkvmerge_version(&tools.mkvmerge).unwrap(), NEWEST);

    let src = parse_mkvmerge_identify_json(IDENTIFY_104_JSON.as_bytes()).unwrap();
    let subtitle = AddedSubtitle {
        file: &sub_ass,
        name: Some("English"),
        language: Some("en"),
    };
    let plan = plan_with(
        &MuxPreset::default(),
        &src_mkv,
        &[subtitle],
        None,
        tmp.path.join("out.mkv"),
    );

    let mut bad_actual = src.clone();
    bad_actual.tracks[2].from_earlier_hikarisub_mux = false;
    bad_actual.tracks[2].name = Some("English".to_owned());
    bad_actual.tracks[2].flags.default = Some(true);
    assert_eq!(verify_muxed_output(&plan, &bad_actual, None, None), []);
    bad_actual.tracks[1].codec = "AAC".to_owned();
    bad_actual.tracks[2].language_bcp47 = Some("und".to_owned());
    bad_actual.tracks[2].language_legacy = Some("und".to_owned());
    bad_actual.attachments.clear();
    assert_eq!(
        verify_muxed_output(&plan, &bad_actual, None, None),
        [
            MuxMismatch::Track {
                number: 2,
                what: TrackMismatch::Codec {
                    expected: "FLAC".to_owned(),
                    found: "AAC".to_owned(),
                },
            },
            MuxMismatch::Track {
                number: 3,
                what: TrackMismatch::Language {
                    expected: "en".to_owned(),
                    found: "und".to_owned(),
                },
            },
            MuxMismatch::AttachmentMissing {
                name: "NotoSans.otf".to_owned(),
            },
        ]
    );

    let mut cache = VideoHashCache::default();
    let mut hash = |plan: &MuxPlan| compute_mux_input_hash(plan, &mut cache, None).unwrap();
    let first = hash(&plan);
    let recompiled = tmp.path.join("another-run.ass");
    fs::copy(&sub_ass, &recompiled).unwrap();
    let mut again = plan.clone();
    again.tracks.last_mut().unwrap().source_file = recompiled.clone();
    again.output_path = tmp.path.join("moved/out.mkv");
    let nameless = again.tracks.iter_mut().filter(|track| track.name.is_none());
    nameless.for_each(|track| track.name = Some(String::new()));
    again.input_hash = Some(first.clone());
    assert_eq!(hash(&again), first);
    fs::write(&recompiled, b"[Script Info]\nTitle: Changed\n").unwrap();
    assert_ne!(hash(&again), first);
    let mut renamed = plan.clone();
    renamed.tracks[1].name = Some("Japanese 2.0".to_owned());
    assert_ne!(hash(&renamed), first);

    let parse = |line: &str| {
        let args: Vec<String> = line.split(' ').map(str::to_owned).collect();
        MuxCli::parse(&args)
    };
    let cli = parse("--changed season1 --jobs 3 --dry-run").unwrap();
    assert_eq!(cli.task, MuxCliTask::Changed(Some("season1".into())));
    assert!(cli.jobs == 3 && cli.dry_run && !cli.force);
    for refused in [
        "ep.hss other.hss",
        "--all -o a.mkv",
        "--export-recipe ep.hss --changed",
        "--export-recipe ep.hss --dry-run",
        "-r a.txt",
    ] {
        let why = parse(refused).unwrap_err();
        assert!(matches!(why, MuxError::BadArgument { .. }), "{refused}");
    }
    for bad_jobs in ["0", "5", "9", "two"] {
        let line = format!("ep.hss --jobs {bad_jobs}");
        assert_eq!(
            parse(&line).unwrap_err(),
            MuxError::BadJobs {
                value: bad_jobs.into(),
                max: 4,
            }
        );
    }
}

#[test]
fn options_hold_every_choice_and_only_what_the_version_knows() {
    let chapters = Path::new("chapters.xml");
    let from_hss = plan_with(
        &MuxPreset::default(),
        Path::new("ep04.mkv"),
        &[],
        Some(chapters),
        "out.mkv",
    );
    assert_eq!(from_hss.chapters_choice, ChapterSourceChoice::Hss);

    let mut plan = plan_with(
        &MuxPreset::default(),
        Path::new("ep04.mkv"),
        &[],
        None,
        "out.mkv",
    );
    assert_eq!(plan.chapters_choice, ChapterSourceChoice::Video);
    let mut signs = MuxTrackPlan::new("signs.ass", 0, TrackType::Subtitles, "SubStationAlpha");
    signs.stretch_by = Some("24/25".to_owned());
    signs.tags_file = Some(PathBuf::from("signs.xml"));
    signs.flags.enabled = Some(true);
    let mut unticked = signs.clone();
    unticked.source_file = PathBuf::from("unticked.ass");
    unticked.keep = false;
    plan.tracks.insert(0, signs);
    plan.tracks.insert(0, unticked);
    plan.tracks[2].properties = vec![
        ("color-range".to_owned(), "1".to_owned()),
        ("reduce-to-core".to_owned(), "yes".to_owned()),
    ];
    plan.source_attachments[0].keep = false;
    plan.additional_options = vec![
        "--title".to_owned(),
        "it's \"4\"  x".to_owned(),
        String::new(),
    ];

    let options = build_mkvmerge_options(&plan, NEWEST).unwrap();
    let video = options.iter().position(|o| o == "ep04.mkv").unwrap();
    let (before_video, from_video) = options.split_at(video);
    assert!(has_pair(&options, "--sync", "0:0,24/25"));
    assert!(has_pair(&options, "--tags", "0:signs.xml"));
    assert!(has_pair(&options, "--colour-range", "0:1"));
    assert!(has_pair(&options, "--reduce-to-core", "0"));
    assert!(has_pair(&options, "--track-order", "0:0,1:0,1:1"));
    assert!(before_video.contains(&"--no-attachments".to_owned()));
    let no_chapters = |options: &[String]| options.iter().filter(|o| *o == "--no-chapters").count();
    assert_eq!((no_chapters(before_video), no_chapters(from_video)), (1, 0));
    assert!(!options.contains(&"unticked.ass".to_owned()));

    let mut longer = plan.clone();
    longer.appended = vec!["ep04b.mkv".into(), "ep04c.mkv".into()];
    let after = MuxTrackPlan::new("after.ass", 0, TrackType::Subtitles, "SubStationAlpha");
    longer.tracks.push(after);
    let options = build_mkvmerge_options(&longer, NEWEST).unwrap();
    assert!(has_pair(&options, "--track-order", "0:0,1:0,1:1,4:0"));
    let last = ["--no-attachments", "+", "(", "ep04c.mkv", ")"];
    assert!(options.windows(last.len()).any(|part| part == last));
    longer.tracks[2].delay_ms = Some(500);
    let options = build_mkvmerge_options(&longer, NEWEST).unwrap();
    let delays = options
        .windows(2)
        .filter(|pair| *pair == ["--sync", "0:500"]);
    assert_eq!(delays.count(), 3);
    longer.tracks[2].stretch_by = Some("24/25".into());
    assert_eq!(
        build_mkvmerge_options(&longer, NEWEST),
        Err(MuxError::StretchWithAppended)
    );

    let for_54 = build_mkvmerge_options(&plan, MIN_MKVTOOLNIX_VERSION).unwrap();
    assert!(options.contains(&"--track-enabled-flag".to_owned()));
    assert!(!for_54.contains(&"--track-enabled-flag".to_owned()));
    plan.tracks[1].flags.enabled = Some(false);
    assert_eq!(
        build_mkvmerge_options(&plan, MIN_MKVTOOLNIX_VERSION),
        Err(MuxError::ToolTooOld {
            found: MIN_MKVTOOLNIX_VERSION,
            needed: ENABLED_FLAG_MIN_VERSION,
        })
    );

    let source = parse_mkvmerge_identify_json(IDENTIFY_104_JSON.as_bytes()).unwrap();
    let template = preset_from_plan(
        &plan,
        &source,
        &NamePatterns::default(),
        "out.mkv",
        &tokens(),
    );
    let reused = plan_with(&template, Path::new("ep05.mkv"), &[], None, "out.mkv");
    assert_eq!(reused.additional_options, plan.additional_options);
}

#[test]
fn a_preset_cannot_redirect_the_messages_of_mkvmerge() {
    let source = parse_mkvmerge_identify_json(IDENTIFY_104_JSON.as_bytes()).unwrap();
    let plan = |options: &str| {
        let preset = MuxPreset {
            options: options.to_owned(),
            ..MuxPreset::default()
        };
        let inputs = MuxInputs {
            source_file: Path::new("ep04.mkv"),
            source: &source,
            subtitles: &[],
            hss_chapters: None,
            tokens: &tokens(),
        };
        build_plan_from_preset(&preset, inputs, "out.mkv".into())
    };
    for redirecting in [
        "-r ep04.mkv",
        "--no-cues --redirect-output ep04.mkv",
        r#"--redirect-"output" ep04.mkv"#,
    ] {
        assert_eq!(plan(redirecting), Err(MuxError::MessagesRedirected));
    }
    assert_eq!(plan("--no-cues").unwrap().additional_options, ["--no-cues"]);
}

#[test]
fn a_saved_template_gives_the_next_episode_the_same_choices() {
    let source = parse_mkvmerge_identify_json(IDENTIFY_104_JSON.as_bytes()).unwrap();
    let script = |file| AddedSubtitle {
        file,
        name: None,
        language: None,
    };
    let first = [script(Path::new("ep04.ass"))];
    let mut plan = plan_with(
        &MuxPreset::default(),
        Path::new("ep04.mkv"),
        &first,
        None,
        "",
    );
    plan.title = Some("Show, ep04".to_owned());
    plan.tracks[0].language = Some("ja".to_owned());
    plan.tracks[1].keep = false;
    plan.tracks[3].name = Some("Napisy".to_owned());
    plan.tracks[3].language = Some("pl".to_owned());

    let names = NamePatterns::default();
    let template = preset_from_plan(&plan, &source, &names, "mux/ep04.mkv", &tokens());
    let saved = toml::to_string(&template).unwrap();
    let template: MuxPreset = toml::from_str(&saved).unwrap();
    assert_eq!(template.output.as_deref(), Some("mux/{video}.mkv"));
    let from_an_earlier_mux = &plan.tracks[2];
    assert!(!from_an_earlier_mux.keep);
    assert_eq!(template.rule.len(), 3);
    let next = OutputTokens {
        video: "ep05".to_owned(),
        ..tokens()
    };
    let inputs = MuxInputs {
        source_file: Path::new("ep05.mkv"),
        source: &source,
        subtitles: &[script(Path::new("ep05.ass"))],
        hss_chapters: None,
        tokens: &next,
    };
    let reused = build_plan_from_preset(&template, inputs, "ep05.mkv".into()).unwrap();
    assert_eq!(reused.title.as_deref(), Some("Show, ep05"));
    let choices = |plan: &MuxPlan| {
        let of = |t: &MuxTrackPlan| (t.keep, t.name.clone(), t.language.clone(), t.flags);
        plan.tracks.iter().map(of).collect::<Vec<_>>()
    };
    assert_eq!(choices(&reused), choices(&plan));
}

#[test]
fn chapter_xml_nesting_depth_is_bounded() {
    let build_nested = |depth: usize| {
        let mut xml = String::from("<Chapters><EditionEntry>");
        for _ in 0..depth {
            xml.push_str("<ChapterAtom><ChapterTimeStart>00:00:00.000000000</ChapterTimeStart>");
        }
        for _ in 0..depth {
            xml.push_str("</ChapterAtom>");
        }
        xml.push_str("</EditionEntry></Chapters>");
        xml
    };

    assert!(parse_chapters_xml(build_nested(64).as_bytes()).is_ok());
    let err = parse_chapters_xml(build_nested(65).as_bytes()).unwrap_err();
    assert!(matches!(err, MuxError::BadChapters { .. }));
}

#[cfg(windows)]
#[test]
fn an_output_that_is_an_input_in_another_case_is_refused() {
    let tmp = TempDir::new("case");
    let source = tmp.path.join("Episode.mkv");
    fs::write(&source, b"SOURCE").unwrap();
    let plan = plan_with(
        &MuxPreset::default(),
        &source,
        &[],
        None,
        tmp.path.join("EPISODE.MKV"),
    );
    let tools = MkvToolNixTools {
        mkvmerge: tmp.path.join("mkvmerge"),
        mkvextract: tmp.path.join("mkvextract"),
        mkvpropedit: None,
        version: NEWEST,
        bundled: false,
    };
    let refused = run_mkvmerge(
        &tools,
        &plan,
        &MayReplace::anything(),
        None,
        |_| {},
        |_| Ok(Vec::new()),
    )
    .unwrap_err();
    assert_eq!(refused, MuxError::OutputReplacesInput);
    assert_eq!(fs::read(&source).unwrap(), b"SOURCE");
}

#[test]
fn mkvpropedit_changes_a_video_as_asked_and_nothing_else_in_it() {
    let Ok(tools) = find_mkvtoolnix(None, None) else {
        return;
    };
    let tmp = TempDir::new("in-place");
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures");
    let video = tmp.path.join("ep04.mkv");
    fs::copy(fixtures.join("playback/h264-open-gop.mkv"), &video).unwrap();
    #[cfg(unix)]
    let video = {
        let link = tmp.path.join("link.mkv");
        std::os::unix::fs::symlink(&video, &link).unwrap();
        link
    };
    let files = || fs::read_dir(&tmp.path).unwrap().count();
    let chapters = tmp.path.join("chapters.xml");
    let xml = "<?xml version=\"1.0\"?>\n<Chapters><EditionEntry><ChapterAtom><ChapterTimeStart>00:00:00.500000000\
        </ChapterTimeStart><ChapterDisplay><ChapterString>Intro</ChapterString></ChapterDisplay>\
        </ChapterAtom></EditionEntry></Chapters>";
    fs::write(&chapters, xml).unwrap();
    let files_before = files();
    let never = AtomicBool::new(false);
    let edit = |source: &MuxSource, changes: &[VideoChange]| {
        let edit = InPlaceEdit {
            tools: &tools,
            video: &video,
            source,
            changes,
        };
        edit.run(|_| {}, &never)
    };
    let track = |what| VideoChange::Track {
        id: 0,
        number: 1,
        what,
    };
    let font = |name: &str| {
        VideoChange::AddAttachment(MuxAttachmentPlan {
            path: fixtures.join("attachments/HikariAttachedTest.ttf"),
            name: name.into(),
            mime_type: "font/ttf".into(),
            description: Some("@home".into()),
            keep: true,
            is_font: true,
        })
    };

    let first = read_source(&tools, &video, None).unwrap();
    let in_headers = [
        VideoChange::Title("Episode 4".into()),
        track(TrackChange::Name("Main = 1080p".into())),
        track(TrackChange::Language("pt-BR".into())),
        track(TrackChange::Flag(TrackFlag::Default, false)),
    ];
    let edited = edit(&first, &in_headers).unwrap();
    assert_eq!(edited.state(), MuxJobState::Done, "{edited:?}");
    let stale = edit(&first, &in_headers);
    assert!(matches!(stale, Err(MuxError::VideoChanged { .. })));

    let second = read_source(&tools, &video, None).unwrap();
    let added = [
        VideoChange::ReplaceChapters(chapters.clone()),
        font("@one.ttf"),
        font("two.ttf"),
    ];
    let edited = edit(&second, &added).unwrap();
    assert_eq!(edited.state(), MuxJobState::Done, "{edited:?}");
    let third = read_source(&tools, &video, None).unwrap();
    assert_eq!(third.title.as_deref(), Some("Episode 4"));
    assert_eq!(third.tracks[0].effective_language(), "pt-BR");
    assert_eq!(third.tracks[0].flags.default, Some(false));
    assert_eq!(third.chapter_count, 1);

    let removed = [
        VideoChange::Title(String::new()),
        VideoChange::RemoveChapters,
        VideoChange::RemoveAttachment {
            id: third.attachments[0].id,
            name: "@one.ttf".into(),
        },
    ];
    let edited = edit(&third, &removed).unwrap();
    assert_eq!(edited.state(), MuxJobState::Done, "{edited:?}");
    let fourth = read_source(&tools, &video, None).unwrap();
    assert_eq!((fourth.title.as_deref(), fourth.chapter_count), (None, 0));
    assert_eq!(fourth.tracks[0].name.as_deref(), Some("Main = 1080p"));
    let left: Vec<_> = fourth.attachments.iter().map(|a| &a.file_name).collect();
    assert_eq!(left, ["two.ttf"]);
    assert_eq!(files(), files_before);
}

#[test]
fn a_split_output_gets_every_part_or_none() {
    let Ok(tools) = find_mkvtoolnix(None, None) else {
        return;
    };
    let tmp = TempDir::new("split");
    let video = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/playback/h264-open-gop.mkv");
    let source = read_source(&tools, &video, None).unwrap();
    let output = tmp.path.join("ep [{crc32}].mkv");
    let inputs = MuxInputs {
        source_file: &video,
        source: &source,
        subtitles: &[],
        hss_chapters: None,
        tokens: &tokens(),
    };
    let mut plan = build_plan_from_preset(&MuxPreset::default(), inputs, output).unwrap();
    let mut names_of = |split: &str, name: &str| {
        plan.split = Some(split.to_owned());
        plan.output_path = tmp.path.join(split.split(':').next().unwrap()).join(name);
        let folder = plan.output_path.parent().unwrap();
        fs::create_dir_all(folder).unwrap();
        let made = run_mkvmerge(
            &tools,
            &plan,
            &MayReplace::default(),
            None,
            |_| {},
            |_| Ok(Vec::new()),
        )
        .unwrap();
        assert_ne!(made.state(), MuxJobState::Failed, "{made:?}");
        assert!(made.final_output.is_file());
        let names = fs::read_dir(folder).unwrap().flatten();
        let mut names: Vec<_> = names
            .map(|entry| entry.file_name().into_string().unwrap())
            .collect();
        names.sort();
        let again = run_mkvmerge(
            &tools,
            &plan,
            &MayReplace::default(),
            None,
            |_| {},
            |_| Ok(Vec::new()),
        );
        let is_refused = matches!(again, Err(MuxError::OutputExists { .. }));
        (names, plan.first_output(), is_refused)
    };
    let (names, first, is_refused) = names_of("frames:20", "ep.mkv");
    assert_eq!(names, ["ep-001.mkv", "ep-002.mkv"]);
    assert!(first.ends_with("ep-001.mkv") && is_refused);
    let one_part = "parts:00:00:00-00:00:00.5,+00:00:01-00:00:02";
    let (names, first, is_refused) = names_of(one_part, "ep.mkv");
    assert_eq!(names, ["ep.mkv"]);
    assert!(first.ends_with("ep.mkv") && is_refused);
    let (names, ..) = names_of("timestamps:00:00:01", "ep [{crc32}].mkv");
    let parts = names.iter().map(|name| name.rsplit_once("]-").unwrap());
    let (sums, mut numbers): (Vec<_>, Vec<_>) = parts.unzip();
    numbers.sort_unstable();
    assert_eq!(numbers, ["001.mkv", "002.mkv"]);
    assert_ne!(sums[0], sums[1]);
}
