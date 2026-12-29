use hikari_settings::{Defaults, FileProblem, FileStore, FolderLock, ids};
use hikari_workspace::list_files::{
    ConvertFn, FONT_CATALOGS_FORMAT, FontCatalogItem, ListFile, ListFormat, ListReport, ListWrite,
    SHAPES_FORMAT, ShapeListItem, TAGS_FORMAT, TagListItem, font_catalogs_from_toml,
    font_catalogs_to_toml, list_file_text, parse_legacy_tags, read_legacy_font_catalogs,
    read_legacy_shapes, read_legacy_tags, shapes_from_toml, shapes_to_toml, tags_from_toml,
    tags_to_toml,
};
use hikari_workspace::toml_file::{format_toml_file, parse_toml_file};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::Duration;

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
    unsaved: Arc<Mutex<Vec<PathBuf>>>,
}

impl Reports {
    fn report(&self) -> ListReport {
        let converted = Arc::clone(&self.converted);
        let problems = Arc::clone(&self.problems);
        let replaced = Arc::clone(&self.replaced);
        let unsaved = Arc::clone(&self.unsaved);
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
            unsaved: Some(Arc::new(move |path| {
                unsaved.lock().unwrap().push(path.to_path_buf());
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

fn lock_as_the_settings_store(dir: &TempDir) -> FolderLock {
    FolderLock::try_lock(&dir.root)
        .expect("lock file")
        .expect("lock")
}

#[test]
fn lists_save_after_the_settings_were_written() {
    for kind in ALL_KINDS {
        let spec = spec_of(kind);
        let dir = TempDir::new("after_settings");
        dir.write(spec.legacy, spec.fixture);
        let mut settings = FileStore::open(&dir.root, Defaults::default());
        settings.set(ids::VIDEO_VOLUME, 41).expect("setting");
        assert!(settings.flush());

        let file = open(&dir, &spec, None);
        let changed = edited(kind, &file.read().expect("converted"));
        assert_eq!(file.write(changed.clone()), ListWrite::Written);
        assert_eq!(
            read_all(&dir.at(spec.file)),
            list_file_text(spec.format, changed)
        );
    }
}

#[test]
fn unsaved_edits_are_reported_once_until_a_save_works() {
    let spec = spec_of(Kind::Shapes);
    let dir = TempDir::new("unsaved");
    dir.write(spec.legacy, spec.fixture);
    let reports = Reports::default();
    let file = open(&dir, &spec, Some(&reports));
    file.set_lock_timeout(Duration::ZERO);
    file.set_retry_delay(Duration::from_secs(3600));
    file.set_unsaved_report_delay(Duration::ZERO);
    let items = file.read().expect("converted");
    let path = dir.at(spec.file);

    let held = lock_as_the_settings_store(&dir);
    assert_eq!(file.write(items.clone()), ListWrite::Waiting);
    assert_eq!(file.write(items.clone()), ListWrite::Waiting);
    assert_eq!(
        reports.unsaved.lock().unwrap().as_slice(),
        std::slice::from_ref(&path)
    );
    drop(held);
    assert!(file.flush());

    fs::remove_file(dir.at(".settings.lock")).unwrap();
    fs::create_dir(dir.at(".settings.lock")).unwrap();
    assert_eq!(file.write(items), ListWrite::Failed);
    assert_eq!(*reports.unsaved.lock().unwrap(), [path.clone(), path]);
}

#[test]
fn list_waiting_for_the_lock_is_read() {
    let spec = spec_of(Kind::Tags);
    let dir = TempDir::new("waiting_read");
    let file = open(&dir, &spec, None);
    assert_eq!(
        file.write(tags_to_toml(&parse_legacy_tags(""))),
        ListWrite::Written
    );
    let other = lock_as_the_settings_store(&dir);
    let one = edited(Kind::Tags, &file.read().unwrap());
    assert_eq!(file.write(one.clone()), ListWrite::Waiting);
    assert_eq!(file.read().as_deref(), Some(one.as_slice()));
    drop(other);
    assert!(file.flush());
    assert_eq!(
        open(&dir, &spec, None).read().as_deref(),
        Some(one.as_slice())
    );
}

#[cfg(unix)]
#[test]
fn a_project_list_stays_inside_the_project() {
    let dir = TempDir::new("project_list");
    let (root, outside) = (dir.at("project"), dir.at("outside"));
    fs::create_dir_all(&root).unwrap();
    fs::create_dir_all(outside.join("catalogs")).unwrap();
    fs::write(outside.join("catalogs/fonts.toml"), "not toml [").unwrap();
    std::os::unix::fs::symlink(&outside, root.join(".hikari")).unwrap();
    let path = root.join(".hikari/catalogs/fonts.toml");
    let list = ListFile::in_project(&root, &path, &FONT_CATALOGS_FORMAT, ListReport::default());
    let items = font_catalogs_to_toml(&[FontCatalogItem {
        name: String::from("Anime"),
        fonts: vec![String::from("Arial")],
    }]);
    assert_eq!(list.read(), None);
    assert_eq!(list.write(items.clone()), ListWrite::Failed);
    let left: Vec<_> = fs::read_dir(outside.join("catalogs"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(left, ["fonts.toml"]);

    fs::remove_file(root.join(".hikari")).unwrap();
    assert_eq!(list.write(items.clone()), ListWrite::Written);
    assert_eq!(list.read(), Some(items));
}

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

    let held = lock_as_the_settings_store(&dir);
    let one = edited(Kind::FontCatalogs, &edits.read().unwrap());
    armed.store(true, Ordering::Release);
    assert_eq!(edits.write(one.clone()), ListWrite::Waiting);
    drop(held);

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
