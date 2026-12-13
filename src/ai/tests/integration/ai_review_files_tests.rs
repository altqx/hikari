use hikari_ai::ai_review::{AiReview, KeepFileResult, ReviewDisk};
use std::collections::BTreeMap;

struct FakeDisk {
    files: BTreeMap<String, Vec<u8>>,
    writes: bool,
}

impl Default for FakeDisk {
    fn default() -> Self {
        let mut files = BTreeMap::new();
        files.insert("/p/notes.txt".to_owned(), b"one\ntwo\n".to_vec());
        Self {
            files,
            writes: true,
        }
    }
}

impl ReviewDisk for FakeDisk {
    fn read(&self, path: &str) -> Option<Vec<u8>> {
        self.files.get(path).cloned()
    }

    fn write(&mut self, path: &str, bytes: &[u8]) -> bool {
        if self.writes {
            self.files.insert(path.to_owned(), bytes.to_vec());
        }
        self.writes
    }

    fn remove(&mut self, path: &str) -> bool {
        self.files.remove(path).is_some()
    }
}

struct Fixture {
    disk: FakeDisk,
    review: AiReview,
}

impl Fixture {
    fn new() -> Self {
        Self {
            disk: FakeDisk::default(),
            review: AiReview::new(),
        }
    }

    fn stage(&mut self, path: &str, after: &[u8]) -> u64 {
        let before = self.disk.files.get(path).cloned();
        let shown = path.strip_prefix("/p/").unwrap_or(path);
        self.review
            .stage_file("ai:t1", "AI", path, shown, before, after)
    }
}

// parity: StagedFiles.AStagedFileWaitsAndTheDiskStaysUntilKept
#[test]
fn a_staged_file_waits_and_the_disk_stays_until_kept() {
    let mut f = Fixture::new();
    let id = f.stage("/p/notes.txt", b"one\n2\n");
    assert_eq!(f.disk.files["/p/notes.txt"], b"one\ntwo\n");
    assert_eq!(f.review.pending_files().len(), 1);
    assert_eq!(f.review.staged("/p/notes.txt"), Some(&b"one\n2\n"[..]));
    assert_eq!(
        f.review.keep_file(id, &mut f.disk, false),
        KeepFileResult::Kept
    );
    assert_eq!(f.disk.files["/p/notes.txt"], b"one\n2\n");
    assert!(f.review.pending_files().is_empty());
    assert_eq!(f.review.staged("/p/notes.txt"), None);
}

// parity: StagedFiles.UndoDropsTheStagedCopyAndNeverTouchesTheDisk
#[test]
fn undo_drops_the_staged_copy_and_never_touches_the_disk() {
    let mut f = Fixture::new();
    let id = f.stage("/p/new.txt", b"fresh\n");
    f.disk.writes = false;
    assert!(f.review.undo_file(id));
    assert!(!f.disk.files.contains_key("/p/new.txt"));
    assert!(f.review.pending_files().is_empty());
    assert!(!f.review.undo_file(id));
}

// parity: StagedFiles.ALaterWriteReplacesTheRowAndKeepsTheFirstBefore
#[test]
fn a_later_write_replaces_the_row_and_keeps_the_first_before() {
    let mut f = Fixture::new();
    f.stage("/p/notes.txt", b"a\n");
    let second = f.stage("/p/notes.txt", b"b\n");
    let pending = f.review.pending_files();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].id, second);
    assert_eq!(pending[0].before.as_deref(), Some(&b"one\ntwo\n"[..]));
    assert_eq!(f.review.staged("/p/notes.txt"), Some(&b"b\n"[..]));
}

// parity: StagedFiles.KeepAsksFirstWhenTheFileChangedOnDisk
#[test]
fn keep_asks_first_when_the_file_changed_on_disk() {
    let mut f = Fixture::new();
    let id = f.stage("/p/notes.txt", b"ai\n");
    f.disk
        .files
        .insert("/p/notes.txt".to_owned(), b"user\n".to_vec());
    let file = f.review.file(id).unwrap().clone();
    assert!(f.review.changed_on_disk(&file, &f.disk));
    assert_eq!(
        f.review.keep_file(id, &mut f.disk, false),
        KeepFileResult::ChangedOnDisk
    );
    assert_eq!(f.disk.files["/p/notes.txt"], b"user\n");
    assert_eq!(
        f.review.keep_file(id, &mut f.disk, true),
        KeepFileResult::Kept
    );
    assert_eq!(f.disk.files["/p/notes.txt"], b"ai\n");
}

// parity: StagedFiles.KeepAllAndUndoAll
#[test]
fn keep_all_and_undo_all() {
    let mut f = Fixture::new();
    f.stage("/p/notes.txt", b"x\n");
    f.stage("/p/b.txt", b"b\n");
    f.disk
        .files
        .insert("/p/notes.txt".to_owned(), b"user\n".to_vec());
    assert_eq!(
        f.review.keep_all_files(&mut f.disk, false),
        vec!["/p/notes.txt".to_owned()]
    );
    assert_eq!(f.disk.files["/p/b.txt"], b"b\n");
    assert_eq!(f.review.pending_files().len(), 1);
    f.review.undo_all_files();
    assert!(f.review.pending_files().is_empty());
    assert_eq!(f.disk.files["/p/notes.txt"], b"user\n");
}

// parity: StagedFiles.FilesJoinTheCallersOpenTurn
#[test]
fn files_join_the_callers_open_turn() {
    let mut f = Fixture::new();
    let turn = f.review.begin_turn("ai:t1", "Fix the notes", 0);
    f.stage("/p/notes.txt", b"x\n");
    assert_eq!(f.review.pending_files()[0].turn, turn);
    f.review
        .stage_file("ai:t2", "Other", "/p/c.txt", "c.txt", None, b"c\n");
    assert_ne!(f.review.pending_files().last().unwrap().turn, turn);
}

// parity: StagedFiles.RestoreLeavesAKeptFileTheUserChangedSinceUnlessForced
#[test]
fn restore_leaves_a_kept_file_the_user_changed_since_unless_forced() {
    let mut f = Fixture::new();
    let first = f.review.begin_turn("ai:t1", "One", 0);
    let notes_id = f.stage("/p/notes.txt", b"kept\n");
    assert_eq!(
        f.review.keep_file(notes_id, &mut f.disk, false),
        KeepFileResult::Kept
    );
    f.disk
        .files
        .insert("/p/notes.txt".to_owned(), b"user\n".to_vec());
    assert_eq!(
        f.review.checkpoint_files(first, &f.disk).changed_since,
        vec!["/p/notes.txt".to_owned()]
    );
    assert_eq!(
        f.review.restore_files(first, &mut f.disk, false),
        vec!["/p/notes.txt".to_owned()]
    );
    assert_eq!(f.disk.files["/p/notes.txt"], b"user\n");
    assert!(f.review.restore_files(first, &mut f.disk, true).is_empty());
    assert_eq!(f.disk.files["/p/notes.txt"], b"one\ntwo\n");
}

// parity: StagedFiles.RestoringALaterTurnBringsBackTheEarlierStagedCopy
#[test]
fn restoring_a_later_turn_brings_back_the_earlier_staged_copy() {
    let mut f = Fixture::new();
    f.review.begin_turn("ai:t1", "One", 0);
    f.stage("/p/notes.txt", b"first\n");
    let second = f.review.begin_turn("ai:t1", "Two", 0);
    f.stage("/p/notes.txt", b"second\n");
    f.review.restore_files(second, &mut f.disk, false);
    assert_eq!(f.review.staged("/p/notes.txt"), Some(&b"first\n"[..]));
    assert_eq!(f.disk.files["/p/notes.txt"], b"one\ntwo\n");
}
