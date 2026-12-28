use crate::{MemoryIncludes, encode, line_of, open};
use hikari_automation::{
    document_scripts_value, script_info_script_paths, script_info_with_script,
    set_document_scripts_value,
};
use hikari_document::{DocumentSession, Selection, SubtitleDocument};
use hikari_hss::{
    HssBlock, IncludeError, IncludeResolver, TextDirection, attachment_file, format_hss_time,
    parse_hss,
};
use hikari_hss_session::{
    AddedFile, FsIncludeResolver, HssBinding, HssSaveRefusal, UnsupportedEdit, move_together,
    split_groups,
};
use hikari_subtitle::{
    AttachmentKind, Extradata, GroupMarker, Line, LineId, OpaqueRecord, Record, SectionKind,
    SharedLine, SourceSpan, attached_files,
};
use std::collections::{BTreeMap, HashMap};
use std::fs;

const EPISODE: &str = "HikariSub Source 1
seed: q4m7d2xa
title: Episode 4
playres: 1920 1080
cps: 15 25
video: ep04.mkv
automation: tools/fx.lua
include: op.hss

[style Default]
font: 72 Gandhi Sans

# Signs read right to left.
[style Sign, large]
font: 48 Noto Sans Hebrew
srv3: glow - #FFE45C - -
direction: rtl
x-origin: book

@k3m5x2qa 1:02.3504 1:04.8
style: Default
speaker: Mika
> Where are you going?

@p7d4n2ce 1:05.1 1:07.92
style: Sign, large
status: checked
source: どこへ行くの？
> To the shrine.

@x2b6t7mq 1:08.2 1:10.5
style: Default
comment
> TODO

[ass]
info: TLMode: Yes
data: p7d4n2ce _tool e1#3Astrip
data: x2b6t7mq _odd zraw
";

const OP: &str = "HikariSub Source 1

[style Song]
font: 40 Arial

@b2b3c4d5 0 1
style: Song
> La la

@c2b3c4d5 1 2
style: Song
> La
";

type Shown = (
    Vec<(
        bool,
        String,
        String,
        String,
        String,
        String,
        String,
        Vec<Extradata>,
    )>,
    Vec<Vec<String>>,
    BTreeMap<String, String>,
    BTreeMap<String, String>,
);

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

fn shown(doc: &SubtitleDocument) -> Shown {
    let section = |wanted: SectionKind| {
        doc.parts()
            .sections
            .iter()
            .filter(move |s| s.kind == wanted)
            .flat_map(|s| s.records.iter())
    };
    let properties = |wanted: SectionKind| {
        section(wanted)
            .filter_map(|r| match r {
                Record::Property(p) => Some((text(&p.key), text(&p.value))),
                _ => None,
            })
            .filter(|(key, _)| key != "Active Line" && !key.starts_with("Hikari srv3"))
            .collect()
    };
    let lines = doc
        .lines()
        .map(|l| -> &Line { l })
        .map(|l| {
            (
                l.comment,
                format_hss_time(l.start.value),
                format_hss_time(l.end.value),
                text(&l.style),
                text(&l.actor),
                text(&l.text),
                text(l.translation()),
                {
                    let mut extra = l.extra().to_vec();
                    extra.sort_by(|a, b| (&a.key, &a.value).cmp(&(&b.key, &b.value)));
                    extra
                },
            )
        })
        .collect();
    let styles = section(SectionKind::Styles)
        .filter_map(|r| match r {
            Record::Style(s) => Some(s.fields.iter().map(|f| text(f)).collect()),
            _ => None,
        })
        .collect();
    (
        lines,
        styles,
        properties(SectionKind::ScriptInfo),
        properties(SectionKind::Unknown),
    )
}

fn style_fields(doc: &SubtitleDocument, index: usize) -> Vec<Vec<u8>> {
    doc.parts()
        .sections
        .iter()
        .filter(|s| s.kind == SectionKind::Styles)
        .flat_map(|s| s.records.iter())
        .filter_map(|r| match r {
            Record::Style(s) => Some(s.fields.clone()),
            _ => None,
        })
        .nth(index)
        .unwrap()
}

fn change(doc: &mut SubtitleDocument, id: &str, edit: impl Fn(&mut Line)) {
    let mut line = line_of(doc, id, 0);
    edit(&mut line);
    line.edited = false;
    assert!(doc.replace_line(SharedLine::new(line)));
}

type Edit = fn(&mut SubtitleDocument);

const KEPT: [(&str, Edit); 15] = [
    ("nothing", |_| {}),
    ("text, without the edited flag", |d| {
        change(d, "k3m5x2qa", |l| l.text = b"Where to?".to_vec());
    }),
    ("every line at once", |d| {
        assert_eq!(
            d.update_lines(|line| {
                let mut line: Line = (**line).clone();
                (line.style != b"Song").then(|| {
                    line.actor = b"Hana".to_vec();
                    SharedLine::new(line)
                })
            }),
            3
        );
    }),
    ("translation source and plane", |d| {
        change(d, "k3m5x2qa", |l| {
            let previous = std::mem::replace(&mut l.text, "どこ？".as_bytes().to_vec());
            l.set_translation(previous);
            l.set_extra(vec![Extradata {
                key: b"_aegi_perspective_ambient_plane".to_vec(),
                value: b"1;2;3;4".to_vec(),
            }]);
        });
    }),
    ("extradata of tools", |d| {
        let entry = |key: &[u8], value: &[u8]| Extradata {
            key: key.to_vec(),
            value: value.to_vec(),
        };
        change(d, "p7d4n2ce", |l| {
            l.set_extra(vec![entry(b"_aegi_perspective_ambient_plane", b"1;2")]);
        });
        change(d, "k3m5x2qa", |l| {
            l.set_extra(vec![
                entry(b"_tool", b"a,b|c:d #1\n "),
                entry(b"_tool", b"second"),
                entry(b"a key", b""),
                entry(b"_bytes", b"\xff\x00 \xfe"),
                entry(b"_hikari_tm_order", b"2;later"),
                entry(b"_hikari_tm_order", b"1;abc;2,1"),
            ]);
        });
    }),
    ("insert, move, delete", |d| {
        let first = line_of(d, "k3m5x2qa", 0);
        let last = line_of(d, "x2b6t7mq", 0).id;
        assert!(
            d.insert_line_after(last, &SharedLine::new(first.clone()))
                .is_some()
        );
        assert!(d.move_line(last, Some(first.id)));
        assert!(d.remove_line(line_of(d, "p7d4n2ce", 0).id));
    }),
    ("line to the style with a comma", |d| {
        change(d, "k3m5x2qa", |l| {
            l.style = b"Sign; large".as_slice().into()
        });
    }),
    ("edit the style with a comma", |d| {
        let mut fields = style_fields(d, 2);
        fields[2] = b"50".to_vec();
        assert!(d.edit_style(2, fields));
    }),
    ("rename and restyle a style with its lines", |d| {
        let mut fields = style_fields(d, 2);
        fields[0] = b"Board".to_vec();
        fields[2] = b"51".to_vec();
        assert!(d.edit_style(2, fields));
        change(d, "p7d4n2ce", |l| l.style = b"Board".as_slice().into());
    }),
    ("add and remove styles", |d| {
        let mut fields = style_fields(d, 1);
        fields[0] = b"Note".to_vec();
        assert!(d.append_style(fields));
        assert!(d.remove_style(b"Default"));
    }),
    ("script info in and out of fields", |d| {
        assert!(d.set_script_info(b"Title", b"Episode 5".to_vec()));
        assert!(d.set_script_info(b"Hikari CPS Warning", b"18".to_vec()));
        assert!(d.set_script_info(b"TLMode Style", b"Default".to_vec()));
        assert!(d.remove_script_info(b"PlayResY"));
    }),
    ("override an included style", |d| {
        let mut fields = style_fields(d, 0);
        fields[7] = b"-1".to_vec();
        assert!(d.edit_style(0, fields));
    }),
    ("project files", |d| {
        assert!(d.set_project_garbage(b"Video File", b"../raws/ep04v2.mkv".to_vec()));
        assert!(d.set_project_garbage(b"Audio File", b"ep04.flac".to_vec()));
        assert!(d.set_project_garbage(b"Video AR Mode", b"4".to_vec()));
        assert!(d.set_project_garbage(b"Video AR Value", b"1.85".to_vec()));
        assert!(d.set_project_garbage(b"Export Filters", b"Clean tags|Shift".to_vec()));
        assert!(d.remove_project_garbage(b"Automation Scripts"));
    }),
    ("no project files", |d| {
        assert!(d.remove_project_garbage(b"Video File"));
        assert!(d.remove_project_garbage(b"Automation Scripts"));
    }),
    ("the view state Save adds", |d| {
        assert!(d.set_script_info(b"Active Line", b"2".to_vec()));
        assert!(d.set_project_garbage(b"Active Line", b"2".to_vec()));
        assert!(d.set_hikari_property(b"Layout", b"{}".to_vec()));
    }),
];

fn add_text(doc: &mut SubtitleDocument, kind: SectionKind, text: &str) {
    let mut parts = doc.parts().clone();
    let at = parts.sections.iter().position(|s| s.kind == kind).unwrap();
    parts.sections[at]
        .records
        .push(Record::Opaque(OpaqueRecord {
            span: SourceSpan::default(),
            inserted: Some(text.as_bytes().into()),
        }));
    *doc = SubtitleDocument::new(parts);
}

fn refused(edit: Edit) -> Vec<UnsupportedEdit> {
    let includes = MemoryIncludes(HashMap::from([("op.hss", OP)]));
    let mut doc = open(EPISODE, &includes);
    edit(&mut doc);
    match encode(&doc) {
        Err(HssSaveRefusal::Unsupported(problems)) => problems,
        other => panic!("not refused: {other:?}"),
    }
}

#[test]
fn every_kind_of_edit_reopens_the_same() {
    let includes = MemoryIncludes(HashMap::from([("op.hss", OP)]));
    for (name, edit) in KEPT {
        let mut doc = open(EPISODE, &includes);
        edit(&mut doc);
        let save = encode(&doc).unwrap_or_else(|e| panic!("{name}: {e:?}"));
        let written = String::from_utf8(save.bytes.clone()).unwrap();
        let reopened = open(&written, &includes);
        assert_eq!(shown(&reopened), shown(&doc), "{name}\n{written}");
        assert!(save.local_paths.is_empty(), "{name}");
        assert_eq!(
            encode(&doc).unwrap().bytes,
            save.bytes,
            "{name}, saved again"
        );
    }
}

#[test]
fn edits_that_dont_fit_refuse_the_save_and_name_what() {
    let project_key = |key: &str| UnsupportedEdit::ProjectKeyNotKept {
        key: key.to_owned(),
    };
    let line_break = refused(|d| {
        change(d, "k3m5x2qa", |l| l.text = b"one\n@two".to_vec());
    });
    assert!(
        matches!(line_break[..], [UnsupportedEdit::LineNotKept { .. }, ..]),
        "{line_break:?}"
    );
    let style_break = refused(|d| {
        let mut fields = style_fields(d, 1);
        fields[0] = b"a]b".to_vec();
        assert!(d.append_style(fields));
    });
    assert!(
        style_break.contains(&UnsupportedEdit::StyleNotKept {
            name: "a]b".to_owned()
        }),
        "{style_break:?}"
    );
    assert_eq!(
        refused(|d| assert!(d.set_project_garbage(b"Someone's Key", b"1".to_vec()))),
        [project_key("Someone's Key")]
    );
    let includes = MemoryIncludes(HashMap::from([("op.hss", OP)]));
    let mut with_track = open(EPISODE, &includes);
    assert!(with_track.set_project_garbage(b"Audio Track", b"2".to_vec()));
    let saved = encode(&with_track).expect("Audio Track project key is allowed on .hss save");
    assert_eq!(String::from_utf8(saved.bytes).unwrap(), EPISODE);
    assert_eq!(
        refused(|d| {
            add_text(d, SectionKind::ScriptInfo, "; checked by Mika");
            add_text(d, SectionKind::Styles, "  ");
            add_text(d, SectionKind::Styles, "Stile: Sign");
            add_text(d, SectionKind::Events, "; part B");
        }),
        ["; checked by Mika", "Stile: Sign", "; part B"].map(|text| {
            UnsupportedEdit::RecordNotKept {
                text: text.to_owned(),
            }
        })
    );
    assert_eq!(
        refused(|d| assert!(d.remove_style(b"Song"))),
        [UnsupportedEdit::IncludedStyleRemoved {
            name: "Song".to_owned()
        }]
    );
    assert_eq!(
        refused(|d| {
            let first = line_of(d, "b2b3c4d5", 0).id;
            let second = line_of(d, "c2b3c4d5", 0).id;
            assert!(d.move_line(second, Some(first)));
        }),
        [UnsupportedEdit::IncludedLinesMoved]
    );
}

#[test]
fn an_edit_keeps_what_the_document_cant_show() {
    let includes = MemoryIncludes(HashMap::from([("op.hss", OP)]));
    let mut doc = open(EPISODE, &includes);
    let mut fields = style_fields(&doc, 2);
    fields[0] = b"Board".to_vec();
    fields[2] = b"51".to_vec();
    assert!(doc.edit_style(2, fields));
    change(&mut doc, "p7d4n2ce", |l| {
        l.style = b"Board".as_slice().into();
    });
    change(&mut doc, "k3m5x2qa", |l| l.text = b"Hm?".to_vec());
    assert!(doc.set_project_garbage(b"Audio File", b"/home/me/ep04.flac".to_vec()));

    let save = encode(&doc).unwrap();
    assert_eq!(save.local_paths.len(), 1);
    assert_eq!(save.local_paths[0].key, "Audio File");
    assert_eq!(save.local_paths[0].path, "/home/me/ep04.flac");
    assert!(!String::from_utf8_lossy(&save.bytes).contains("/home/me"));

    let hana = line_of(&doc, "p7d4n2ce", 0);
    assert_eq!(text(&hana.text), "どこへ行くの？");
    assert_eq!(text(hana.translation()), "To the shrine.");
    let hss = parse_hss(&save.bytes).document;
    let style = hss
        .blocks
        .iter()
        .find_map(|b| match b {
            HssBlock::Style(s) if s.name == "Board" => Some(s),
            _ => None,
        })
        .unwrap();
    let written = String::from_utf8_lossy(&save.bytes);
    assert!(written.contains("\nsource: どこへ行くの？\n> To the shrine.\n"));
    assert!(written.contains("\ndata: p7d4n2ce _tool e1#3Astrip\ndata: x2b6t7mq _odd zraw\n"));
    assert_eq!(style.srv3.as_deref(), Some("glow - #FFE45C - -"));
    assert_eq!(style.direction, TextDirection::Rtl);
    assert_eq!(style.meta.x_items.len(), 1);
    assert_eq!(style.meta.leading_comments, ["# Signs read right to left."]);
    let line = hss
        .blocks
        .iter()
        .find_map(|b| match b {
            HssBlock::Line(l) if l.id.as_str() == "k3m5x2qa" => Some(l),
            _ => None,
        })
        .unwrap();
    assert_eq!(line.speaker.as_deref(), Some("Mika"));
    assert_eq!(line.style, "Default");
}

#[test]
fn scripts_load_from_the_files_folder_and_added_ones_are_kept() {
    let mut doc = open(
        &EPISODE.replace(
            "tools/fx.lua",
            "tools/fx.lua\nautomation: $kara.lua\nautomation: old~1.lua",
        ),
        &MemoryIncludes(HashMap::from([("op.hss", OP)])),
    );
    let listed = document_scripts_value(&doc).unwrap();
    let paths = script_info_script_paths(&listed, "/subs/ep");
    assert!(paths.contains(&"/subs/ep/tools/fx.lua".to_owned()));
    assert!(!paths.iter().any(|path| path.ends_with("ep/kara.lua")));

    let listed = script_info_with_script(&listed, "~../b.lua");
    assert!(set_document_scripts_value(&mut doc, &listed));
    let written = String::from_utf8(encode(&doc).unwrap().bytes).unwrap();
    let scripts = "automation: tools/fx.lua\nautomation: $kara.lua\nautomation: ../b.lua\n";
    assert!(written.contains(scripts), "{written}");
    assert!(written.contains("automation: old~1.lua\n"), "{written}");
}

#[test]
fn includes_stay_inside_the_project() {
    let base = std::env::temp_dir().join(format!("hikari-hss-includes-{}", std::process::id()));
    let project = base.join("show");
    let episode = project.join("ep04/ep04.hss");
    fs::create_dir_all(project.join("ep04")).unwrap();
    fs::create_dir_all(project.join("shared")).unwrap();
    fs::write(project.join("shared/styles.hss"), "shared").unwrap();
    fs::write(base.join("secret.hss"), "secret").unwrap();

    let inside = FsIncludeResolver::new(&episode, Some(&project));
    let alone = FsIncludeResolver::new(&episode, None);
    let elsewhere = FsIncludeResolver::new(&episode, Some(&project.join("shared")));
    assert_eq!(inside.load("../shared/styles.hss").unwrap(), b"shared");
    let assert_outside = |resolver: &FsIncludeResolver, path: &str| {
        assert_eq!(
            resolver.load(path),
            Err(IncludeError::OutsideProject(path.to_owned()))
        );
    };
    assert_outside(&alone, "../shared/styles.hss");
    assert_outside(&elsewhere, "../shared/styles.hss");
    assert_outside(&inside, "../../secret.hss");
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(base.join("secret.hss"), project.join("ep04/link.hss")).unwrap();
        assert_outside(&inside, "link.hss");
    }
    assert_eq!(
        inside.load("../shared"),
        Err(IncludeError::InvalidPath("../shared".to_owned()))
    );
    fs::remove_dir_all(&base).unwrap();
}

#[test]
fn a_style_renamed_and_later_restyled_keeps_what_the_document_cant_show() {
    let includes = MemoryIncludes(HashMap::from([("op.hss", OP)]));
    let mut doc = open(EPISODE, &includes);
    assert!(doc.remove_line(line_of(&doc, "p7d4n2ce", 0).id));
    for (column, value) in [(0, "Board"), (2, "51"), (0, "Notice")] {
        let mut fields = style_fields(&doc, 2);
        fields[column] = value.as_bytes().to_vec();
        assert!(doc.edit_style(2, fields));
        let written = String::from_utf8(encode(&doc).unwrap().bytes).unwrap();
        assert_eq!(written.matches("direction: rtl").count(), 1, "{written}");
    }
}

const GROUPED: &str = "HikariSub Source 1
include: op.hss

[style Default]
font: 72 Gandhi Sans

[group g4h2k7ma] Cold open

@k3m5x2qa 1 2
style: Default
group: g4h2k7ma
> One

@p7d4n2ce 2 3
style: Default
group: g4h2k7ma
> Two

@x2b6t7mq 3 4
style: Default
> Three

[karaoke r6m2q4za] 4 5
style: Default
~ 0 La
translation: Song
";

fn regroup(doc: &mut SubtitleDocument, id: &str, nth: usize, markers: &[GroupMarker]) {
    let mut line = line_of(doc, id, nth);
    let names_one = line.group == GroupMarker::Description;
    line.set_group_markers(markers.to_vec(), names_one);
    assert!(doc.replace_line(SharedLine::new(line)));
}

fn add_group(doc: &mut SubtitleDocument, after: LineId, name: &str, outer: &[GroupMarker]) {
    let mut line = Line {
        comment: true,
        text: name.as_bytes().to_vec(),
        ..Line::default()
    };
    line.set_group_markers(outer.to_vec(), true);
    assert!(
        doc.insert_line_after(after, &SharedLine::new(line))
            .is_some()
    );
}

fn outline(doc: &SubtitleDocument) -> Vec<String> {
    doc.lines()
        .map(|line| {
            let name = if line.group == GroupMarker::Description {
                "+"
            } else {
                ""
            };
            format!(
                "{}{name}{}",
                "-".repeat(line.group_depth()),
                text(&line.text)
            )
        })
        .collect()
}

const OPENED: GroupMarker = GroupMarker::Opened;

#[test]
fn groups_are_edited_as_the_documents_group_lines() {
    let edits: [(&str, Edit, &[&str]); 7] = [
        (
            "rename",
            |d| change(d, "g4h2k7ma", |l| l.text = b"Opening".to_vec()),
            &["+Opening", "-One", "-Two", "Three", "{\\k100}La", "Song"],
        ),
        (
            "make",
            |d| {
                add_group(d, line_of(d, "p7d4n2ce", 0).id, "Street", &[]);
                regroup(d, "x2b6t7mq", 0, &[OPENED]);
            },
            &[
                "+Cold open",
                "-One",
                "-Two",
                "+Street",
                "-Three",
                "{\\k100}La",
                "Song",
            ],
        ),
        (
            "nest",
            |d| {
                add_group(d, line_of(d, "k3m5x2qa", 0).id, "Signs", &[OPENED]);
                regroup(d, "p7d4n2ce", 0, &[OPENED, OPENED]);
            },
            &[
                "+Cold open",
                "-One",
                "-+Signs",
                "--Two",
                "Three",
                "{\\k100}La",
                "Song",
            ],
        ),
        (
            "move a line out",
            |d| regroup(d, "p7d4n2ce", 0, &[]),
            &["+Cold open", "-One", "Two", "Three", "{\\k100}La", "Song"],
        ),
        (
            "move lines and karaoke in",
            |d| {
                regroup(d, "x2b6t7mq", 0, &[OPENED]);
                regroup(d, "r6m2q4za", 0, &[OPENED]);
                regroup(d, "r6m2q4za", 1, &[OPENED]);
            },
            &[
                "+Cold open",
                "-One",
                "-Two",
                "-Three",
                "-{\\k100}La",
                "-Song",
            ],
        ),
        (
            "ungroup",
            |d| {
                assert!(d.remove_line(line_of(d, "g4h2k7ma", 0).id));
                regroup(d, "k3m5x2qa", 0, &[]);
                regroup(d, "p7d4n2ce", 0, &[]);
            },
            &["One", "Two", "Three", "{\\k100}La", "Song"],
        ),
        (
            "delete the group with its lines",
            |d| {
                for id in ["g4h2k7ma", "k3m5x2qa", "p7d4n2ce"] {
                    assert!(d.remove_line(line_of(d, id, 0).id));
                }
            },
            &["Three", "{\\k100}La", "Song"],
        ),
    ];
    let includes = MemoryIncludes(HashMap::from([("op.hss", OP)]));
    for (name, edit, expected) in edits {
        let mut doc = open(GROUPED, &includes);
        edit(&mut doc);
        let save = encode(&doc).unwrap_or_else(|e| panic!("{name}: {e:?}"));
        let written = String::from_utf8(save.bytes).unwrap();
        let reopened = outline(&open(&written, &includes));
        assert_eq!(reopened[2..], *expected, "{name}\n{written}");
        let groups = expected.iter().filter(|line| line.contains('+')).count();
        assert_eq!(written.matches("[group ").count(), groups, "{name}");
    }
}

const SPLIT: &str = "HikariSub Source 1

[style Default]
font: 72 Gandhi Sans

[group g4h2k7ma] Cold open

[group h5j3m2pb] Signs
parent: g4h2k7ma

@k3m5x2qa 1 2
style: Default
group: h5j3m2pb
> One

@p7d4n2ce 2 3
style: Default
> Between

@x2b6t7mq 3 4
style: Default
group: h5j3m2pb
> Two

@r6m2q4za 4 5
style: Default
group: g4h2k7ma
> Three
";

#[test]
fn the_parts_of_a_split_group_become_one_as_the_saved_file_reads_back() {
    let includes = MemoryIncludes(HashMap::new());
    let together = [
        "+Cold open",
        "-+Signs",
        "--One",
        "--Two",
        "-Three",
        "Between",
    ];
    let by_command = |session: &mut DocumentSession| {
        let split = split_groups(session.document());
        let names: Vec<_> = split.iter().map(|group| group.name.as_str()).collect();
        assert_eq!(names, ["Cold open", "Signs"]);
        move_together(session, "Move together", split[0].header).unwrap();
    };
    let by_hand = |session: &mut DocumentSession| {
        let headers = [0, 1].map(|nth| line_of(session.document(), "g4h2k7ma", nth).id);
        session.set_selection(Selection::single(headers[1]));
        hikari_grid_core::move_lines(session, true, None).unwrap();
        assert_eq!(*session.selection(), Selection::single(headers[0]));
    };
    let edits: [fn(&mut DocumentSession); 2] = [by_command, by_hand];
    for edit in edits {
        let mut session = DocumentSession::new(open(SPLIT, &includes), false);
        edit(&mut session);
        assert_eq!(outline(session.document()), together);
        assert!(split_groups(session.document()).is_empty());

        let written = String::from_utf8(encode(session.document()).unwrap().bytes).unwrap();
        assert_eq!(outline(&open(&written, &includes)), together, "{written}");
        assert!(session.undo());
        let undone = encode(session.document()).unwrap().bytes;
        assert_eq!(String::from_utf8(undone).unwrap(), SPLIT);
    }
}

#[test]
fn folding_a_group_leaves_the_file_as_it_was() {
    let includes = MemoryIncludes(HashMap::from([("op.hss", OP)]));
    let mut doc = open(GROUPED, &includes);
    for id in ["k3m5x2qa", "p7d4n2ce"] {
        regroup(&mut doc, id, 0, &[GroupMarker::Closed]);
    }
    let bytes = encode(&doc).unwrap().bytes;
    assert_eq!(String::from_utf8(bytes).unwrap(), GROUPED);
}

#[test]
fn a_group_change_the_file_cant_hold_refuses_the_save() {
    let edits: [(&str, usize, Edit); 3] = [
        ("x2b6t7mq", 0, |d| {
            assert!(d.remove_line(line_of(d, "g4h2k7ma", 0).id));
            regroup(d, "k3m5x2qa", 0, &[]);
            regroup(d, "p7d4n2ce", 0, &[]);
            regroup(d, "x2b6t7mq", 0, &[OPENED]);
        }),
        ("r6m2q4za", 1, |d| {
            add_group(d, line_of(d, "r6m2q4za", 0).id, "Between", &[]);
            regroup(d, "r6m2q4za", 1, &[OPENED]);
        }),
        ("c2b3c4d5", 0, |d| {
            add_group(d, line_of(d, "b2b3c4d5", 0).id, "Song", &[]);
            regroup(d, "c2b3c4d5", 0, &[OPENED]);
        }),
    ];
    let includes = MemoryIncludes(HashMap::from([("op.hss", OP)]));
    for (id, nth, edit) in edits {
        let mut doc = open(GROUPED, &includes);
        let line = line_of(&doc, id, nth).id;
        edit(&mut doc);
        let Err(HssSaveRefusal::Unsupported(problems)) = encode(&doc) else {
            panic!("{id} saved");
        };
        assert!(
            problems.contains(&UnsupportedEdit::GroupMarkers { line }),
            "{id}: {problems:?}"
        );
    }
}

const TOOLS: &str = "HikariSub Source 1

[style Default]
font: 72 Gandhi Sans
srv3: glow+hard karaoke #FFE45C - -

[style Sign]
font: 48 Gandhi Sans
srv3: bevel - - - -

@k3m5x2qa 1 2
style: Default
> One

[note k6d3m2qa] 12:40.5123
kind: qc
section: Timing
author: Mika
> Flash frame.
> Check it.

# Keep me.
[note m2k4q7za] 13:00
kind: qc
done
> Typo

[note n5r2w6xa]
line: k3m5x2qa
> Not for QC
";

fn info(doc: &SubtitleDocument, prefix: &str) -> Vec<(String, String)> {
    doc.parts()
        .sections
        .iter()
        .filter(|s| s.kind == SectionKind::ScriptInfo)
        .flat_map(|s| s.records.iter())
        .filter_map(|r| match r {
            Record::Property(p) => Some((text(&p.key), text(&p.value))),
            _ => None,
        })
        .filter(|(key, _)| key.starts_with(prefix))
        .collect()
}

fn pairs(expected: &[(&str, &str)]) -> Vec<(String, String)> {
    let owned = |(key, value): &(&str, &str)| ((*key).to_owned(), (*value).to_owned());
    expected.iter().map(owned).collect()
}

#[test]
fn qc_notes_and_srv3_options_are_the_properties_the_tools_read() {
    let none = MemoryIncludes(HashMap::new());
    let mut doc = open(TOOLS, &none);
    assert_eq!(
        info(&doc, "Hikari QC"),
        pairs(&[
            (
                "Hikari QC 1",
                "0:12:40.51,Timing,open,Flash frame.\\NCheck it."
            ),
            ("Hikari QC 2", "0:13:00.00,General,done,Typo"),
        ])
    );
    assert_eq!(
        info(&doc, "Hikari srv3"),
        pairs(&[
            ("Hikari srv3 1", "Default,glow+hard,karaoke,#FFE45C,,"),
            ("Hikari srv3 2", "Sign,bevel,-,,,"),
        ])
    );

    let qc_1 = b"0:12:40.51,Timing,done,Flash frame.\\NCheck it.".to_vec();
    assert!(doc.set_script_info(b"Hikari QC 1", qc_1));
    assert!(doc.set_script_info(b"Hikari QC 3", b"0:14:00.00,Signs,open,New".to_vec()));
    assert!(doc.set_script_info(b"Hikari srv3 1", b"Default,soft,-,,,".to_vec()));
    let mut fields = style_fields(&doc, 1);
    fields[0] = b"Board".to_vec();
    assert!(doc.edit_style(1, fields));

    let written = String::from_utf8(encode(&doc).unwrap().bytes).unwrap();
    let expected = TOOLS
        .replace("srv3: glow+hard karaoke #FFE45C - -", "srv3: soft - - - -")
        .replace("[style Sign]", "[style Board]")
        .replace("12:40.5123", "12:40.512")
        .replace("author: Mika\n", "author: Mika\ndone\n");
    let id = written
        .split_once("] 14:00")
        .and_then(|(before, _)| before.rsplit_once("[note "))
        .map(|(_, id)| id)
        .unwrap();
    let added = format!("\n[note {id}] 14:00\nkind: qc\nsection: Signs\n> New\n");
    assert_eq!(written, format!("{expected}{added}"));
    assert_eq!(encode(&doc).unwrap().bytes, written.as_bytes());

    assert!(doc.remove_script_info(b"Hikari QC 2"));
    let written = String::from_utf8(encode(&doc).unwrap().bytes).unwrap();
    assert!(!written.contains("Typo") && written.contains("Not for QC"));
}

#[test]
fn fonts_and_graphics_are_files_beside_the_hss() {
    let hash = |bytes: &str| attachment_file(AttachmentKind::Font, "", bytes.as_bytes()).sha256;
    let source = format!(
        "HikariSub Source 1\nfont-file: fonts/Old Sans.ttf {}\nfont-file: fonts/gone.ttf {}\n\
         graphic-file: art/logo.png {}\n\n[style Default]\nfont: 72 Old Sans\n",
        hash("old"),
        hash("gone"),
        hash("logo"),
    );
    let includes = MemoryIncludes(HashMap::from([
        ("fonts/Old Sans.ttf", "old"),
        ("art/logo.png", "logo"),
    ]));
    let names = |doc: &SubtitleDocument| -> Vec<(String, String)> {
        attached_files(doc.parts())
            .into_iter()
            .map(|file| (text(&file.name), text(&file.bytes)))
            .collect()
    };
    let mut doc = open(&source, &includes);
    assert_eq!(
        names(&doc),
        pairs(&[("Old Sans.ttf", "old"), ("logo.png", "logo")])
    );
    let missing = HssBinding::of(&doc).unwrap().missing_files();
    assert_eq!(missing.len(), 1);
    assert_eq!(missing[0].path, "fonts/gone.ttf");
    let same = encode(&doc).unwrap();
    assert_eq!(String::from_utf8(same.bytes).unwrap(), source);
    assert_eq!(same.added_files, []);

    assert!(doc.add_attachment(AttachmentKind::Font, b"GONE.ttf", b"other"));
    assert!(doc.add_attachment(AttachmentKind::Font, b"../New.ttf", b"new"));
    assert!(doc.remove_attachment(0));
    let save = encode(&doc).unwrap();
    let (other, new) = (hash("other"), hash("new"));
    let renamed = format!("fonts/GONE-{}.ttf", &other[..8]);
    let written = String::from_utf8(save.bytes).unwrap();
    let expected = source.replace(
        &format!("font-file: fonts/Old Sans.ttf {}\n", hash("old")),
        "",
    );
    let expected = expected.replace(
        "graphic-file:",
        &format!("font-file: {renamed} {other}\nfont-file: fonts/New.ttf {new}\ngraphic-file:"),
    );
    assert_eq!(written, expected);
    let added = |path: &str, bytes: &[u8]| AddedFile {
        path: path.to_owned(),
        bytes: bytes.to_vec(),
    };
    assert_eq!(
        save.added_files,
        [added(&renamed, b"other"), added("fonts/New.ttf", b"new")]
    );

    let mut found = open(&source, &includes);
    assert!(found.add_attachment(AttachmentKind::Font, b"gone.ttf", b"gone"));
    let save = encode(&found).unwrap();
    assert_eq!(String::from_utf8(save.bytes).unwrap(), source);
    assert_eq!(save.added_files, [added("fonts/gone.ttf", b"gone")]);
}
