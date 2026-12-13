use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use hikari_matroska::mux::chapters::{
    chapters_every_interval, chapters_from_marked_lines, parse_chapters_ogm, parse_chapters_xml,
    shift_chapters, snap_chapters_to_frames, write_chapters_xml,
};
use hikari_matroska::mux::identify::parse_mkvmerge_identify_json;
use hikari_matroska::mux::recipes::{
    build_mkvmerge_options, build_plan_from_preset, export_recipe_bundle, import_mtxcfg,
    parse_mux_preset_toml, preset_from_plan,
};
use hikari_matroska::mux::runner::{
    AttachmentEdit, GuiMessage, InPlaceTrackEdit, MuxCliCommand, MuxJobState, MuxQueue,
    VideoHashCache, build_attachment_propedit_args, build_header_propedit_args,
    check_mkvmerge_version, compute_mux_input_hash, edit_attachments_in_place, parse_gui_line,
    parse_mux_cli_args, run_mkvmerge, verify_muxed_output,
};
use hikari_matroska::mux::{
    ChapterSourceChoice, LEGACY_FONT_TYPES_MIN_VERSION, MIN_MKVTOOLNIX_VERSION, MkvToolNixTools,
    MuxAttachmentPlan, MuxProblem, OutputTokens, TrackFlags, deterministic_seed,
    expand_output_pattern, font_mime_type, parse_mkvmerge_version,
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
      "properties": { "track_name": "Old Hikari", "language": "eng", "language_ietf": "en", "default_track": false, "codec_private_data": "HikariSub Source: ep04.hss" }
    }
  ],
  "attachments": [
    { "id": 1, "file_name": "NotoSans.otf", "content_type": "font/otf", "size": 8192, "properties": { "uid": 4242 } }
  ],
  "chapters": [ { "num_entries": 6 } ],
  "global_tags": [ { "HIKARISUB_MUX_INPUT": "deadbeef" } ]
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
    assert_eq!(s104.hikarisub_mux_input_hash.as_deref(), Some("deadbeef"));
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
          <ChapterString>Title Card</ChapterString>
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
    let written = write_chapters_xml(&parsed).unwrap();
    let round_tripped = parse_chapters_xml(written.as_bytes()).unwrap();
    assert_eq!(round_tripped, parsed);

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
            (90_000, "chptr OP", "ignored text"),
            (120_000, "karaoke", "not a chapter"),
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
fn presets_tokens_options_safety_and_mtxcfg_import_work() {
    let toml_cfg = r#"
[mux]
output = "mux/{video}_{height}p_{crc32}.mkv"
title = "{title} – {episode}"
chapters = "hss"
legacy-font-types = false

[[mux.rule]]
type = "audio"
language = "ja"
keep = true
name = "Japanese"
default = true

[[mux.rule]]
type = "subtitles"
from = "source"
keep = false
"#;
    let cfg = parse_mux_preset_toml(toml_cfg).unwrap();
    let src = parse_mkvmerge_identify_json(IDENTIFY_104_JSON.as_bytes()).unwrap();
    let tokens = OutputTokens {
        video: "ep04".to_owned(),
        hss: "ep04".to_owned(),
        episode: "04".to_owned(),
        title: "Show".to_owned(),
        lang: "en".to_owned(),
        height: "1080".to_owned(),
        crc32: None,
    };
    let expanded =
        expand_output_pattern(cfg.default_preset.output.as_deref().unwrap(), &tokens).unwrap();
    assert_eq!(expanded, "mux/ep04_1080p_{crc32}.mkv");
    assert_eq!(
        expand_output_pattern("{resolution}.mkv", &tokens)
            .unwrap_err()
            .problem,
        MuxProblem::UnknownNameToken
    );

    let mut plan = build_plan_from_preset(
        &cfg.default_preset,
        Path::new("ep04.mkv"),
        &src,
        &[(Path::new("ep04.ass"), Some("English"), Some("en"))],
        PathBuf::from(&expanded),
    )
    .unwrap();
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

    let opts = build_mkvmerge_options(&plan).unwrap();
    assert!(opts.contains(&"--deterministic".to_owned()));
    assert!(opts.contains(&"font/ttf".to_owned()));
    assert!(opts.contains(&"--track-order".to_owned()));

    let saved = preset_from_plan(&plan, Some("mux/{video}.mkv".to_owned()));
    assert_eq!(saved.rule.len(), 4);

    let bundle = export_recipe_bundle(&plan, "mkvmerge").unwrap();
    assert!(bundle.mux_hss.contains("[mux]"));
    assert!(bundle.options_json.contains("--deterministic"));
    assert!(bundle.command_txt.contains("mkvmerge"));

    let mut bad_hss = plan.clone();
    bad_hss.attachments[0].path = PathBuf::from("ep04.hss");
    assert_eq!(
        build_mkvmerge_options(&bad_hss).unwrap_err().problem,
        MuxProblem::HssForbidden
    );

    let mut bad_overwrite = plan.clone();
    bad_overwrite.output_path = PathBuf::from("ep04.mkv");
    assert_eq!(
        build_mkvmerge_options(&bad_overwrite).unwrap_err().problem,
        MuxProblem::OutputReplacesInput
    );

    let mtxcfg_json = r#"{
      "version": 3,
      "type": "MuxConfig",
      "global": {
        "title": "My Episode",
        "destination": "out/ep04.mkv",
        "chapterGenerationMode": "interval",
        "chapterGenerationInterval": "5m"
      },
      "input": {
        "files": [
          { "fileName": "bluray.mpls", "isPlaylist": true, "tracks": [] },
          {
            "fileName": "ep04.mkv",
            "tracks": [
              { "id": 0, "type": "video", "codec": "HEVC", "muxThis": true, "language": "und", "defaultTrackFlag": true, "defaultTrackFlagWasSet": true }
            ]
          }
        ],
        "attachments": [
          { "fileName": "font.otf", "name": "font.otf", "MIMEType": "font/otf" }
        ]
      }
    }"#;
    let imported = import_mtxcfg(mtxcfg_json.as_bytes()).unwrap();
    assert_eq!(imported.version, 3);
    assert_eq!(imported.plan.title.as_deref(), Some("My Episode"));
    assert_eq!(imported.plan.tracks.len(), 1);
    assert_eq!(imported.plan.attachments.len(), 1);
    assert!(
        imported
            .not_imported
            .iter()
            .any(|m| m.contains("Playlists aren't supported"))
    );

    let mtxcfg_v4 = r#"{"version": 4, "type": "MuxConfig"}"#;
    assert_eq!(
        import_mtxcfg(mtxcfg_v4.as_bytes()).unwrap_err().problem,
        MuxProblem::UnsupportedMtxcfgVersion
    );

    let mtxcfg_ini = "[General]\nversion=2\n[global]\ntitle=Legacy Title\ndestination=out.mkv\n";
    let imported_ini = import_mtxcfg(mtxcfg_ini.as_bytes()).unwrap();
    assert_eq!(imported_ini.version, 2);
    assert_eq!(imported_ini.plan.title.as_deref(), Some("Legacy Title"));
}

#[test]
fn fake_mkvmerge_runner_verifier_propedit_queue_and_cli_work() {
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
    let (fake_merge, fake_propedit) = {
        use std::os::unix::fs::PermissionsExt;
        let merge = tmp.path.join("mkvmerge");
        let script = r##"#!/bin/sh
if [ "$1" = "--version" ]; then
  echo "mkvmerge v104.0 ('Fake') 64-bit"
  exit 0
fi
opts="${2#@}"
out=$(python3 -c 'import json,sys; a=json.load(open(sys.argv[1])); print(a[a.index("--output")+1])' "$opts")
echo "#GUI#progress 50%"
echo "#GUI#warning sample warning"
echo "#GUI#progress 100%"
printf "MUXED-DATA" > "$out"
exit 1
"##;
        fs::write(&merge, script).unwrap();
        let mut p = fs::metadata(&merge).unwrap().permissions();
        p.set_mode(0o755);
        fs::set_permissions(&merge, p).unwrap();

        let prop = tmp.path.join("mkvpropedit");
        fs::write(&prop, "#!/bin/sh\nexit 0\n").unwrap();
        let mut p2 = fs::metadata(&prop).unwrap().permissions();
        p2.set_mode(0o755);
        fs::set_permissions(&prop, p2).unwrap();
        (merge, prop)
    };
    #[cfg(windows)]
    let (fake_merge, fake_propedit) = {
        let merge = tmp.path.join("mkvmerge.cmd");
        let script = "@echo off\r\nif \"%~1\"==\"--version\" goto version\r\necho #GUI#progress 100%%\r\necho #GUI#warning sample warning\r\nexit /b 1\r\n:version\r\necho mkvmerge v104.0 ('Fake') 64-bit\r\nexit /b 0\r\n";
        fs::write(&merge, script).unwrap();
        let prop = tmp.path.join("mkvpropedit.cmd");
        fs::write(&prop, "@echo off\r\nexit /b 0\r\n").unwrap();
        (merge, prop)
    };

    let tools = MkvToolNixTools {
        mkvmerge: fake_merge,
        mkvextract: tmp.path.join("mkvextract"),
        mkvpropedit: fake_propedit,
        version: None,
        bundled: false,
    };
    assert!(check_mkvmerge_version(&tools).unwrap() >= MIN_MKVTOOLNIX_VERSION);

    let src = parse_mkvmerge_identify_json(IDENTIFY_104_JSON.as_bytes()).unwrap();
    let cfg = parse_mux_preset_toml("[mux]\n").unwrap();
    let out_pattern = tmp.path.join("out_{crc32}.mkv");
    let mut plan = build_plan_from_preset(
        &cfg.default_preset,
        &src_mkv,
        &src,
        &[(sub_ass.as_path(), Some("English"), Some("en"))],
        out_pattern,
    )
    .unwrap();
    plan.chapters_choice = ChapterSourceChoice::Video;

    let mut seen_progress = Vec::new();
    let outcome = run_mkvmerge(
        &tools,
        &plan,
        true,
        Some(Arc::new(AtomicBool::new(false))),
        |msg| {
            if let GuiMessage::Progress(p) = msg {
                seen_progress.push(*p);
            }
        },
    )
    .unwrap();
    assert_eq!(outcome.exit_code, 1);
    assert_eq!(outcome.warnings, vec!["sample warning"]);
    assert!(seen_progress.contains(&100));
    #[cfg(unix)]
    {
        assert!(outcome.crc32.is_some());
        assert!(outcome.final_output.is_file());
        assert!(!outcome.final_output.to_string_lossy().contains("{crc32}"));
    }

    let att_args = build_attachment_propedit_args(
        &src_mkv,
        &[
            AttachmentEdit::Delete { uid: 9991 },
            AttachmentEdit::Add {
                file_path: tmp.path.join("NewFont.ttf"),
                name: "NewFont.ttf".to_owned(),
                mime_type: "font/ttf".to_owned(),
                description: None,
            },
        ],
    );
    assert!(att_args.contains(&"--delete-attachment".to_owned()));
    assert!(att_args.contains(&"=9991".to_owned()));
    assert!(att_args.contains(&"--add-attachment".to_owned()));
    edit_attachments_in_place(&tools, &src_mkv, &[AttachmentEdit::Delete { uid: 9991 }]).unwrap();

    let hdr_args = build_header_propedit_args(
        &src_mkv,
        Some("New Title"),
        &[InPlaceTrackEdit {
            track_number_1based: 2,
            name: Some("English".to_owned()),
            language_bcp47: Some("en".to_owned()),
            flags: TrackFlags {
                default: Some(true),
                ..TrackFlags::default()
            },
        }],
        None,
        &[],
    );
    assert!(hdr_args.contains(&"flag-default=1".to_owned()));

    let mut bad_actual = src.clone();
    bad_actual.tracks.truncate(3);
    bad_actual.tracks[2].language_bcp47 = Some("und".to_owned());
    let mismatches = verify_muxed_output(&plan, &bad_actual, None, None);
    assert!(!mismatches.is_empty());

    let mut q = MuxQueue::default();
    let jid = q.enqueue("ep01", plan.clone());
    q.jobs[0].state = MuxJobState::Running;
    let qpath = tmp.path.join("queue.json");
    q.save_to_path(&qpath).unwrap();
    let reloaded = MuxQueue::load_from_path(&qpath).unwrap();
    assert_eq!(reloaded.jobs[0].state, MuxJobState::Pending);
    assert_eq!(reloaded.active_count(), 1);
    let mut q2 = reloaded;
    assert_eq!(q2.take_for_edit(jid).unwrap().id, jid);

    let mut cache = VideoHashCache::default();
    let h1 = compute_mux_input_hash(&plan, &[&src_mkv, &sub_ass], &mut cache).unwrap();
    let h2 = compute_mux_input_hash(&plan, &[&src_mkv, &sub_ass], &mut cache).unwrap();
    assert_eq!(h1, h2);
    fs::write(&sub_ass, b"[Script Info]\nTitle: Changed\n").unwrap();
    let h3 = compute_mux_input_hash(&plan, &[&src_mkv, &sub_ass], &mut cache).unwrap();
    assert_ne!(h1, h3);

    let cli = parse_mux_cli_args(&[
        "--changed".to_owned(),
        "season1".to_owned(),
        "--jobs".to_owned(),
        "3".to_owned(),
        "--dry-run".to_owned(),
    ])
    .unwrap();
    assert_eq!(
        cli,
        MuxCliCommand::Changed {
            folder: Some(PathBuf::from("season1")),
            jobs: 3,
            dry_run: true,
        }
    );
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
    assert_eq!(err.problem, MuxProblem::InvalidInput);
}
