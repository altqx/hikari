#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};

use hikari_seams::MediaIndex;
use hikari_video::frame::{VideoDecodeError, VideoOpenStage};
use hikari_video::index_helper::IndexHelper;

#[test]
fn only_a_finished_index_is_kept_when_the_helper_ends_or_is_cancelled() {
    let folder = std::env::temp_dir().join(format!("hikari-index-helper-{}", std::process::id()));
    std::fs::create_dir_all(&folder).expect("folder");
    let kept = folder.join("video.ffindex");
    let helper = IndexHelper::new(PathBuf::from(env!(
        "CARGO_BIN_EXE_hikari-failing-media-helper"
    )));
    let index = |video: &str| {
        let probed = helper.probe(Path::new(video), &mut || true)?;
        let track = probed.first_audio_track();
        probed.index(
            track,
            &|_| Some(kept.clone()),
            &mut |_| false,
            &mut |done, _| done == 0,
        )
    };
    let stage = |failed: Result<MediaIndex, VideoDecodeError>| match failed {
        Err(VideoDecodeError::Open(stage, _)) => stage,
        other => panic!("{other:?}"),
    };

    assert_eq!(stage(index("ends.mkv")), VideoOpenStage::HelperEnded);
    assert!(!kept.exists());
    assert_eq!(stage(index("waits.mkv")), VideoOpenStage::Indexing);
    assert!(!kept.exists());

    let indexed = index("indexed.mkv").expect("a new helper reads the next file");
    assert_eq!(indexed, MediaIndex::saved(kept.clone(), Some(1)));
    drop(indexed);
    assert!(kept.exists());
    std::fs::remove_dir_all(&folder).expect("clean up");
}
