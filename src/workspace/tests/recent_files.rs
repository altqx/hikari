use hikari_workspace::{OpenKind, RecentFiles, is_missing_local_file, open_kind_of};

// parity: RecentFiles.TheLatestComesFirstWithoutDuplicates
#[test]
fn the_latest_comes_first_without_duplicates() {
    let mut recent = RecentFiles::new();
    recent.add("a.ass", None);
    recent.add("b.ass", None);
    recent.add("a.ass", None);
    recent.add("", None);
    assert_eq!(recent.entries(), ["a.ass", "b.ass"]);
}

// parity: RecentFiles.KeepsTwentyEntries
#[test]
fn keeps_twenty_entries() {
    let mut recent = RecentFiles::new();
    for i in 0..25 {
        recent.add(format!("{i}.ass"), None);
    }
    assert_eq!(recent.entries().len(), RecentFiles::CAPACITY);
    assert_eq!(recent.entries().first().unwrap(), "24.ass");
    assert_eq!(recent.entries().last().unwrap(), "5.ass");
}

// parity: RecentFiles.StoredListsKeepTheirOrder
#[test]
fn stored_lists_keep_their_order() {
    let mut recent = RecentFiles::new();
    recent.set(vec![
        "c.ass".to_owned(),
        "b.ass".to_owned(),
        "c.ass".to_owned(),
        "a.ass".to_owned(),
    ]);
    assert_eq!(recent.entries(), ["c.ass", "b.ass", "a.ass"]);
}

// parity: RecentFiles.PruningDropsWhatIsMissing
#[test]
fn pruning_drops_what_is_missing() {
    let mut recent = RecentFiles::new();
    recent.set(vec!["keep.ass".to_owned(), "gone.ass".to_owned()]);
    assert!(recent.prune(|p| p == "gone.ass"));
    assert_eq!(recent.entries(), ["keep.ass"]);
    assert!(!recent.prune(|_| false));
}

// parity: RecentFiles.RemembersWhenEachWasLastOpened
#[test]
fn remembers_when_each_was_last_opened() {
    let mut recent = RecentFiles::new();
    recent.add("a.ass", Some(1000));
    recent.add("b.ass", Some(2000));
    recent.add("a.ass", Some(3000));
    assert_eq!(recent.entries(), ["a.ass", "b.ass"]);
    assert_eq!(recent.opened("a.ass"), Some(3000));
    assert_eq!(recent.opened("b.ass"), Some(2000));
    recent.add("b.ass", None);
    assert_eq!(recent.opened("b.ass"), None);
    assert_eq!(recent.opened("c.ass"), None);
}

// parity: RecentFiles.OpenedTimesAreStoredBesideTheList
#[test]
fn opened_times_are_stored_beside_the_list() {
    let mut recent = RecentFiles::new();
    recent.add("/subs/with space.ass", Some(1_700_000_000_000));
    recent.add("legacy.ass", None);
    recent.add(r"C:\subs\b.ass", Some(1_700_000_001_000));
    let records = recent.opened_records();
    assert_eq!(
        records,
        vec![
            r"1700000001000 C:\subs\b.ass".to_owned(),
            "1700000000000 /subs/with space.ass".to_owned(),
        ]
    );

    let mut loaded = RecentFiles::new();
    loaded.set(vec![
        r"C:\subs\b.ass".to_owned(),
        "legacy.ass".to_owned(),
        "/subs/with space.ass".to_owned(),
    ]);
    loaded.set_opened_records(&[
        "1700000000000 /subs/with space.ass".to_owned(),
        "garbage".to_owned(),
        "12x /bad.ass".to_owned(),
        "5 /not/listed.ass".to_owned(),
        r"1700000001000 C:\subs\b.ass".to_owned(),
    ]);
    assert_eq!(
        loaded.opened("/subs/with space.ass"),
        Some(1_700_000_000_000)
    );
    assert_eq!(loaded.opened(r"C:\subs\b.ass"), Some(1_700_000_001_000));
    assert_eq!(loaded.opened("legacy.ass"), None);
    assert_eq!(loaded.opened("/not/listed.ass"), None);
    assert_eq!(loaded.opened_records(), records);
}

// parity: RecentFiles.RemovingAnEntryForgetsItsTime
#[test]
fn removing_an_entry_forgets_its_time() {
    let mut recent = RecentFiles::new();
    recent.add("a.ass", Some(1));
    recent.add("b.ass", Some(2));
    assert!(recent.remove("a.ass"));
    assert!(!recent.remove("a.ass"));
    assert_eq!(recent.entries(), ["b.ass"]);
    assert_eq!(recent.opened("a.ass"), None);
    assert_eq!(recent.opened_records(), vec!["2 b.ass".to_owned()]);
}

// parity: RecentFiles.EntriesPastTheCapacityOrPrunedForgetTheirTimes
#[test]
fn entries_past_the_capacity_or_pruned_forget_their_times() {
    let mut recent = RecentFiles::new();
    for i in 0..21 {
        recent.add(format!("{i}.ass"), Some(i));
    }
    assert_eq!(recent.opened("0.ass"), None);
    assert_eq!(recent.opened_records().len(), RecentFiles::CAPACITY);
    recent.prune(|p| p == "20.ass");
    assert_eq!(recent.opened("20.ass"), None);
    assert_eq!(recent.opened_records().len(), RecentFiles::CAPACITY - 1);
}

// parity: RecentFiles.NetworkPathsAreNotChecked
#[test]
fn network_paths_are_not_checked() {
    let exists = |_: &str| false;
    let remote = |drive: char| drive == 'N';
    assert!(!is_missing_local_file(
        r"\\server\share\a.ass",
        exists,
        remote
    ));
    assert!(!is_missing_local_file(r"N:\subs\a.ass", exists, remote));
    assert!(is_missing_local_file(r"C:\subs\a.ass", exists, remote));
    assert!(is_missing_local_file("/home/a.ass", exists, remote));
    assert!(!is_missing_local_file("/home/a.ass", |_| true, remote));
}

// parity: OpenKind.FollowsTheLegacyExtensions
#[test]
fn follows_the_legacy_extensions() {
    for single in [true, false] {
        for s in ["a.ass", "a.SSA", "a.srt", "a.sub", "a.txt"] {
            assert_eq!(open_kind_of(s, single, &[]), OpenKind::Subtitles, "{s}");
        }
        for s in ["a.lrc", "a.TTML", "a.krc", "a.QRC", "a.ytt", "a.SRV3"] {
            assert_eq!(open_kind_of(s, single, &[]), OpenKind::Subtitles, "{s}");
        }
        for s in ["a.lua", "a.Moon"] {
            assert_eq!(open_kind_of(s, single, &[]), OpenKind::Script, "{s}");
        }
        for s in ["a.exe", "a.ZIP", "a.rar", "a.7z"] {
            assert_eq!(open_kind_of(s, single, &[]), OpenKind::Refused, "{s}");
        }
        for s in ["a.mkv", "a.mp4", "a.wav", "noextension"] {
            assert_eq!(open_kind_of(s, single, &[]), OpenKind::Video, "{s}");
        }
    }
}

// parity: OpenKind.ASessionFileOpensAloneAsASession
#[test]
fn a_session_file_opens_alone_as_a_session() {
    for s in ["a.hksession", "a.HKSession", "a.kls"] {
        assert_eq!(open_kind_of(s, true, &[]), OpenKind::Session, "{s}");
        assert_eq!(open_kind_of(s, false, &[]), OpenKind::Refused, "{s}");
    }
}

// parity: OpenKind.KeyframesOnlyWhenOpeningOneFile
#[test]
fn keyframes_only_when_opening_one_file() {
    for s in ["a.pass", "a.stats", "a.log", "a_keyframes.txt"] {
        assert_eq!(open_kind_of(s, true, &[]), OpenKind::Keyframes, "{s}");
    }
    assert_eq!(open_kind_of("a.pass", false, &[]), OpenKind::Video);
    assert_eq!(
        open_kind_of("a_keyframes.txt", false, &[]),
        OpenKind::Subtitles
    );
    assert_eq!(
        open_kind_of("a_KEYFRAMES.txt", true, &[]),
        OpenKind::Subtitles
    );
}
