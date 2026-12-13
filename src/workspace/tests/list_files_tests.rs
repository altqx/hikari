use hikari_settings::FileProblem;
use hikari_workspace::file_write_queue::FileWriteQueue;
use hikari_workspace::list_files::{
    ConvertFn, FONT_CATALOGS_FORMAT, FolderLock, FontCatalogItem, ListFile, ListFormat, ListReport,
    ListWrite, SHAPES_FORMAT, ShapeListItem, TAGS_FORMAT, TagListItem, default_shape_list_items,
    default_tag_list_items, font_catalogs_from_text, font_catalogs_from_toml,
    font_catalogs_to_toml, list_file_text, read_legacy_font_catalogs, read_legacy_shapes,
    read_legacy_tags, shapes_from_toml, shapes_to_toml, tags_from_toml, tags_to_toml,
};
use hikari_workspace::toml_file::{format_toml_file, parse_toml_file};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

const SHAPES_FIXTURE: &str = "\u{FEFF}Shape: box; m 0 0 l 100 0 100 100 0 100; 0; 0\n\
Shape: Kółko; m 50 0 b 77 0 100 22 100 50; 1; 1\n\
Shape: thin; m 0 0 l 10 0 10 100; 2; 0\n\
Shape: odd; m 0 0 l 1 1; 7; 0\n";

const TAGS_FIXTURE: &str = "\u{FEFF}HYDRA2.0\n\
Tag: blur, blur, 0.000000, 100.000000, 0.000000, 0.500000, 1, 0, 1\n\
Tag: Kolor 1, 1c, 0.000000, 255.000000, 255.000000, 1.000000, 0, 0, 0, 128.000000, 64.000000\n\
Tag: Fade, fad, 0.000000, 10000.000000, 200.000000, 10.000000, 0, 2, 7, 300.000000\n\
Tag: Tenth, fsp, -10.000000, 10.000000, 0.100000, 0.100000, 2, 1, 3\n";

const FONT_CATALOGS_FIXTURE: &str = "\u{FEFF}Anime={\r\n\
\tArial\r\n\
\tGandhi Sans\r\n\
\tŁódź Sans\r\n\
}\r\n\
Napisy={\r\n\
\tVerdana\r\n\
\tTimes New Roman\r\n\
}\r\n\
Ąęść={\r\n\
\tComic Sans MS\r\n\
}\r\n";

struct TempDir {
    root: PathBuf,
}

impl TempDir {
    fn new(name: &str) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "hikari-list-files-{name}-{}-{id}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).expect("create temp dir");
        Self { root }
    }

    fn at(&self, rel: &str) -> PathBuf {
        self.root.join(rel)
    }

    fn write(&self, rel: &str, bytes: impl AsRef<[u8]>) -> PathBuf {
        let path = self.at(rel);
        fs::write(&path, bytes).expect("write file");
        path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[derive(Clone, Copy)]
enum Kind {
    Shapes,
    Tags,
    FontCatalogs,
}

const ALL_KINDS: [Kind; 3] = [Kind::Shapes, Kind::Tags, Kind::FontCatalogs];

struct ListSpec {
    file: &'static str,
    legacy: &'static str,
    fixture: &'static str,
    format: &'static ListFormat,
    convert: ConvertFn,
}

fn spec_of(kind: Kind) -> ListSpec {
    match kind {
        Kind::Shapes => ListSpec {
            file: "shapes.toml",
            legacy: "ShapesSettings.txt",
            fixture: SHAPES_FIXTURE,
            format: &SHAPES_FORMAT,
            convert: Arc::new(|legacy| read_legacy_shapes(legacy).map(|s| shapes_to_toml(&s))),
        },
        Kind::Tags => ListSpec {
            file: "tags.toml",
            legacy: "AllTagsSettings.txt",
            fixture: TAGS_FIXTURE,
            format: &TAGS_FORMAT,
            convert: Arc::new(|legacy| read_legacy_tags(legacy).map(|t| tags_to_toml(&t))),
        },
        Kind::FontCatalogs => ListSpec {
            file: "fonts.toml",
            legacy: "FontCatalogs.txt",
            fixture: FONT_CATALOGS_FIXTURE,
            format: &FONT_CATALOGS_FORMAT,
            convert: Arc::new(|legacy| {
                read_legacy_font_catalogs(legacy).map(|c| font_catalogs_to_toml(&c))
            }),
        },
    }
}

#[derive(Default)]
struct Reports {
    converted: Arc<Mutex<Vec<String>>>,
    problems: Arc<Mutex<Vec<FileProblem>>>,
    replaced: Arc<Mutex<Vec<FileProblem>>>,
}

impl Reports {
    fn report(&self) -> ListReport {
        let converted = Arc::clone(&self.converted);
        let problems = Arc::clone(&self.problems);
        let replaced = Arc::clone(&self.replaced);
        ListReport {
            converted: Some(Arc::new(move |legacy, file| {
                let entry = format!(
                    "{} -> {}",
                    legacy.file_name().unwrap().to_string_lossy(),
                    file.file_name().unwrap().to_string_lossy()
                );
                converted.lock().unwrap().push(entry);
            })),
            problem: Some(Arc::new(move |problem| {
                problems.lock().unwrap().push(problem.clone());
            })),
            replaced: Some(Arc::new(move |problem| {
                replaced.lock().unwrap().push(problem.clone());
            })),
        }
    }
}

fn open(dir: &TempDir, spec: &ListSpec, reports: Option<&Reports>) -> Arc<ListFile> {
    let file = ListFile::new(
        dir.at(spec.file),
        Some(dir.at(spec.legacy)),
        spec.format,
        Some(Arc::clone(&spec.convert)),
        reports.map(Reports::report).unwrap_or_default(),
    );
    file.set_lock_timeout(Duration::from_millis(40));
    file.set_retry_delay(Duration::from_millis(25));
    file
}

fn same_as_legacy(kind: Kind, legacy: &Path, items: &[toml::Value]) -> bool {
    match kind {
        Kind::Shapes => shapes_from_toml(items).ok() == read_legacy_shapes(legacy),
        Kind::Tags => tags_from_toml(items).ok() == read_legacy_tags(legacy),
        Kind::FontCatalogs => {
            font_catalogs_from_toml(items).ok() == read_legacy_font_catalogs(legacy)
        }
    }
}

fn edited(kind: Kind, items: &[toml::Value]) -> Vec<toml::Value> {
    match kind {
        Kind::Shapes => {
            let mut shapes = shapes_from_toml(items).unwrap();
            shapes[0].mode = ShapeListItem::ONLY_SCALE_X;
            shapes.push(ShapeListItem {
                name: String::from("Trójkąt"),
                shape: String::from("m 0 0 l 50 100 100 0"),
                mode: ShapeListItem::BOTH_SCALE_X,
                scaling_mode: ShapeListItem::CHANGE_SCALE,
            });
            shapes_to_toml(&shapes)
        }
        Kind::Tags => {
            let mut tags = tags_from_toml(items).unwrap();
            tags[0].step = 2.0;
            tags.push(TagListItem {
                name: String::from("Alpha"),
                tag: String::from("alpha"),
                range_min: 0.0,
                range_max: 255.0,
                step: 1.0,
                values: [128.0, 0.0, 0.0, 0.0],
                digits_after_dot: 0,
                mode: 1,
                tag_mode: 1,
                num_of_values: 1,
            });
            tags_to_toml(&tags)
        }
        Kind::FontCatalogs => {
            let mut catalogs = font_catalogs_from_toml(items).unwrap();
            catalogs[0].fonts.push(String::from("Noto Sans"));
            catalogs.push(FontCatalogItem {
                name: String::from("Titles"),
                fonts: vec![String::from("Georgia")],
            });
            font_catalogs_to_toml(&catalogs)
        }
    }
}

fn read_all(path: &Path) -> String {
    fs::read_to_string(path)
        .unwrap_or_else(|err| panic!("failed to read {}: {err}", path.display()))
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut os = path.as_os_str().to_os_string();
    os.push(suffix);
    PathBuf::from(os)
}

// parity: ListFilesTests::legacyFileConvertsOnce
#[test]
fn legacy_file_converts_once() {
    for kind in ALL_KINDS {
        let spec = spec_of(kind);
        let dir = TempDir::new("convert_once");
        let legacy = dir.write(spec.legacy, spec.fixture);
        let expected = dir.write("expected", spec.fixture);

        let reports = Reports::default();
        let file = open(&dir, &spec, Some(&reports));
        let items = file.read().expect("converted items");
        assert_eq!(
            *reports.converted.lock().unwrap(),
            vec![format!("{} -> {}", spec.legacy, spec.file)]
        );
        assert!(reports.problems.lock().unwrap().is_empty());
        assert!(!items.is_empty());
        assert!(same_as_legacy(kind, &expected, &items));
        assert!(!legacy.exists());
        assert_eq!(read_all(&with_suffix(&legacy, ".old")), spec.fixture);
        assert!(read_all(&dir.at(spec.file)).starts_with("version = 1\n"));

        dir.write(spec.legacy, "stale");
        let again = Reports::default();
        let next = open(&dir, &spec, Some(&again));
        let reread = next.read().expect("reread");
        assert!(again.converted.lock().unwrap().is_empty());
        assert!(same_as_legacy(kind, &expected, &reread));
        assert_eq!(read_all(&legacy), "stale");
    }
}

// parity: ListFilesTests::editsRoundTripKeepingUnknownKeys
#[test]
fn edits_round_trip_keeping_unknown_keys() {
    for kind in ALL_KINDS {
        let spec = spec_of(kind);
        let dir = TempDir::new("roundtrip");
        dir.write(spec.legacy, spec.fixture);
        let file = open(&dir, &spec, None);
        let items = file.read().expect("initial read");

        let path = dir.at(spec.file);
        let mut table = parse_toml_file(&read_all(&path), ListFile::VERSION).unwrap();
        table.insert(
            String::from("later"),
            toml::Value::String(String::from("kept")),
        );
        table
            .get_mut(spec.format.array)
            .unwrap()
            .as_array_mut()
            .unwrap()[0]
            .as_table_mut()
            .unwrap()
            .insert(
                String::from("colour"),
                toml::Value::String(String::from("red")),
            );
        fs::write(&path, format_toml_file(&table, ListFile::VERSION)).unwrap();

        let changed = edited(kind, &items);
        assert_eq!(file.write(changed.clone()), ListWrite::Written);
        let back = open(&dir, &spec, None).read().expect("read back");
        assert_eq!(back.len(), changed.len());
        assert!(list_file_text(spec.format, back.clone()).contains("colour = \"red\""));
        let text = read_all(&path);
        assert!(
            text.starts_with("version = 1\n\nlater = \"kept\"\n\n["),
            "unexpected text:\n{text}"
        );
        let mut without_colour = back;
        without_colour[0].as_table_mut().unwrap().remove("colour");
        assert_eq!(
            list_file_text(spec.format, without_colour),
            list_file_text(spec.format, changed)
        );
    }
}

// parity: ListFilesTests::brokenFileIsKeptAside
#[test]
fn broken_file_is_kept_aside() {
    let cases = [
        (
            Kind::Shapes,
            "version = 1\n[[shape]]\nname = \"a\"\nscaling = \"big\"\n",
            4,
        ),
        (
            Kind::Shapes,
            "version = 1\n[[shape]]\nfromCursor = 256\n",
            3,
        ),
        (
            Kind::Tags,
            "version = 1\n[[tag]]\nvalues = [1, 2, 3, 4, 5]\n",
            3,
        ),
        (Kind::Tags, "version = 1\n[[tag]]\nmin = \"0\"\n", 3),
        (Kind::FontCatalogs, "version = 1\ncatalog = 3\n", 2),
        (
            Kind::FontCatalogs,
            "version = 1\n[[catalog]]\nname = \"A\"\nfonts = [\"Arial\", 3]\n",
            4,
        ),
        (Kind::Shapes, "version = 2\n", 0),
        (Kind::Shapes, "[[shape]]\n", 0),
    ];

    for (kind, text, line) in cases {
        let spec = spec_of(kind);
        let dir = TempDir::new("broken");
        let path = dir.write(spec.file, text);
        let broken1 = with_suffix(&path, ".broken");
        let broken2 = with_suffix(&path, ".broken-2");
        fs::write(&broken1, "an earlier one").unwrap();

        let reports = Reports::default();
        let file = open(&dir, &spec, Some(&reports));
        assert!(file.read().is_none());
        let problems = reports.problems.lock().unwrap();
        assert_eq!(problems.len(), 1);
        assert_eq!(problems[0].file, path);
        assert_eq!(problems[0].kept_as.as_deref(), Some(broken2.as_path()));
        assert_eq!(problems[0].failure.line, line);
        assert!(!problems[0].failure.message.is_empty());
        assert_eq!(read_all(&broken2), text);
        assert_eq!(read_all(&broken1), "an earlier one");
        assert!(!path.exists());
        assert_eq!(file.write(Vec::new()), ListWrite::Written);
        assert_eq!(
            read_all(&path),
            format!("version = 1\n\n{} = []\n", spec.format.array)
        );
    }
}

// parity: ListFilesTests::folderInTheFilesPlace
#[test]
fn folder_in_the_files_place() {
    for kind in ALL_KINDS {
        let spec = spec_of(kind);
        let dir = TempDir::new("folder_place");
        let path = dir.at(spec.file);
        fs::create_dir_all(&path).unwrap();
        let reports = Reports::default();
        let file = open(&dir, &spec, Some(&reports));
        assert!(file.read().is_none());
        assert!(file.read().is_none());
        let problems = reports.problems.lock().unwrap();
        assert_eq!(problems.len(), 1);
        assert!(problems[0].kept_as.is_none());
        assert_eq!(file.write(Vec::new()), ListWrite::Failed);
        assert!(path.is_dir());
    }
}

// parity: ListFilesTests::unreadableLegacyFileIsLeft
#[test]
fn unreadable_legacy_file_is_left() {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for kind in ALL_KINDS {
            let spec = spec_of(kind);
            let dir = TempDir::new("unreadable");
            let legacy = dir.write(spec.legacy, spec.fixture);
            let _ = fs::set_permissions(&legacy, fs::Permissions::from_mode(0o000));
            if fs::File::open(&legacy).is_ok() {
                let _ = fs::set_permissions(&legacy, fs::Permissions::from_mode(0o600));
                return;
            }
            let reports = Reports::default();
            let file = open(&dir, &spec, Some(&reports));
            assert!(file.read().is_none());
            assert!(file.read().is_none());
            assert_eq!(reports.problems.lock().unwrap().len(), 1);
            assert_eq!(reports.problems.lock().unwrap()[0].file, legacy);
            assert!(reports.converted.lock().unwrap().is_empty());
            assert_eq!(file.write(Vec::new()), ListWrite::Failed);
            fs::set_permissions(&legacy, fs::Permissions::from_mode(0o600)).unwrap();
            assert!(!dir.at(spec.file).exists());
            assert!(!with_suffix(&legacy, ".old").exists());
            assert!(open(&dir, &spec, None).read().is_some());
            assert!(with_suffix(&legacy, ".old").exists());
        }
    }
}

// parity: ListFilesTests::permissionsCarryOver
#[test]
fn permissions_carry_over() {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let spec = spec_of(Kind::Shapes);
        let dir = TempDir::new("perms");
        let legacy = dir.write(spec.legacy, spec.fixture);
        fs::set_permissions(&legacy, fs::Permissions::from_mode(0o600)).unwrap();
        let file = open(&dir, &spec, None);
        let items = file.read().expect("converted");
        let path = dir.at(spec.file);
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).unwrap();
        assert_eq!(file.write(items), ListWrite::Written);
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o640
        );
    }
}

// parity: ListFilesTests::lockedFolderIsWrittenLater
#[test]
fn locked_folder_is_written_later() {
    let spec = spec_of(Kind::Shapes);
    let dir = TempDir::new("locked_later");
    let file = open(&dir, &spec, None);
    let other = FolderLock::try_lock(dir.at(".settings.lock"), Duration::ZERO).expect("lock");
    let shapes = shapes_to_toml(&default_shape_list_items());
    assert_eq!(file.write(shapes.clone()), ListWrite::Waiting);
    let path = dir.at(spec.file);
    assert!(!path.exists());
    assert!(!file.flush());
    other.unlock();

    let deadline = Instant::now() + Duration::from_secs(5);
    while !path.exists() {
        assert!(Instant::now() < deadline);
        thread::sleep(Duration::from_millis(10));
    }
    assert!(file.flush());
    assert_eq!(open(&dir, &spec, None).read().unwrap().len(), shapes.len());
}

// parity: ListFilesTests::listWaitingForTheLockIsRead
#[test]
fn list_waiting_for_the_lock_is_read() {
    let spec = spec_of(Kind::Tags);
    let dir = TempDir::new("waiting_read");
    let file = open(&dir, &spec, None);
    assert_eq!(
        file.write(tags_to_toml(&default_tag_list_items())),
        ListWrite::Written
    );
    let other = FolderLock::try_lock(dir.at(".settings.lock"), Duration::ZERO).expect("lock");
    let one = edited(Kind::Tags, &file.read().unwrap());
    assert_eq!(file.write(one.clone()), ListWrite::Waiting);
    assert_eq!(file.read().as_deref(), Some(one.as_slice()));
    other.unlock();
    assert!(file.flush());
    assert_eq!(
        open(&dir, &spec, None).read().as_deref(),
        Some(one.as_slice())
    );
}

// parity: ListFilesTests::conversionWaitsForTheLock
#[test]
fn conversion_waits_for_the_lock() {
    for kind in ALL_KINDS {
        let spec = spec_of(kind);
        let dir = TempDir::new("conv_lock");
        let legacy = dir.write(spec.legacy, spec.fixture);
        let reports = Reports::default();
        let file = open(&dir, &spec, Some(&reports));
        let other = FolderLock::try_lock(dir.at(".settings.lock"), Duration::ZERO).expect("lock");
        let waiting = file.read().expect("fallback read");
        assert!(same_as_legacy(kind, &legacy, &waiting));
        assert!(legacy.exists());
        assert!(!with_suffix(&legacy, ".old").exists());
        assert!(!dir.at(spec.file).exists());
        assert!(reports.converted.lock().unwrap().is_empty());
        other.unlock();

        let items = file.read().expect("converted after unlock");
        assert!(same_as_legacy(kind, &with_suffix(&legacy, ".old"), &items));
        assert_eq!(reports.converted.lock().unwrap().len(), 1);
        assert!(reports.problems.lock().unwrap().is_empty());

        let later = TempDir::new("conv_lock_later");
        let later_legacy = later.write(spec.legacy, spec.fixture);
        let edits = open(&later, &spec, None);
        let held = FolderLock::try_lock(later.at(".settings.lock"), Duration::ZERO).expect("lock");
        let one = edited(kind, &edits.read().unwrap());
        assert_eq!(edits.write(one.clone()), ListWrite::Waiting);
        held.unlock();
        assert!(edits.flush());
        assert_eq!(read_all(&with_suffix(&later_legacy, ".old")), spec.fixture);
        assert!(!later_legacy.exists());
        assert_eq!(
            open(&later, &spec, None).read().as_deref(),
            Some(one.as_slice())
        );
    }
}

// parity: ListFilesTests::brokenFileFoundAtWritingIsKeptAside
#[test]
fn broken_file_found_at_writing_is_kept_aside() {
    let spec = spec_of(Kind::FontCatalogs);
    let dir = TempDir::new("broken_at_write");
    let path = dir.write(spec.file, "version = 2\n");
    let reports = Reports::default();
    let file = open(&dir, &spec, Some(&reports));
    let catalogs = font_catalogs_to_toml(&[FontCatalogItem {
        name: String::from("A"),
        fonts: vec![String::from("Arial")],
    }]);
    assert_eq!(file.write(catalogs.clone()), ListWrite::Written);
    assert!(reports.problems.lock().unwrap().is_empty());
    let replaced = reports.replaced.lock().unwrap();
    assert_eq!(replaced.len(), 1);
    let broken = with_suffix(&path, ".broken");
    assert_eq!(replaced[0].kept_as.as_deref(), Some(broken.as_path()));
    assert_eq!(read_all(&broken), "version = 2\n");
    assert_eq!(
        open(&dir, &spec, None).read().as_deref(),
        Some(catalogs.as_slice())
    );
}

// parity: ListFilesTests::aBackgroundWriteMergesWithoutStallingTheEventLoop
#[test]
fn a_background_write_merges_without_stalling_the_event_loop() {
    let spec = spec_of(Kind::FontCatalogs);
    let dir = TempDir::new("bg_merge");
    dir.write(spec.legacy, spec.fixture);
    let queue = Arc::new(FileWriteQueue::new());
    let file = open(&dir, &spec, None);
    let items = file.read().expect("initial");
    let path = dir.at(spec.file);
    let mut table = parse_toml_file(&read_all(&path), ListFile::VERSION).unwrap();
    table.insert(
        String::from("later"),
        toml::Value::String(String::from("kept")),
    );
    table
        .get_mut(spec.format.array)
        .unwrap()
        .as_array_mut()
        .unwrap()[0]
        .as_table_mut()
        .unwrap()
        .insert(
            String::from("colour"),
            toml::Value::String(String::from("red")),
        );
    fs::write(&path, format_toml_file(&table, ListFile::VERSION)).unwrap();

    queue.set_before_each_write(|| thread::sleep(Duration::from_millis(250)));
    let heard = Arc::new(Mutex::new(Vec::<ListWrite>::new()));
    {
        let heard = Arc::clone(&heard);
        file.write_in_background(Arc::clone(&queue), move |res| {
            heard.lock().unwrap().push(res);
        });
    }
    let changed = edited(Kind::FontCatalogs, &items);
    let took = Instant::now();
    assert_eq!(file.write(changed.clone()), ListWrite::Waiting);
    assert!(took.elapsed() < Duration::from_millis(100));

    let mut ticks = 0usize;
    let deadline = Instant::now() + Duration::from_secs(5);
    while heard.lock().unwrap().is_empty() {
        queue.drain_done();
        ticks += 1;
        assert!(Instant::now() < deadline);
        thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(*heard.lock().unwrap(), vec![ListWrite::Written]);
    assert!(ticks >= 10, "expected ticks >= 10, got {ticks}");
    let text = read_all(&path);
    assert!(text.starts_with("version = 1\n\nlater = \"kept\"\n\n["));
    assert!(text.contains("colour = \"red\""));
    assert_eq!(open(&dir, &spec, None).read().unwrap().len(), changed.len());

    assert_eq!(file.write(items.clone()), ListWrite::Waiting);
    assert!(file.flush());
    assert_eq!(open(&dir, &spec, None).read().unwrap().len(), items.len());
}

// parity: ListFilesTests::aLockedFolderIsWrittenLaterInTheBackground
#[test]
fn a_locked_folder_is_written_later_in_the_background() {
    let spec = spec_of(Kind::Shapes);
    let dir = TempDir::new("bg_locked");
    let queue = Arc::new(FileWriteQueue::new());
    let file = open(&dir, &spec, None);
    let heard = Arc::new(Mutex::new(Vec::<ListWrite>::new()));
    {
        let heard = Arc::clone(&heard);
        file.write_in_background(Arc::clone(&queue), move |res| {
            heard.lock().unwrap().push(res);
        });
    }
    let other = FolderLock::try_lock(dir.at(".settings.lock"), Duration::ZERO).expect("lock");
    let shapes = shapes_to_toml(&default_shape_list_items());
    assert_eq!(file.write(shapes.clone()), ListWrite::Waiting);

    let deadline = Instant::now() + Duration::from_secs(5);
    while heard.lock().unwrap().is_empty() {
        queue.drain_done();
        assert!(Instant::now() < deadline);
        thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(*heard.lock().unwrap(), vec![ListWrite::Waiting]);
    let path = dir.at(spec.file);
    assert!(!path.exists());
    other.unlock();

    let deadline = Instant::now() + Duration::from_secs(5);
    while heard.lock().unwrap().len() < 2 {
        queue.drain_done();
        assert!(Instant::now() < deadline);
        thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(heard.lock().unwrap().last(), Some(&ListWrite::Written));
    assert_eq!(open(&dir, &spec, None).read().unwrap().len(), shapes.len());
}

// parity: ListFilesTests::fieldsAreNamed
#[test]
fn fields_are_named() {
    let shapes = spec_of(Kind::Shapes);
    let dir = TempDir::new("named_shapes");
    dir.write(shapes.legacy, shapes.fixture);
    assert!(open(&dir, &shapes, None).read().is_some());
    let shapes_text = read_all(&dir.at(shapes.file));
    assert!(
        shapes_text.contains(
            "[[shape]]\ndrawing = \"m 0 0 l 100 0 100 100 0 100\"\nfromCursor = \"widthAndHeight\"\nname = \"box\"\nscaling = \"points\"\n"
        ),
        "unexpected shapes:\n{shapes_text}"
    );
    assert!(
        shapes_text
            .contains("fromCursor = \"keepAspectRatio\"\nname = \"Kółko\"\nscaling = \"scale\"")
    );
    assert!(shapes_text.contains("fromCursor = 7\nname = \"odd\""));

    let tags = spec_of(Kind::Tags);
    let dir_tags = TempDir::new("named_tags");
    dir_tags.write(tags.legacy, tags.fixture);
    assert!(open(&dir_tags, &tags, None).read().is_some());
    let tags_text = read_all(&dir_tags.at(tags.file));
    assert!(
        tags_text.contains(
            "[[tag]]\nchange = \"set\"\ndecimals = 1\nmax = 100.0\nmin = 0.0\nname = \"blur\"\n\
             placing = \"cursor\"\nstep = 0.5\ntag = \"blur\"\nvalues = [ 0.0 ]\n"
        ),
        "unexpected tags:\n{tags_text}"
    );
    assert!(tags_text.contains("values = [ 255.0, 128.0, 64.0 ]"));
    assert!(tags_text.contains("change = \"gradientLinesDown\""));
    assert!(tags_text.contains("placing = \"clipAnimation\""));
    assert!(tags_text.contains("step = 0.1"));
}

// parity: ListFilesTests::fontCatalogsFromText
#[test]
fn font_catalogs_from_text_parses_and_rejects_invalid() {
    let toml = font_catalogs_from_text(
        "version = 1\n[[catalog]]\nname = \"A\"\nfonts = [\"Arial\", \"Arial\", \"Ż\"]\n",
    )
    .expect("valid catalogs");
    assert_eq!(toml.len(), 1);
    assert_eq!(toml[0].name, "A");
    assert_eq!(toml[0].fonts, vec!["Arial", "Ż"]);
    assert!(font_catalogs_from_text("version = 1\n").unwrap().is_empty());
    assert!(font_catalogs_from_text(FONT_CATALOGS_FIXTURE).is_none());
    assert!(font_catalogs_from_text("version = 2\n").is_none());
    assert!(font_catalogs_from_text("version = 1\n[[catalog]]\nfonts = 3\n").is_none());
}

#[test]
fn flush_waits_for_synchronous_retry_conversion() {
    let spec = spec_of(Kind::FontCatalogs);
    let dir = TempDir::new("flush_sync_retry");
    let legacy = dir.write(spec.legacy, spec.fixture);

    let armed = Arc::new(AtomicBool::new(false));
    let entered = Arc::new((Mutex::new(false), Condvar::new()));
    let allow_finish = Arc::new((Mutex::new(false), Condvar::new()));

    let armed_cb = Arc::clone(&armed);
    let entered_cb = Arc::clone(&entered);
    let allow_cb = Arc::clone(&allow_finish);
    let inner_convert = Arc::clone(&spec.convert);
    let gated_convert: ConvertFn = Arc::new(move |path| {
        if armed_cb.swap(false, Ordering::AcqRel) {
            {
                let mut flag = entered_cb.0.lock().unwrap();
                *flag = true;
                entered_cb.1.notify_all();
            }
            let guard = allow_cb.0.lock().unwrap();
            let _ = allow_cb
                .1
                .wait_timeout_while(guard, Duration::from_secs(5), |done| !*done);
        }
        inner_convert(path)
    });

    let edits = ListFile::new(
        dir.at(spec.file),
        Some(legacy.clone()),
        spec.format,
        Some(gated_convert),
        ListReport::default(),
    );
    edits.set_lock_timeout(Duration::from_millis(20));
    edits.set_retry_delay(Duration::from_millis(1));

    let held = FolderLock::try_lock(dir.at(".settings.lock"), Duration::ZERO).expect("lock");
    let one = edited(Kind::FontCatalogs, &edits.read().unwrap());
    armed.store(true, Ordering::Release);
    assert_eq!(edits.write(one.clone()), ListWrite::Waiting);
    held.unlock();

    {
        let guard = entered.0.lock().unwrap();
        let (entered_flag, _) = entered
            .1
            .wait_timeout_while(guard, Duration::from_secs(5), |flag| !*flag)
            .unwrap();
        assert!(*entered_flag, "retry timer thread never entered conversion");
    }

    let flush_done = Arc::new((Mutex::new(false), Condvar::new()));
    let flush_done_bg = Arc::clone(&flush_done);
    let edits_bg = Arc::clone(&edits);
    let flusher = thread::spawn(move || {
        let ok = edits_bg.flush();
        let mut flag = flush_done_bg.0.lock().unwrap();
        *flag = true;
        flush_done_bg.1.notify_all();
        ok
    });

    {
        let guard = flush_done.0.lock().unwrap();
        let (done_early, _) = flush_done
            .1
            .wait_timeout_while(guard, Duration::from_millis(50), |flag| !*flag)
            .unwrap();
        let premature = *done_early;
        drop(done_early);
        {
            let mut allow = allow_finish.0.lock().unwrap();
            *allow = true;
            allow_finish.1.notify_all();
        }
        assert!(
            !premature,
            "flush returned while synchronous retry conversion was still running"
        );
    }

    assert!(flusher.join().expect("flush thread panicked"));
    assert_eq!(read_all(&with_suffix(&legacy, ".old")), spec.fixture);
    assert!(!legacy.exists());
    assert_eq!(
        open(&dir, &spec, None).read().as_deref(),
        Some(one.as_slice())
    );
}

#[test]
fn concurrent_background_write_and_flush_never_overlap() {
    let spec = spec_of(Kind::FontCatalogs);
    let dir = TempDir::new("competing_claims");
    let legacy = dir.write(spec.legacy, spec.fixture);

    let bg_entered = Arc::new((Mutex::new(false), Condvar::new()));
    let bg_release = Arc::new((Mutex::new(false), Condvar::new()));
    let active_attempts = Arc::new(AtomicUsize::new(0));
    let max_active = Arc::new(AtomicUsize::new(0));
    let convert_calls = Arc::new(AtomicUsize::new(0));

    let bg_entered_cb = Arc::clone(&bg_entered);
    let bg_release_cb = Arc::clone(&bg_release);
    let active_cb = Arc::clone(&active_attempts);
    let max_cb = Arc::clone(&max_active);
    let calls_cb = Arc::clone(&convert_calls);
    let inner_convert = Arc::clone(&spec.convert);
    let tracked_convert: ConvertFn = Arc::new(move |path| {
        calls_cb.fetch_add(1, Ordering::AcqRel);
        let cur = active_cb.fetch_add(1, Ordering::AcqRel) + 1;
        max_cb.fetch_max(cur, Ordering::AcqRel);
        {
            let mut flag = bg_entered_cb.0.lock().unwrap();
            *flag = true;
            bg_entered_cb.1.notify_all();
        }
        let guard = bg_release_cb.0.lock().unwrap();
        let _ = bg_release_cb
            .1
            .wait_timeout_while(guard, Duration::from_secs(5), |done| !*done);
        let out = inner_convert(path);
        active_cb.fetch_sub(1, Ordering::AcqRel);
        out
    });

    let queue = Arc::new(FileWriteQueue::new());
    let file = ListFile::new(
        dir.at(spec.file),
        Some(legacy.clone()),
        spec.format,
        Some(tracked_convert),
        ListReport::default(),
    );
    file.set_lock_timeout(Duration::from_millis(50));
    file.set_retry_delay(Duration::from_millis(5));
    file.write_in_background(Arc::clone(&queue), |_| {});

    let first = font_catalogs_to_toml(&[FontCatalogItem {
        name: String::from("One"),
        fonts: vec![String::from("Arial")],
    }]);
    let second = font_catalogs_to_toml(&[FontCatalogItem {
        name: String::from("Two"),
        fonts: vec![String::from("Verdana")],
    }]);
    let third = font_catalogs_to_toml(&[FontCatalogItem {
        name: String::from("Three"),
        fonts: vec![String::from("Georgia")],
    }]);

    assert_eq!(file.write(first), ListWrite::Waiting);
    {
        let guard = bg_entered.0.lock().unwrap();
        let (entered, _) = bg_entered
            .1
            .wait_timeout_while(guard, Duration::from_secs(5), |flag| !*flag)
            .unwrap();
        assert!(*entered, "background write never entered conversion");
    }

    assert_eq!(file.write(second), ListWrite::Waiting);

    let file_for_flush = Arc::clone(&file);
    let flusher = thread::spawn(move || file_for_flush.flush());

    let file_for_writer = Arc::clone(&file);
    let third_for_writer = third.clone();
    let writer = thread::spawn(move || file_for_writer.write(third_for_writer));

    thread::sleep(Duration::from_millis(30));
    assert_eq!(
        max_active.load(Ordering::Acquire),
        1,
        "competing write overlapped in-flight background conversion"
    );

    {
        let mut flag = bg_release.0.lock().unwrap();
        *flag = true;
        bg_release.1.notify_all();
    }

    assert!(flusher.join().expect("flusher panicked"));
    let _ = writer.join().expect("writer panicked");
    assert!(file.flush());
    assert_eq!(max_active.load(Ordering::Acquire), 1);
    assert_eq!(convert_calls.load(Ordering::Acquire), 1);
    assert_eq!(read_all(&with_suffix(&legacy, ".old")), spec.fixture);
    assert!(!legacy.exists());
    assert_eq!(
        open(&dir, &spec, None).read().as_deref(),
        Some(third.as_slice())
    );
}

#[test]
fn reentrant_callback_during_flush_does_not_deadlock() {
    let spec = spec_of(Kind::FontCatalogs);
    let dir = TempDir::new("reentrant_flush");
    let legacy = dir.write(spec.legacy, spec.fixture);

    let file_slot: Arc<Mutex<Option<Arc<ListFile>>>> = Arc::new(Mutex::new(None));
    let slot_cb = Arc::clone(&file_slot);
    let callback_ran = Arc::new(AtomicBool::new(false));
    let callback_ran_cb = Arc::clone(&callback_ran);

    let report = ListReport {
        converted: Some(Arc::new(move |_, _| {
            if let Some(file) = slot_cb.lock().unwrap().clone() {
                assert!(file.flush());
                let _ = file.read();
                callback_ran_cb.store(true, Ordering::Release);
            }
        })),
        ..ListReport::default()
    };

    let file = ListFile::new(
        dir.at(spec.file),
        Some(legacy.clone()),
        spec.format,
        Some(Arc::clone(&spec.convert)),
        report,
    );
    file.set_lock_timeout(Duration::from_millis(40));
    file.set_retry_delay(Duration::from_millis(25));
    *file_slot.lock().unwrap() = Some(Arc::clone(&file));

    let items = font_catalogs_to_toml(&[FontCatalogItem {
        name: String::from("Reentrant"),
        fonts: vec![String::from("Arial")],
    }]);
    assert_eq!(file.write(items.clone()), ListWrite::Written);
    assert!(file.flush());
    assert!(callback_ran.load(Ordering::Acquire));
    assert_eq!(read_all(&with_suffix(&legacy, ".old")), spec.fixture);
    assert!(!legacy.exists());
    assert_eq!(
        open(&dir, &spec, None).read().as_deref(),
        Some(items.as_slice())
    );
}
