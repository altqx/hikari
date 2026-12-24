use crate::{MemoryIncludes, encode, open};
use hikari_document::{Command, DocumentSession, SubtitleDocument};
use hikari_hss::VideoCheck;
use hikari_hss_session::{VideoDifference, note_first_video, set_video_check, video_difference};
use hikari_subtitle::DocumentTime;
use std::collections::{BTreeSet, HashMap};

const EPISODE: &str = "HikariSub Source 1
# Ours
video: ep04.mkv

@k3m5x2qa 1 2
style: Default
> Hello
";

fn saved(session: &DocumentSession) -> String {
    String::from_utf8(encode(session.document()).unwrap().bytes).unwrap()
}

fn check(frames: u64, fps: &str, ms: i64) -> VideoCheck {
    VideoCheck {
        frames,
        fps: fps.to_owned(),
        duration: DocumentTime::from_microseconds(ms * 1000),
    }
}

#[test]
fn only_a_video_that_really_differs_is_named() {
    let was = check(34_519, "24000/1001", 1_439_730);
    assert_eq!(
        video_difference(&was, &check(34_519, "23.976", 1_439_730)),
        None
    );
    assert_eq!(
        video_difference(&was, &check(34_519, "24000/1001", 1_439_772)),
        None
    );
    assert_eq!(
        video_difference(&was, &check(34_567, "24", 1)),
        Some(VideoDifference::Frames {
            now: 34_567,
            was: 34_519
        })
    );
    let Some(VideoDifference::Rate { now, .. }) =
        video_difference(&was, &check(34_519, "24", 1_438_292))
    else {
        panic!("24 is another rate than 23.976");
    };
    assert_eq!(now, 24.0);
    assert!(matches!(
        video_difference(&was, &check(34_519, "24000/1001", 1_440_730)),
        Some(VideoDifference::Length { .. })
    ));
}

#[test]
fn the_first_video_is_written_by_the_next_save_and_another_one_can_be_undone() {
    let mut session = DocumentSession::new(open(EPISODE, &MemoryIncludes(HashMap::new())), false);
    let (first, other) = (check(100, "25", 4000), check(120, "25", 4800));
    assert!(note_first_video(&mut session, &first));
    assert!(!note_first_video(&mut session, &other));
    assert!(!session.is_dirty() && !session.can_undo());
    let noted = saved(&session);
    assert!(noted.contains("# Ours\nvideo: ep04.mkv\n"), "{noted}");
    assert!(noted.contains("video-check: 100 25 4\n"), "{noted}");

    let revision = session.revision();
    let edit = |document: &mut SubtitleDocument| set_video_check(document, &other);
    let command = Command::new("Use this video", revision, BTreeSet::new(), false, edit);
    session.run(command).unwrap();
    assert!(saved(&session).contains("video-check: 120 25 4.8\n"));
    assert!(session.undo());
    assert_eq!(saved(&session), noted);
}
