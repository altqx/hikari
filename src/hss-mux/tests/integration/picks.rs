use std::collections::{BTreeMap, HashMap};

use hikari_hss::{
    IncludeError, IncludeLimits, IncludeResolver, encode_hss, parse_hss, resolve_includes,
};
use hikari_hss_mux::{PicksRefusal, picks_of, picks_with_includes, set_picks};
use hikari_matroska::mux::ChapterSourceChoice;
use hikari_matroska::mux::picks::{AttachmentPicks, MuxPicks, TrackPicks};

const FILE: &str = "HikariSub Source 1
seed: q4m7d2xa
language: en

[style Default]
font: 72 Gandhi Sans

@aaaaaaaa 1 2
style: Default
> Hello

# The raws are on the big disk.
[mux]
source: ../raws/ep04.mkv
x-note: keep

[mux-track source audio ja]
name: Japanese
# Half a frame.
delay: -0:00.040
cropping: 0,1,0,1

[mux-attachment cover.jpg]
description: Cover

[plugin org.example.tool]
a: 1
";

#[test]
fn new_choices_go_in_the_mux_blocks_and_leave_the_rest_of_the_file() {
    let mut file = parse_hss(FILE.as_bytes()).document;
    let mut picks = picks_of(&file);
    assert_eq!(picks.source.as_deref(), Some("../raws/ep04.mkv"));
    assert_eq!(picks.track[0].delay_ms, Some(-40));
    assert_eq!(picks.track[0].properties["cropping"], "0,1,0,1");
    set_picks(&mut file, &picks).unwrap();
    assert_eq!(encode_hss(&file), FILE.as_bytes());

    picks.title = Some("{title} – {episode}".into());
    picks.chapters = Some(ChapterSourceChoice::Hss);
    picks.track[0].name = None;
    picks.track.insert(
        0,
        TrackPicks {
            key: "source subtitles en".into(),
            drop: true,
            ..TrackPicks::default()
        },
    );
    set_picks(&mut file, &picks).unwrap();
    let written = String::from_utf8(encode_hss(&file)).unwrap();
    assert_eq!(picks_of(&parse_hss(written.as_bytes()).document), picks);
    let (before, after) = FILE.split_once("# The raws").unwrap();
    assert!(written.starts_with(before));
    assert!(written.ends_with(&after[after.find("[mux-attachment").unwrap()..]));
    for kept in ["# The raws are", "x-note: keep", "# Half a frame."] {
        assert!(written.contains(kept), "{kept}");
    }

    let two_lines = MuxPicks {
        title: Some("One\n[mux-track this]".into()),
        ..picks
    };
    let before = encode_hss(&file);
    let refused = set_picks(&mut file, &two_lines);
    assert_eq!(refused, Err(PicksRefusal::NotKept));
    assert_eq!(encode_hss(&file), before);
}

#[test]
fn no_block_or_comment_goes_away_when_choices_are_written() {
    let text = "HikariSub Source 1

# The raws are on the big disk.
[mux]
# The first half.
append: ../raws/ep04b.mkv
# The credits.
append: ../raws/ep04c.mkv
# Kana asked for this title.
title: Four
x-note: keep

# Ask before dropping this one.
[mux-track source audio de]
# Measured twice.
delay: -0:00.0405
later-notes:
  first line
  second line

[mux-attachment cover.jpg]
description: Cover

# From the fan disc.
[mux-track extra/more.mka#1]
name: More
later-field: 7

[mux-track source audio ja]
";
    let mut file = parse_hss(text.as_bytes()).document;
    let track = |key: &str, name: Option<&str>| TrackPicks {
        key: key.into(),
        name: name.map(str::to_owned),
        ..TrackPicks::default()
    };
    let picks = MuxPicks {
        append: vec!["../raws/ep04b.mkv".into()],
        track: vec![
            track("source audio ja", None),
            track("this", Some("English")),
            TrackPicks {
                properties: BTreeMap::from([("later-notes".into(), String::new())]),
                ..track("source audio de", None)
            },
        ],
        attachment: picks_of(&file).attachment,
        ..MuxPicks::default()
    };
    set_picks(&mut file, &picks).unwrap();
    let written = String::from_utf8(encode_hss(&file)).unwrap();
    let places: Vec<_> = [
        "# The raws",
        "[mux]",
        "# The first half.\nappend: ../raws/ep04b.mkv",
        "x-note: keep",
        "# The credits.",
        "# Kana asked for this title.",
        "[mux-track source audio ja]",
        "[mux-track this]",
        "[mux-attachment cover.jpg]",
        "# From the fan disc.",
        "[mux-track extra/more.mka#1]",
        "later-field: 7",
        "# Ask before",
        "[mux-track source audio de]",
        "later-notes:\n  first line\n  second line\n",
        "# Measured twice.",
    ]
    .map(|part| {
        written
            .find(part)
            .unwrap_or_else(|| panic!("{part}: {written}"))
    })
    .into();
    assert!(places.is_sorted(), "{written}");
    assert!(!written.contains("title: Four"));

    let mut same = parse_hss(text.as_bytes()).document;
    let mut picks = picks_of(&same);
    picks.track[2].language = Some("ja".into());
    set_picks(&mut same, &picks).unwrap();
    let written = String::from_utf8(encode_hss(&same)).unwrap();
    assert_eq!(written, format!("{text}language: ja\n"));
}

#[test]
fn an_attachment_is_added_changed_and_removed_with_its_own_block_alone() {
    let hash = "ab".repeat(32);
    let text = format!(
        "HikariSub Source 1

# Two covers.
[mux-attachment cover.jpg]
# Scanned by Kana.
description: Cover
file: art/cover.jpg {hash}
x-note: keep

[mux-attachment old.ttf]
drop
"
    );
    let mut file = parse_hss(text.as_bytes()).document;
    let mut picks = picks_of(&file);
    let cover = &mut picks.attachment[0];
    assert_eq!(cover.file.as_deref(), Some("art/cover.jpg"));
    cover.description = None;
    cover.mime = Some("image/jpg".into());
    picks.attachment[1] = AttachmentPicks {
        name: "small_cover.jpg".into(),
        file: Some("art/small.jpg".into()),
        sha256: Some(hash.clone()),
        ..AttachmentPicks::default()
    };
    set_picks(&mut file, &picks).unwrap();
    let written = String::from_utf8(encode_hss(&file)).unwrap();
    let wanted = format!(
        "# Two covers.
[mux-attachment cover.jpg]
file: art/cover.jpg {hash}
mime: image/jpg
x-note: keep
# Scanned by Kana.

[mux-attachment small_cover.jpg]
file: art/small.jpg {hash}
"
    );
    assert!(written.ends_with(&wanted), "{written}");

    picks.attachment[1].sha256 = None;
    assert_eq!(set_picks(&mut file, &picks), Err(PicksRefusal::NotKept));
}

struct Files(HashMap<&'static str, &'static str>);

impl IncludeResolver for Files {
    fn load(&self, path: &str) -> Result<Vec<u8>, IncludeError> {
        let text = self.0.get(path);
        text.map(|text| text.as_bytes().to_vec())
            .ok_or_else(|| IncludeError::NotFound(path.to_owned()))
    }
}

#[test]
fn a_series_gives_choices_with_its_own_paths_and_the_episode_changes_some() {
    let series = "HikariSub Source 1\n\n[mux]\nappend: b.mkv\nglobal-tags: tags.xml\noutput: done/{video}.mkv\n\n\
        [mux-track source audio ja]\nname: Japanese\ntimestamps: ../ja.txt\n\n\
        [mux-track extra/more.mka#1]\nname: More\n\n\
        [mux-attachment cover.jpg]\ndrop\n\n[mux-attachment old.ttf]\ndrop\n";
    let episode = "HikariSub Source 1\ninclude: series/series.hss\n\n\
        [mux-track source audio ja]\nname: 日本語\n\n\
        [mux-track series/extra/more.mka#1]\nlanguage: en\n\n\
        [mux-attachment cover.jpg]\ndescription: Ours\n";
    let files = Files(HashMap::from([("series/series.hss", series)]));
    let episode = parse_hss(episode.as_bytes()).document;
    let limits = IncludeLimits::default();
    let resolved = resolve_includes(&episode, "ep04.hss", &files, limits).unwrap();
    let picks = picks_with_includes(&resolved);
    assert_eq!(picks.append, ["series/b.mkv"]);
    assert_eq!(picks.global_tags.as_deref(), Some("series/tags.xml"));
    assert_eq!(picks.output.as_deref(), Some("done/{video}.mkv"));
    let [ja, more] = &picks.track[..] else {
        panic!("{picks:?}");
    };
    assert_eq!(ja.name.as_deref(), Some("日本語"));
    assert_eq!(ja.timestamps.as_deref(), Some("ja.txt"));
    assert_eq!(more.name.as_deref(), Some("More"));
    assert_eq!(more.language.as_deref(), Some("en"));
    let dropped = picks
        .attachment
        .iter()
        .map(|picks| (&*picks.name, picks.drop));
    assert!(dropped.eq([("cover.jpg", false), ("old.ttf", true)]));
}
