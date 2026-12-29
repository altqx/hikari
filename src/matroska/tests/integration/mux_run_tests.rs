use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use hikari_matroska::mux::in_place::{InPlaceEdit, VideoChange};
use hikari_matroska::mux::queue::MuxJobState;
use hikari_matroska::mux::runner::{GuiMessage, MuxRunOutcome, run_mkvmerge};
use hikari_matroska::mux::{
    ChapterSourceChoice, MayReplace, MkvToolNixTools, MkvToolNixVersion, MuxAttachmentPlan,
    MuxError, MuxMismatch, MuxPlan, MuxTrackPlan, TrackFlags, TrackType, read_source,
};

const FAKE_MKVMERGE: &str = r##"#!/bin/sh
here=$(dirname "$0")
if [ "$1" = "-J" ]; then exec cat "$here/identify.json"; fi
for options; do :; done
out=$(sed -n '3s/^ *"\(.*\)",$/\1/p' "${options#@}")
printf NEW > "$out"
echo "#GUI#progress 50%"
if [ -f "$here/during.sh" ]; then . "$here/during.sh"; fi
echo "#GUI#warning small gap"
echo "#GUI#progress 100%"
exit 1
"##;
const FAKE_MKVEXTRACT: &str = r##"#!/bin/sh
if [ -f "$1.$2.xml" ]; then exec cat "$1.$2.xml"; fi
exec cat "$(dirname "$0")/$2.xml"
"##;

const FAKE_MKVPROPEDIT: &str = r##"#!/bin/sh
here=$(dirname "$0")
[ $# = 1 ] || exit 3
cp "${1#@}" "$here/propedit.json"
video=$(sed -n '4s/^ *"\(.*\)",$/\1/p' "${1#@}")
printf XXXX | dd of="$video" bs=1 seek=100 conv=notrunc 2> "$here/dd"
printf more >> "$video"
exit $(cat "$here/ends")
"##;

const IDENTIFY: &str = r#"{
  "container": { "type": "Matroska", "supported": true, "properties": { "title": "Episode 1" } },
  "tracks": [
    { "id": 0, "type": "video", "codec": "HEVC",
      "properties": { "language": "jpn", "language_ietf": "ja", "default_track": true, "enabled_track": true, "forced_track": false } }
  ]
}"#;

fn chapters(start: &str) -> String {
    format!(
        "<Chapters><EditionEntry><ChapterAtom><ChapterTimeStart>{start}</ChapterTimeStart>\
         <ChapterDisplay><ChapterString>Intro</ChapterString></ChapterDisplay>\
         </ChapterAtom></EditionEntry></Chapters>"
    )
}

fn tags(hash: &str) -> String {
    format!(
        "<Tags><Tag><Targets></Targets>\n  <Simple>\n    <Name>HIKARISUB_MUX_INPUT</Name>\
         \n    <String>{hash}</String>\n  </Simple></Tag></Tags>"
    )
}

struct Bench {
    dir: PathBuf,
    tools: MkvToolNixTools,
    plan: MuxPlan,
}

impl Bench {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("hikari-mux-run-{}-{id}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        for (name, script) in [
            ("mkvmerge", FAKE_MKVMERGE),
            ("mkvextract", FAKE_MKVEXTRACT),
            ("mkvpropedit", FAKE_MKVPROPEDIT),
        ] {
            // Linux doesn't run a file that a process started by another test inherited for writing.
            let written = dir.join(format!("{name}.sh"));
            fs::write(&written, script).unwrap();
            let copied = Command::new("cp").arg(written).arg(dir.join(name)).status();
            assert!(copied.unwrap().success());
            fs::set_permissions(dir.join(name), fs::Permissions::from_mode(0o755)).unwrap();
        }
        fs::write(dir.join("identify.json"), IDENTIFY).unwrap();
        fs::write(dir.join("chapters.xml"), chapters("00:00:01.000000000")).unwrap();
        fs::write(dir.join("tags.xml"), tags("abc123")).unwrap();
        fs::write(dir.join("planned.xml"), chapters("00:00:01.000000000")).unwrap();
        fs::write(dir.join("source.mkv"), "SOURCE").unwrap();
        fs::write(dir.join("out.mkv"), "OLD").unwrap();
        let plan = MuxPlan {
            output_path: dir.join("out.mkv"),
            title: Some("Episode 1".to_owned()),
            tracks: vec![video_track(dir.join("source.mkv"))],
            chapters_choice: ChapterSourceChoice::Hss,
            chapters_file: Some(dir.join("planned.xml")),
            input_hash: Some("abc123".to_owned()),
            ..MuxPlan::default()
        };
        let tools = MkvToolNixTools {
            mkvmerge: dir.join("mkvmerge"),
            mkvextract: dir.join("mkvextract"),
            mkvpropedit: Some(dir.join("mkvpropedit")),
            version: MkvToolNixVersion::new(104, 0),
            bundled: false,
        };
        Self { dir, tools, plan }
    }

    fn run(&self) -> Result<MuxRunOutcome, MuxError> {
        run_mkvmerge(
            &self.tools,
            &self.plan,
            &MayReplace::anything(),
            None,
            |_| {},
            nothing_more,
        )
    }

    fn read(&self, name: &str) -> Option<String> {
        fs::read_to_string(self.dir.join(name)).ok()
    }
}

impl Drop for Bench {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn nothing_more(_: &Path) -> Result<Vec<MuxMismatch>, MuxError> {
    Ok(Vec::new())
}

fn video_track(source_file: PathBuf) -> MuxTrackPlan {
    MuxTrackPlan {
        from_source: true,
        name: Some(String::new()),
        language: Some("jpn".to_owned()),
        flags: TrackFlags {
            default: Some(true),
            forced: Some(false),
            ..TrackFlags::default()
        },
        ..MuxTrackPlan::new(source_file, 0, TrackType::Video, "HEVC")
    }
}

#[test]
fn an_output_that_is_an_input_is_refused_whatever_its_path_says() {
    let mut bench = Bench::new();
    let source = bench.dir.join("source.mkv");
    let folder = bench.dir.file_name().unwrap().to_owned();
    symlink(&source, bench.dir.join("symlink.mkv")).unwrap();
    fs::hard_link(&source, bench.dir.join("hardlink.mkv")).unwrap();
    symlink(&bench.dir, bench.dir.join("linked-folder")).unwrap();

    let refused = |bench: &Bench| {
        assert_eq!(
            bench.run().unwrap_err(),
            MuxError::OutputReplacesInput,
            "{}",
            bench.plan.output_path.display()
        );
        assert_eq!(bench.read("source.mkv").unwrap(), "SOURCE");
    };
    for output in [
        source.clone(),
        bench.dir.join("symlink.mkv"),
        bench.dir.join("hardlink.mkv"),
        bench.dir.join("linked-folder/source.mkv"),
        bench.dir.join("..").join(folder).join("source.mkv"),
    ] {
        bench.plan.output_path = output;
        refused(&bench);
    }

    bench.plan.output_path = bench.dir.join("hardlink.mkv");
    bench.plan.tracks[0].source_file = bench.dir.join("other.mkv");
    for option in [["--tags", "0:"], ["--attach-file", ""], ["=", "="]] {
        let [name, prefix] = option;
        bench.plan.additional_options =
            vec![name.to_owned(), format!("{prefix}{}", source.display())];
        refused(&bench);
    }

    bench.plan.additional_options.clear();
    bench.plan.output_path = bench.dir.join("clip.mkv");
    fs::hard_link(&source, bench.dir.join("clip.partial.mkv")).unwrap();
    bench.plan.tracks[0].source_file = source;
    refused(&bench);
}

#[test]
fn the_old_output_stays_until_the_new_one_passed_the_check() {
    let mut bench = Bench::new();
    let failing_checks = [
        (
            "identify.json",
            IDENTIFY.replace("\"ja\"", "\"en\"").replace("jpn", "eng"),
        ),
        (
            "identify.json",
            IDENTIFY.replace("\"forced_track\": false", "\"forced_track\": true"),
        ),
        ("identify.json", "not json".to_owned()),
        ("chapters.xml", chapters("00:00:02.000000000")),
        ("tags.xml", tags("another")),
    ];
    for (file, wrong) in failing_checks {
        let right = bench.read(file).unwrap();
        fs::write(bench.dir.join(file), wrong).unwrap();
        let outcome = bench.run().unwrap();
        assert_eq!(outcome.state(), MuxJobState::Failed);
        assert_eq!(outcome.mismatches.len(), 1, "{:?}", outcome.mismatches);
        assert_eq!(bench.read("out.mkv").unwrap(), "OLD");
        assert_eq!(
            outcome.partial_output.as_deref(),
            Some(bench.dir.join("out.partial.mkv").as_path())
        );
        assert_eq!(bench.read("out.partial.mkv").unwrap(), "NEW");
        fs::write(bench.dir.join(file), right).unwrap();
    }

    let other_fonts = MuxMismatch::Fonts { number: 1 };
    let outcome = run_mkvmerge(
        &bench.tools,
        &bench.plan,
        &MayReplace::anything(),
        None,
        |_| {},
        |partial| {
            assert_eq!(fs::read_to_string(partial).unwrap(), "NEW");
            Ok(vec![other_fonts.clone()])
        },
    )
    .unwrap();
    assert_eq!(outcome.state(), MuxJobState::Failed);
    assert_eq!(outcome.mismatches, [other_fonts]);
    assert_eq!(bench.read("out.mkv").unwrap(), "OLD");

    let refused = run_mkvmerge(
        &bench.tools,
        &bench.plan,
        &MayReplace::default(),
        None,
        |_| {},
        nothing_more,
    );
    assert!(matches!(refused, Err(MuxError::OutputExists { .. })));

    let outcome = bench.run().unwrap();
    assert_eq!(outcome.state(), MuxJobState::DoneWithWarnings);
    assert_eq!(outcome.warnings, ["small gap"]);
    assert_eq!(bench.read("out.mkv").unwrap(), "NEW");
    assert_eq!(bench.read("out.partial.mkv"), None);

    bench.plan.output_path = bench.dir.join("out [{crc32}].mkv");
    let outcome = bench.run().unwrap();
    assert_eq!(outcome.crc32.as_deref(), Some("FD4406CF"));
    assert_eq!(bench.read("out [FD4406CF].mkv").unwrap(), "NEW");
}

#[test]
fn an_output_is_written_by_one_mux_at_a_time_and_never_a_subtitle_file() {
    let mut bench = Bench::new();
    let mut second = None;
    let mut again = bench.plan.clone();
    again.output_path = bench.dir.join("new/../out.mkv");
    let first = run_mkvmerge(
        &bench.tools,
        &bench.plan,
        &MayReplace::anything(),
        None,
        |_| {
            second.get_or_insert_with(|| {
                run_mkvmerge(
                    &bench.tools,
                    &again,
                    &MayReplace::anything(),
                    None,
                    |_| {},
                    nothing_more,
                )
            });
        },
        nothing_more,
    );
    assert_eq!(first.unwrap().state(), MuxJobState::DoneWithWarnings);
    assert!(matches!(second, Some(Err(MuxError::OutputBusy { .. }))));
    assert_eq!(bench.read("out.mkv").unwrap(), "NEW");
    assert_eq!(bench.read("out.partial.mkv.lock"), None);

    fs::write(bench.dir.join("ep04.HSS"), "mine").unwrap();
    bench.plan.output_path = bench.dir.join("ep04.HSS");
    assert!(matches!(
        bench.run(),
        Err(MuxError::OutputIsSubtitles { .. })
    ));
    assert_eq!(bench.read("ep04.HSS").unwrap(), "mine");

    symlink("ep04.HSS", bench.dir.join("linked")).unwrap();
    symlink("linked", bench.dir.join("ep04.mkv")).unwrap();
    bench.plan.output_path = bench.dir.join("ep04.mkv");
    assert!(matches!(
        bench.run(),
        Err(MuxError::OutputIsSubtitles { .. })
    ));
    assert_eq!(bench.read("ep04.HSS").unwrap(), "mine");
}

#[test]
fn a_split_mux_replaces_only_the_parts_it_may_and_all_of_them_or_none() {
    let mut bench = Bench::new();
    let two_parts = r#"
touch "$here/started"
mv "$out" "${out%.mkv}-001.mkv"
printf NEW2 > "${out%.mkv}-002.mkv"
"#;
    fs::write(bench.dir.join("during.sh"), two_parts).unwrap();
    bench.plan.output_path = bench.dir.join("ep.mkv");
    bench.plan.split = Some("frames:20".to_owned());
    let part = |name: &str| bench.dir.join(name);
    let mux = |replaces: &MayReplace, cancel: &AtomicBool, at_the_end: &dyn Fn()| {
        let last_check = |_: &Path| {
            at_the_end();
            Ok(Vec::new())
        };
        let (tools, plan) = (&bench.tools, &bench.plan);
        run_mkvmerge(tools, plan, replaces, Some(cancel), |_| {}, last_check)
    };
    let nothing = || {};
    let never = AtomicBool::new(false);
    let folder = || {
        let names = fs::read_dir(&bench.dir).unwrap().flatten();
        let names = names.map(|entry| entry.file_name().into_string().unwrap());
        let parts = names.filter(|name| name.starts_with("ep") && !name.ends_with(".xml"));
        let mut parts: Vec<_> = parts
            .map(|name| (name.clone(), bench.read(&name).unwrap_or_default()))
            .collect();
        parts.sort();
        parts
    };
    let holds = |parts: &[(&str, &str)]| {
        let parts = parts
            .iter()
            .map(|(n, text)| (n.to_string(), text.to_string()));
        assert_eq!(folder(), parts.collect::<Vec<_>>());
    };
    let agreed = |names: &[&str]| {
        let mut replaces = MayReplace::default();
        replaces.agree(names.iter().map(|name| part(name)));
        replaces
    };

    fs::write(part("ep-002.mkv"), "other").unwrap();
    fs::write(part("ep-003.mkv"), "older").unwrap();
    fs::write(part("ep-002.mkv.tags.xml"), "<Tags></Tags>").unwrap();
    let refusals = [
        (MayReplace::default(), vec!["ep-002.mkv", "ep-003.mkv"]),
        (agreed(&["ep-001.mkv", "ep-003.mkv"]), vec!["ep-002.mkv"]),
        (MayReplace::only_muxed(), vec!["ep-002.mkv"]),
    ];
    for (replaces, others) in refusals {
        let files = others.into_iter().map(part).collect();
        let refused = mux(&replaces, &never, &nothing).unwrap_err();
        assert_eq!(refused, MuxError::OutputExists { files });
    }
    assert!(!part("started").exists());

    fs::write(part("ep-001.mkv"), "old").unwrap();
    fs::write(part("ep.partial-003.mkv"), "left behind").unwrap();
    let all = agreed(&["ep-001.mkv", "ep-002.mkv", "ep-003.mkv"]);
    let before = [
        ("ep-001.mkv", "old"),
        ("ep-002.mkv", "other"),
        ("ep-003.mkv", "older"),
    ];
    let cancel = AtomicBool::new(false);
    let stopped = mux(&all, &cancel, &|| cancel.store(true, Ordering::SeqCst));
    assert_eq!(stopped.unwrap_err(), MuxError::Cancelled);
    holds(&before);

    let replaced_meanwhile = || fs::write(part("ep-002.mkv"), "somebody else's").unwrap();
    let refused = mux(&all, &never, &replaced_meanwhile).unwrap_err();
    let files = vec![part("ep-002.mkv")];
    assert_eq!(refused, MuxError::OutputExists { files });
    holds(&[before[0], ("ep-002.mkv", "somebody else's"), before[2]]);

    fs::remove_file(part("ep-002.mkv")).unwrap();
    symlink("source.mkv", part("ep-002.mkv")).unwrap();
    let link = agreed(&["ep-001.mkv", "ep-002.mkv", "ep-003.mkv"]);
    for replaces in [link, MayReplace::only_muxed(), MayReplace::anything()] {
        let refused = mux(&replaces, &never, &nothing).unwrap_err();
        let file = part("ep-002.mkv");
        assert_eq!(refused, MuxError::PartIsLink { file });
    }
    assert_eq!(bench.read("source.mkv").unwrap(), "SOURCE");

    fs::remove_file(part("ep-002.mkv")).unwrap();
    fs::rename(part("ep-001.mkv"), part("ep.partial-001.mkv.old")).unwrap();
    fs::write(part("ep.partial-003.mkv.old"), "oldest").unwrap();
    let mut all = agreed(&["ep-003.mkv"]);
    let refused = mux(&all, &never, &nothing).unwrap_err();
    let files = vec![part("ep-001.mkv")];
    assert_eq!(
        refused,
        MuxError::OutputExists {
            files: files.clone()
        }
    );
    all.agree(files);
    let outcome = mux(&all, &never, &nothing).unwrap();
    assert_eq!(outcome.outputs, [part("ep-001.mkv"), part("ep-002.mkv")]);
    assert_eq!(outcome.other_parts, [part("ep-003.mkv")]);
    let kept = part("ep.partial-003.mkv.old");
    assert_eq!(outcome.old_parts, [kept]);
    let kept = ("ep.partial-003.mkv.old", "oldest");
    holds(&[
        ("ep-001.mkv", "NEW"),
        ("ep-002.mkv", "NEW2"),
        before[2],
        kept,
    ]);
}

#[test]
fn a_video_is_as_it_was_after_an_edit_that_fails_midway() {
    let bench = Bench::new();
    let video = bench.dir.join("video.mkv");
    let fixture = "../../tests/fixtures/playback/h264-open-gop.mkv";
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join(fixture);
    fs::write(&video, fs::read(fixture).unwrap()).unwrap();
    let before = fs::read(&video).unwrap();
    let link = bench.dir.join("link.mkv");
    symlink("video.mkv", &link).unwrap();
    let source = read_source(&bench.tools, &link, None).unwrap();
    let title = VideoChange::Title("@title.json".to_owned());
    let attachment = VideoChange::AddAttachment(MuxAttachmentPlan {
        path: bench.dir.join("identify.json"),
        name: "@name.json".to_owned(),
        mime_type: "text/plain".to_owned(),
        description: None,
        keep: true,
        is_font: false,
    });
    let files = || fs::read_dir(&bench.dir).unwrap().count();
    for name in ["ends", "dd", "propedit.json"] {
        fs::write(bench.dir.join(name), "").unwrap();
    }
    let files_before = files();
    for (change, name) in [(title, "=@title.json"), (attachment, "@name.json")] {
        for (ends, fails_check) in [("2", false), ("0", true)] {
            fs::write(bench.dir.join("ends"), ends).unwrap();
            let edit = InPlaceEdit {
                tools: &bench.tools,
                video: &link,
                source: &source,
                changes: std::slice::from_ref(&change),
            };
            let mut has_copied = false;
            let edited = edit.run(|_| has_copied = true, &AtomicBool::new(false));
            match edited {
                Ok(outcome) => assert!(fails_check && outcome.state() == MuxJobState::Failed),
                Err(why) => assert!(!fails_check && matches!(why, MuxError::ToolFailed { .. })),
            }
            assert!(fs::read(&video).unwrap() == before, "{name}, {ends}");
            assert_eq!((has_copied, files()), (true, files_before));
            let options = bench.read("propedit.json").unwrap();
            assert!(options.contains(&format!("{name}\"")), "{options}");
        }
    }
}

#[test]
fn outputs_with_other_endings_do_not_share_an_unfinished_file() {
    let mut bench = Bench::new();
    fs::write(bench.dir.join("identify.json"), "not json").unwrap();
    assert_eq!(bench.run().unwrap().state(), MuxJobState::Failed);
    fs::write(bench.dir.join("identify.json"), IDENTIFY).unwrap();
    bench.plan.output_path = bench.dir.join("out.mka");
    bench.run().unwrap();
    assert_eq!(bench.read("out.partial.mkv").unwrap(), "NEW");
    assert_eq!(bench.read("out.mka").unwrap(), "NEW");
}

#[test]
fn an_output_that_is_a_link_stays_one_and_its_target_is_written() {
    let mut bench = Bench::new();
    fs::create_dir(bench.dir.join("real")).unwrap();
    fs::write(bench.dir.join("real/episode.mkv"), "OLD").unwrap();
    symlink("real/episode.mkv", bench.dir.join("link.mkv")).unwrap();
    bench.plan.output_path = bench.dir.join("link.mkv");
    let outcome = bench.run().unwrap();
    assert_eq!(outcome.final_output, bench.dir.join("link.mkv"));
    assert!(bench.dir.join("link.mkv").is_symlink());
    assert_eq!(bench.read("real/episode.mkv").unwrap(), "NEW");
}

#[test]
fn options_that_send_messages_to_a_file_are_refused_wherever_they_are() {
    let bench = Bench::new();
    let redirect = |option: &str| vec![option.to_owned(), "source.mkv".to_owned()];
    let mut for_all = bench.plan.clone();
    for_all.additional_options = redirect("--redirect-output");
    let mut for_a_track = bench.plan.clone();
    for_a_track.tracks[0].additional_options = redirect("-r");
    let mut as_a_value = bench.plan.clone();
    as_a_value.title = Some("-r".to_owned());
    for plan in [for_all, for_a_track, as_a_value] {
        let refused = run_mkvmerge(
            &bench.tools,
            &plan,
            &MayReplace::anything(),
            None,
            |_| {},
            nothing_more,
        );
        assert_eq!(refused.unwrap_err(), MuxError::MessagesRedirected);
    }
    assert_eq!(bench.read("source.mkv").unwrap(), "SOURCE");
    assert_eq!(bench.read("out.mkv").unwrap(), "OLD");
}

#[test]
fn a_mux_that_cannot_fit_is_refused_before_it_starts() {
    const HUGE: u64 = 1 << 43;
    let mut bench = Bench::new();
    let huge = fs::File::create(bench.dir.join("source.mkv")).unwrap();
    std::io::Write::write_all(&mut &huge, &[0x1A, 0x45, 0xDF, 0xA3]).unwrap();
    huge.set_len(HUGE).unwrap();
    assert!(matches!(
        bench.run(),
        Err(MuxError::NotEnoughSpace { needed, free }) if needed == HUGE && free < needed
    ));
    assert_eq!(bench.read("out.mkv").unwrap(), "OLD");

    let mut left_out = video_track(bench.dir.join("source.mkv"));
    left_out.keep = false;
    left_out.source_bytes = Some(HUGE);
    bench.plan.tracks.push(left_out);
    assert_eq!(bench.run().unwrap().state(), MuxJobState::DoneWithWarnings);
}

#[test]
fn progress_arrives_while_mkvmerge_works_and_cancel_ends_what_it_started() {
    let bench = Bench::new();
    let wait_for_the_callback = r#"
tries=0
while [ ! -f "$here/seen" ]; do
  tries=$((tries + 1)); [ $tries -lt 1000 ] || exit 2
  sleep 0.01
done
"#;
    fs::write(bench.dir.join("during.sh"), wait_for_the_callback).unwrap();
    let outcome = run_mkvmerge(
        &bench.tools,
        &bench.plan,
        &MayReplace::anything(),
        None,
        |message| {
            if *message == GuiMessage::Progress(50) {
                fs::write(bench.dir.join("seen"), "").unwrap();
            }
        },
        nothing_more,
    )
    .unwrap();
    assert_eq!(outcome.state(), MuxJobState::DoneWithWarnings);

    fs::write(bench.dir.join("out.mkv"), "OLD").unwrap();
    let start_a_helper = "sleep 600 & echo $! > \"$here/helper\"; echo '#GUI#progress 60%'; wait\n";
    fs::write(bench.dir.join("during.sh"), start_a_helper).unwrap();
    let cancel = AtomicBool::new(false);
    let result = run_mkvmerge(
        &bench.tools,
        &bench.plan,
        &MayReplace::anything(),
        Some(&cancel),
        |message| {
            if *message == GuiMessage::Progress(60) {
                cancel.store(true, Ordering::SeqCst);
            }
        },
        nothing_more,
    );
    assert_eq!(result.unwrap_err(), MuxError::Cancelled);
    assert_eq!(bench.read("out.mkv").unwrap(), "OLD");
    assert_eq!(bench.read("out.partial.mkv"), None);
    let helper = bench.read("helper").unwrap();
    while is_running(helper.trim()) {}
}

fn is_running(pid: &str) -> bool {
    let state = Command::new("ps").args(["-o", "stat=", "-p", pid]).output();
    let state = String::from_utf8(state.unwrap().stdout).unwrap();
    !state.trim().is_empty() && !state.trim().starts_with('Z')
}
