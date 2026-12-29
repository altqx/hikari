use crate::media_reads::MediaReads;
use crate::{Inputs, InstalledFonts};
use hikari_ass::KARA_FROM_KEY;
use hikari_hss::{
    CompileError, CompileOptions, CompiledAssReadBack, EFFECT_FROM_KEY, EffectBlock,
    GeneratedAssLine, GeneratedOutput, GeneratorContext, GeneratorFile, GeneratorProvider,
    GraphBlock, HssBlock, HssDocument, HssId, IncludeResolver, KaraokeBlock, MadePlace,
    MotionBlock, TemplateBlock, compile_to_ass, decode_generated, encode_block, encode_generated,
    encode_hss, include_offset_of, verify_compiled_ass,
};
use hikari_node_effects::{
    GraphTarget, ImageSourcePort, graph_image_paths, hash_image_bytes, parse_graph,
};
use hikari_subtitle::{StyleRecord, TextEncoding};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime};

const MOST_BYTES: u64 = 2 << 30;
const MOST_BYTES_OF_AN_ENTRY: u64 = 256 << 20;
const LEAST_BYTES_ON_DISK: u64 = 4096;
const CHECK_SIZE_AFTER: u64 = 64 << 20;
const MARK_USE_AFTER: Duration = Duration::from_secs(60 * 60);
const LEFT_OVER_AFTER: Duration = Duration::from_secs(24 * 60 * 60);
const ENTRY_MARK: &str = "HikariSub generated lines 2";
const LONGEST_FONT_NAME: usize = 128;
const MOST_BYTES_OF_LUA: u64 = 64 << 20;
const DEEPEST_LUA_FOLDER: usize = 8;
const UNFINISHED: &str = "part";
const TAG_FILE: &str = "CACHEDIR.TAG";
const TAG: &str = "Signature: 8a477f597d28d172789f06886806bc55
# This file is a cache directory tag created by HikariSub.
# For information about cache directory tags see https://bford.info/cachedir/
";

type Digest32 = [u8; 32];
type Lines = Vec<GeneratedAssLine>;
type Made = Result<Option<Lines>, CompileError>;

#[derive(Default)]
struct Hasher(Sha256);

impl Hasher {
    fn part(mut self, bytes: impl AsRef<[u8]>) -> Self {
        let bytes = bytes.as_ref();
        self.0.update((bytes.len() as u64).to_le_bytes());
        self.0.update(bytes);
        self
    }

    fn parts<T: AsRef<[u8]>>(self, parts: impl IntoIterator<Item = T>) -> Self {
        parts.into_iter().fold(self, Self::part)
    }

    fn finish(self) -> Digest32 {
        self.0.finalize().into()
    }
}

fn hex(digest: &Digest32) -> String {
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn lock<T>(shared: &Mutex<T>) -> MutexGuard<'_, T> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Generated Lines on disk, at most 2 GB. What can't be read is made again.
#[derive(Debug)]
pub struct GeneratedCache {
    folder: PathBuf,
    most_bytes: u64,
    since_check: AtomicU64,
}

impl GeneratedCache {
    pub fn new(folder: PathBuf) -> Self {
        Self {
            folder,
            most_bytes: MOST_BYTES,
            since_check: AtomicU64::new(CHECK_SIZE_AFTER),
        }
    }

    fn place(&self, key: &Digest32) -> PathBuf {
        let name = hex(key);
        self.folder.join(&name[..2]).join(&name[2..])
    }

    fn read(&self, key: &Digest32) -> Option<GeneratedOutput> {
        let place = self.place(key);
        let file = File::open(&place).ok()?;
        let meta = file.metadata().ok()?;
        if !meta.is_file() {
            return None;
        }
        let mut bytes = Vec::new();
        let read = (meta.len() <= MOST_BYTES_OF_AN_ENTRY)
            .then(|| file.take(meta.len()).read_to_end(&mut bytes));
        let Some(output) = read.and_then(|_| output_of(key, &bytes)) else {
            let _ = fs::remove_file(&place);
            return None;
        };
        let last_use = meta.modified().ok().and_then(|time| time.elapsed().ok());
        if last_use.is_none_or(|age| age > MARK_USE_AFTER)
            && let Ok(file) = File::options().append(true).open(&place)
        {
            let _ = file.set_modified(SystemTime::now());
        }
        Some(output)
    }

    fn write(&self, key: &Digest32, link_key: &[u8], output: &GeneratedOutput) {
        let entry = entry_of(key, link_key, output);
        let size = entry.len() as u64;
        if size > MOST_BYTES_OF_AN_ENTRY || self.put(&self.place(key), &entry).is_err() {
            return;
        }
        let on_disk = size.max(LEAST_BYTES_ON_DISK);
        if self.since_check.fetch_add(on_disk, Ordering::Relaxed) >= CHECK_SIZE_AFTER {
            self.since_check.store(0, Ordering::Relaxed);
            self.remove_least_used();
        }
    }

    fn put(&self, place: &Path, entry: &[u8]) -> std::io::Result<()> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        fs::create_dir_all(place.parent().unwrap_or(&self.folder))?;
        if let Ok(mut tag) = File::create_new(self.folder.join(TAG_FILE)) {
            tag.write_all(TAG.as_bytes())?;
        }
        let next = NEXT.fetch_add(1, Ordering::Relaxed);
        let unfinished = place.with_extension(format!("{}-{next}.{UNFINISHED}", process::id()));
        let written = fs::write(&unfinished, entry).and_then(|()| fs::rename(&unfinished, place));
        if written.is_err() {
            let _ = fs::remove_file(&unfinished);
        }
        written
    }

    fn remove_least_used(&self) {
        let folders = fs::read_dir(&self.folder).into_iter().flatten().flatten();
        let folders = folders.filter(|folder| {
            folder.file_name().len() == 2 && folder.file_type().is_ok_and(|kind| kind.is_dir())
        });
        let files = folders.flat_map(|folder| fs::read_dir(folder.path()).into_iter().flatten());
        let mut entries = Vec::new();
        for file in files.flatten() {
            let Ok(meta) = file.metadata() else { continue };
            let path = file.path();
            let last_use = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
            let is_unfinished = path.extension().is_some_and(|ending| ending == UNFINISHED);
            if !is_unfinished {
                entries.push((last_use, meta.len().max(LEAST_BYTES_ON_DISK), path));
            } else if last_use.elapsed().is_ok_and(|age| age > LEFT_OVER_AFTER) {
                let _ = fs::remove_file(path);
            }
        }
        let mut total: u64 = entries.iter().map(|(_, size, _)| size).sum();
        if total <= self.most_bytes {
            return;
        }
        entries.sort();
        for (_, size, path) in entries {
            if total <= self.most_bytes / 10 * 9 {
                break;
            }
            if fs::remove_file(path).is_ok() {
                total -= size;
            }
        }
    }
}

fn all_lines(output: &GeneratedOutput) -> impl Iterator<Item = &GeneratedAssLine> {
    output.lines.values().flatten()
}

/// Gives the Lines of `output` their places, which an ASS doesn't have. False when they aren't as many.
fn put_places(output: &mut GeneratedOutput, places: Vec<Option<MadePlace>>) -> bool {
    let is_whole = all_lines(output).count() == places.len();
    let lines = output.lines.values_mut().flatten();
    for (line, place) in lines.zip(places) {
        line.place = place;
    }
    is_whole
}

fn entry_of(key: &Digest32, link_key: &[u8], output: &GeneratedOutput) -> Vec<u8> {
    let sources: Vec<&str> = output.lines.keys().map(HssId::as_str).collect();
    let places: Vec<&Option<MadePlace>> = all_lines(output).map(|line| &line.place).collect();
    let places = serde_json::to_string(&places).unwrap_or_default();
    let mut body = format!("{}\n{places}\n", sources.join(" ")).into_bytes();
    body.extend(encode_generated(output, link_key));
    let digest = hex(&Sha256::digest(&body).into());
    let mut entry = format!("{ENTRY_MARK}\n{}\n{digest}\n", hex(key)).into_bytes();
    entry.extend(body);
    entry
}

fn output_of(key: &Digest32, entry: &[u8]) -> Option<GeneratedOutput> {
    let mut parts = entry.splitn(4, |byte| *byte == b'\n');
    let (mark, named, digest, body) = (parts.next()?, parts.next()?, parts.next()?, parts.next()?);
    let is_whole = mark == ENTRY_MARK.as_bytes()
        && named == hex(key).as_bytes()
        && digest == hex(&Sha256::digest(body).into()).as_bytes();
    if !is_whole {
        return None;
    }
    let mut parts = body.splitn(3, |byte| *byte == b'\n');
    let (sources, places, ass) = (parts.next()?, parts.next()?, parts.next()?);
    let sources = std::str::from_utf8(sources).ok()?;
    let mut output = decode_generated(ass);
    if !put_places(&mut output, serde_json::from_slice(places).ok()?) {
        return None;
    }
    for source in sources.split_whitespace() {
        let source = HssId::parse(source).ok()?;
        output.lines.entry(source).or_default();
    }
    Some(output)
}

/// What [`CachedGenerators`] works with.
#[derive(Clone, Copy)]
pub struct CacheSetup<'a> {
    pub generators: &'a dyn GeneratorProvider,
    pub inputs: &'a Inputs,
    /// The `.hss` the Lines are for, saved or not.
    pub file: &'a Path,
    pub app_version: &'a str,
    /// Which LuaJIT runs the scripts, the same text on every system.
    pub lua_version: &'a str,
    pub fonts: Option<&'a InstalledFonts>,
    /// `None` makes every Line again.
    pub cache: Option<&'a GeneratedCache>,
    pub finished: Option<&'a FinishedLines>,
}

/// Runs a file's generators, unless their Lines for the same input are known already.
///
/// The Lines of an effect or motion block may depend on its source Lines, the header, the styles,
/// `[ass]` data and [`Inputs`]. Templates may also read each other and all karaoke, and a graph all templates,
/// graphs, karaoke, the Lines it can select and the number of the other ones.
pub struct CachedGenerators<'a> {
    setup: CacheSetup<'a>,
    file: Mutex<Option<FileKeys>>,
    whole: Mutex<HashMap<Digest32, WholeRun>>,
    binding: Option<Binding>,
    with_places: Option<HssId>,
}

/// What the keys of one compile start from.
struct FileKeys {
    common: Digest32,
    templates: Digest32,
    blocks: HashMap<HssId, Digest32>,
    images: BTreeMap<HssId, Digest32>,
    graph_effects: BTreeSet<String>,
    changes: HashMap<HssId, Digest32>,
}

/// The entry of a block that runs once for the whole file.
#[derive(Default)]
struct WholeRun {
    output: GeneratedOutput,
    link_key: &'static [u8],
    is_from_beside: bool,
    has_news: bool,
}

impl Drop for CachedGenerators<'_> {
    fn drop(&mut self) {
        let whole = std::mem::take(&mut *lock(&self.whole));
        let Some(cache) = self.setup.cache else {
            return;
        };
        for (key, run) in whole.iter().filter(|(_, run)| run.has_news) {
            cache.write(key, run.link_key, &run.output);
        }
    }
}

impl<'a> CachedGenerators<'a> {
    pub fn new(setup: CacheSetup<'a>) -> Self {
        Self {
            setup,
            file: Mutex::default(),
            whole: Mutex::default(),
            binding: None,
            with_places: None,
        }
    }

    /// Makes the Lines of `source` again when they are known only from a compiled ASS, which doesn't have the places
    /// that a change needs.
    #[must_use]
    pub fn with_places_of(mut self, source: HssId) -> Self {
        self.with_places = Some(source);
        self
    }

    fn outside_digest(&self, file: &GeneratorFile<'_>) -> Digest32 {
        let inputs = self.setup.inputs;
        let mut hasher = Hasher::default()
            .part(self.setup.app_version)
            .part(self.setup.lua_version);
        let reads = MediaReads::of(file, inputs.video_size);
        hasher = match inputs.video_size.filter(|_| reads.video_size) {
            Some((width, height)) => {
                hasher.part([width.to_le_bytes(), height.to_le_bytes()].concat())
            }
            None => hasher.part([]),
        };
        let times = inputs.frame_times.iter().filter(|_| reads.frame_times);
        let times = times.flat_map(|times| times.as_numbers());
        hasher = hasher.part(times.flat_map(i64::to_le_bytes).collect::<Vec<_>>());
        let sound = inputs.services.audio.as_ref();
        hasher = match sound.filter(|_| reads.sound) {
            Some(audio) => hasher.part("sound").part(&audio.identity),
            None => hasher.part([]),
        };
        if let Some(helper) = &inputs.services.templater
            && file.blocks.iter().any(loads_lua_files)
        {
            let folders = helper.include.lines();
            hasher = hasher.parts(folders.flat_map(|folder| lua_files(Path::new(folder))));
        }
        if let Some(fonts) = self.setup.fonts {
            for (family, digest) in fonts.digests(&font_names(file), &written_in(file)) {
                hasher = hasher.part(&family).part(digest);
            }
        }
        hasher.finish()
    }

    fn keys_of(&self, file: &GeneratorFile<'_>, outside: &Digest32) -> FileKeys {
        let header = HssDocument {
            header: file.doc.header.clone(),
            blocks: Vec::new(),
            source: Arc::from([]),
            encoding: TextEncoding::Utf8,
            version: file.doc.version,
            read_only: Vec::new(),
        };
        let styles = file.styles.iter().cloned().map(HssBlock::Style);
        let ass = file.blocks.iter();
        let ass = ass.filter(|block| matches!(block, HssBlock::Ass(_)));
        let common = Hasher::default()
            .part(outside)
            .part(encode_hss(&header))
            .parts(styles.map(|style| encode_block(&style)))
            .parts(ass.map(encode_block))
            .finish();
        let is_read_by_templates =
            |block: &&HssBlock| matches!(block, HssBlock::Template(_) | HssBlock::Karaoke(_));
        let templates = file.blocks.iter().filter(is_read_by_templates);
        let mut own: HashMap<&HssId, Hasher> = HashMap::new();
        for block in file.blocks {
            if let Some(id) = block.id() {
                let known = own.remove(id).unwrap_or_default();
                let known = known.part(encode_block(block));
                own.insert(id, known.part(include_offset_of(block)));
            }
        }
        let own: HashMap<&HssId, Digest32> = own
            .into_iter()
            .map(|(id, hasher)| (id, hasher.finish()))
            .collect();
        let image_source = self.setup.inputs.services.images.as_deref();
        let images: BTreeMap<HssId, Digest32> = file
            .blocks
            .iter()
            .filter_map(|block| match block {
                HssBlock::Graph(graph) => {
                    Some((graph.id.clone(), images_of_graph(graph, image_source)?))
                }
                _ => None,
            })
            .collect();
        let with_what_it_reads = |block: &HssBlock| {
            let id = block.id()?;
            let key = Hasher::default().part(own.get(id)?);
            let key = match block {
                HssBlock::Effect(effect) => {
                    key.parts(effect.sources.iter().filter_map(|id| own.get(id)))
                }
                HssBlock::Graph(graph) => key
                    .part(read_by_graph(graph, file.blocks))
                    .parts(images.get(&graph.id)),
                HssBlock::Motion(_) => key,
                _ => return None,
            };
            Some((id.clone(), key.finish()))
        };
        let graph_effects = file.blocks.iter().filter_map(|block| match block {
            HssBlock::Graph(graph) => Some(effect_of(graph)),
            _ => None,
        });
        let mut changes: HashMap<HssId, Hasher> = HashMap::new();
        for block in file.blocks {
            if let HssBlock::Change(change) = block {
                let known = changes.remove(&change.source).unwrap_or_default();
                changes.insert(change.source.clone(), known.part(encode_block(block)));
            }
        }
        let changes = changes.into_iter();
        FileKeys {
            common,
            changes: changes.map(|(id, hasher)| (id, hasher.finish())).collect(),
            templates: Hasher::default()
                .part("templates")
                .parts(templates.map(encode_block))
                .finish(),
            blocks: file.blocks.iter().filter_map(with_what_it_reads).collect(),
            images,
            graph_effects: graph_effects.collect(),
        }
    }

    fn call<'c>(
        &self,
        made_by: MadeBy<'c>,
        source: &'c HssBlock,
        ctx: &GeneratorContext<'_>,
    ) -> Option<Call<'c>> {
        let file = lock(&self.file);
        let file = file.as_ref()?;
        let block = match made_by {
            MadeBy::Templates(_) => &file.templates,
            MadeBy::Graph(GraphBlock { id, .. }) | MadeBy::EffectOrMotion(id) => {
                file.blocks.get(id)?
            }
        };
        let key = Hasher::default()
            .part(file.common)
            .part([u8::from(ctx.include_sources_for_aegisub)])
            .part(block);
        let key = match made_by {
            MadeBy::EffectOrMotion(_) => key
                .part(ctx.derived_seed.to_le_bytes())
                .part(encode_block(source)),
            MadeBy::Templates(_) | MadeBy::Graph(_) => key,
        };
        let source = source.id()?;
        Some(Call {
            key: key.finish(),
            changes: file.changes.get(source).copied(),
            source,
            made_by,
        })
    }

    /// The key that only this file finds, for Lines that come from beside it and not from a run.
    fn own_key(&self, key: &Digest32) -> Digest32 {
        let file = self.setup.file.as_os_str().as_encoded_bytes();
        Hasher::default()
            .part("beside")
            .part(file)
            .part(key)
            .finish()
    }

    fn known(&self, call: &Call<'_>, ctx: &GeneratorContext<'_>) -> Option<Lines> {
        let cache = self.setup.cache?;
        let must_have_places = self.with_places.as_ref() == Some(call.source);
        let finished = self.setup.finished.filter(|_| !must_have_places);
        let of_finished = || {
            let found = finished.and_then(|finished| finished.of(call))?;
            call.changes_are_in(ctx);
            Some(found)
        };
        let is_enough = |(lines, _): &(Lines, _)| {
            let needs_places = must_have_places || call.changes.is_some();
            !needs_places || lines.iter().all(|line| line.place.is_some())
        };
        let edited = finished.filter(|finished| finished.is_edited);
        let (lines, styles) = edited
            .and_then(|_| of_finished())
            .or_else(|| self.cached(cache, call, call.key, false).filter(is_enough))
            .or_else(of_finished)
            .or_else(|| {
                let beside = self.cached(cache, call, self.own_key(&call.key), true);
                beside.filter(is_enough)
            })?;
        for style in styles {
            ctx.run.add_style(style);
        }
        Some(lines)
    }

    fn cached(
        &self,
        cache: &GeneratedCache,
        call: &Call<'_>,
        place: Digest32,
        is_from_beside: bool,
    ) -> Option<(Lines, Vec<StyleRecord>)> {
        if !call.made_by.is_whole_run() {
            let mut output = cache.read(&place)?;
            return Some((output.lines.remove(call.source)?, output.styles));
        }
        let mut whole = lock(&self.whole);
        let run = whole.entry(call.key).or_default();
        if run.output.lines.is_empty() {
            run.output = cache.read(&place).unwrap_or_default();
            run.is_from_beside = is_from_beside;
        } else if run.is_from_beside != is_from_beside {
            return None;
        }
        let lines = run.output.lines.get(call.source)?.clone();
        Some((lines, run.output.styles.clone()))
    }

    fn keep(&self, call: &Call<'_>, output: GeneratedOutput) {
        let Some(cache) = self.setup.cache else {
            return;
        };
        let link_key = call.made_by.link_key();
        if !call.made_by.is_whole_run() {
            return cache.write(&call.key, link_key, &output);
        }
        let mut whole = lock(&self.whole);
        let run = whole.entry(call.key).or_default();
        if run.is_from_beside {
            *run = WholeRun::default();
        }
        run.link_key = link_key;
        run.has_news = true;
        run.output.lines.extend(output.lines);
        for style in output.styles {
            if run.output.styles.iter().all(|own| own.name != style.name) {
                run.output.styles.push(style);
            }
        }
    }

    fn lines(
        &self,
        call: Option<Call<'_>>,
        ctx: &GeneratorContext<'_>,
        run: impl FnOnce() -> Made,
    ) -> Made {
        let Some(call) = call.filter(|_| !self.setup.inputs.stop.is_stopped()) else {
            return run();
        };
        if let Some(binding) = &self.binding {
            return Ok(binding.take(&call, ctx));
        }
        if let Some(lines) = self.known(&call, ctx) {
            return Ok(Some(lines));
        }
        let Some(lines) = run()? else {
            return Ok(None);
        };
        let styles = used_styles(&lines, ctx.run.added_styles());
        Ok(Some(match as_read_back(&call, &lines, styles) {
            Some(output) => {
                let read = output.lines.get(call.source).cloned().unwrap_or_default();
                self.keep(&call, output);
                read
            }
            None => lines,
        }))
    }
}

/// The ones of `styles` that `lines` name.
fn used_styles(lines: &[GeneratedAssLine], mut styles: Vec<StyleRecord>) -> Vec<StyleRecord> {
    styles.retain(|style| {
        let name = String::from_utf8_lossy(&style.name);
        let reset = format!("\\r{name}");
        lines
            .iter()
            .any(|line| line.style == name || line.text.contains(&reset))
    });
    styles
}

/// What a graph can read of a file besides itself.
fn read_by_graph(graph: &GraphBlock, blocks: &[HssBlock]) -> Digest32 {
    let only_style = parse_graph(&graph.body.join("\n"))
        .ok()
        .is_some_and(|body| body.target == GraphTarget::Karaoke && !body.all_styles);
    let read = blocks.iter().filter_map(|block| match block {
        HssBlock::Line(line)
            if line.effect.is_empty() && only_style && !graph.selects(&line.style) =>
        {
            Some(Vec::new())
        }
        HssBlock::Line(_) | HssBlock::Karaoke(_) | HssBlock::Template(_) | HssBlock::Graph(_) => {
            Some(encode_block(block))
        }
        _ => None,
    });
    Hasher::default().parts(read).finish()
}

fn images_of_graph(graph: &GraphBlock, images: Option<&dyn ImageSourcePort>) -> Option<Digest32> {
    let body = parse_graph(&graph.body.join("\n")).ok()?;
    let paths = graph_image_paths(&body);
    if paths.is_empty() {
        return None;
    }
    let mut hasher = Hasher::default();
    for rel in paths {
        hasher = hasher.part(&rel);
        match images {
            Some(port) => match port.load_image(&rel) {
                Ok(bytes) => {
                    hasher = hasher.part("ok").part(hash_image_bytes(&bytes));
                }
                Err(err) => {
                    hasher = hasher.part("err").part(err.to_string());
                }
            },
            None => {
                hasher = hasher.part("none");
            }
        }
    }
    Some(hasher.finish())
}

#[derive(Clone, Copy)]
enum MadeBy<'a> {
    Templates(&'a [&'a TemplateBlock]),
    Graph(&'a GraphBlock),
    EffectOrMotion(&'a HssId),
}

impl MadeBy<'_> {
    fn is_whole_run(&self) -> bool {
        !matches!(self, Self::EffectOrMotion(_))
    }

    fn link_key(&self) -> &'static [u8] {
        if self.is_whole_run() {
            KARA_FROM_KEY
        } else {
            EFFECT_FROM_KEY
        }
    }
}

struct Call<'a> {
    key: Digest32,
    changes: Option<Digest32>,
    source: &'a HssId,
    made_by: MadeBy<'a>,
}

impl Call<'_> {
    fn changes_are_in(&self, ctx: &GeneratorContext<'_>) {
        let is_in = |by| ctx.run.changes_are_in(self.source, by);
        match self.made_by {
            MadeBy::Templates(templates) => templates.iter().for_each(|by| is_in(&by.id)),
            MadeBy::Graph(GraphBlock { id, .. }) | MadeBy::EffectOrMotion(id) => is_in(id),
        }
    }

    /// The Lines of a compiled ASS are the same only as long as their changes are.
    fn finished_key(&self) -> FinishedKey {
        (self.key, self.changes, self.source.clone())
    }
}

type FinishedKey = (Digest32, Option<Digest32>, HssId);

/// The Lines of a finished ASS, given to the blocks that made them.
#[derive(Default)]
struct Binding {
    left: Mutex<GeneratedOutput>,
    graph_effects: BTreeSet<String>,
    bound: Mutex<Vec<Bound>>,
}

struct Bound {
    key: FinishedKey,
    link_key: &'static [u8],
    lines: Lines,
}

impl Binding {
    fn take(&self, call: &Call<'_>, ctx: &GeneratorContext<'_>) -> Option<Lines> {
        call.changes_are_in(ctx);
        let link_key = call.made_by.link_key();
        let is_of_call = |line: &GeneratedAssLine| {
            let mut links = line.extradata.iter();
            links.any(|(key, _)| key.as_bytes() == link_key)
                && match call.made_by {
                    MadeBy::Templates(_) => !self.graph_effects.contains(&line.effect),
                    MadeBy::Graph(graph) => line.effect == effect_of(graph),
                    MadeBy::EffectOrMotion(_) => true,
                }
        };
        let mut left = lock(&self.left);
        let of_source = left.lines.entry(call.source.clone()).or_default();
        let (lines, others): (Lines, Lines) =
            std::mem::take(of_source).into_iter().partition(is_of_call);
        *of_source = others;
        if lines.is_empty() && !call.made_by.is_whole_run() {
            return None;
        }
        for style in &left.styles {
            ctx.run.add_style(style.clone());
        }
        lock(&self.bound).push(Bound {
            key: call.finished_key(),
            link_key,
            lines: lines.clone(),
        });
        Some(lines)
    }
}

/// The Effect of the Lines that a graph makes.
fn effect_of(graph: &GraphBlock) -> String {
    format!("fx {}", graph.name.replace(',', ";"))
}

/// The generated Lines of an ASS that was compiled from the same input earlier.
#[derive(Debug, Clone, Default)]
pub struct FinishedLines {
    bound: HashMap<FinishedKey, Lines>,
    output: GeneratedOutput,
    is_edited: bool,
}

impl FinishedLines {
    /// Whether someone changed the Lines after they were compiled.
    pub fn is_edited(&self) -> bool {
        self.is_edited
    }

    pub fn output(&self) -> &GeneratedOutput {
        &self.output
    }

    fn of(&self, call: &Call<'_>) -> Option<(Lines, Vec<StyleRecord>)> {
        let lines = self.bound.get(&call.finished_key())?;
        Some((lines.clone(), self.output.styles.clone()))
    }
}

/// The generated Lines of `ass` when it was compiled from what `doc` is now, `None` otherwise.
/// Lines that nobody edited go into the cache, where only this file finds them.
pub fn read_back(
    setup: CacheSetup<'_>,
    doc: &HssDocument,
    includes: Option<&dyn IncludeResolver>,
    ass: &[u8],
    options: &CompileOptions<'_>,
) -> Result<Option<FinishedLines>, CompileError> {
    let mut cached = CachedGenerators::new(setup);
    let (output, output_hash, is_edited) =
        match verify_compiled_ass(doc, includes, ass, &cached, options)? {
            CompiledAssReadBack::MissingStamp | CompiledAssReadBack::InputMismatch { .. } => {
                return Ok(None);
            }
            CompiledAssReadBack::Valid {
                output_hash,
                generated,
                ..
            } => (generated, output_hash, false),
            CompiledAssReadBack::OutputEdited {
                actual_output_hash,
                generated,
                ..
            } => (generated, actual_output_hash, true),
        };
    let graph_effects = lock(&cached.file)
        .as_ref()
        .map(|file| file.graph_effects.clone());
    cached.binding = Some(Binding {
        left: Mutex::new(output.clone()),
        graph_effects: graph_effects.unwrap_or_default(),
        bound: Mutex::default(),
    });
    let again = compile_to_ass(doc, includes, &cached, options)?;
    if !is_edited && again.output_hash != output_hash {
        return Ok(None);
    }
    let bound = cached.binding.take().unwrap_or_default().bound;
    let bound = bound.into_inner().unwrap_or_else(PoisonError::into_inner);
    if let Some(cache) = setup.cache.filter(|_| !is_edited) {
        let mut entries: HashMap<Digest32, (&[u8], BTreeMap<HssId, Lines>)> = HashMap::new();
        let made = bound.iter().filter_map(|bound| match &bound.key {
            (key, None, source) => Some((key, source, bound)),
            _ => None,
        });
        for (
            key,
            source,
            Bound {
                link_key, lines, ..
            },
        ) in made
        {
            let entry = entries.entry(*key).or_insert((link_key, BTreeMap::new()));
            entry.1.insert(source.clone(), lines.clone());
        }
        for (key, (link_key, lines)) in entries {
            let all: Lines = lines.values().flatten().cloned().collect();
            let styles = used_styles(&all, output.styles.clone());
            let entry = GeneratedOutput { lines, styles };
            cache.write(&cached.own_key(&key), link_key, &entry);
        }
    }
    let bound = bound.into_iter();
    Ok(Some(FinishedLines {
        bound: bound.map(|bound| (bound.key, bound.lines)).collect(),
        output,
        is_edited,
    }))
}

/// `lines` as the cache gives them back, so that a first run and a later one are the same. `None`
/// when an ASS can't hold them.
fn as_read_back(
    call: &Call<'_>,
    lines: &[GeneratedAssLine],
    styles: Vec<StyleRecord>,
) -> Option<GeneratedOutput> {
    let output = GeneratedOutput {
        lines: BTreeMap::from([(call.source.clone(), lines.to_vec())]),
        styles,
    };
    let mut read = decode_generated(&encode_generated(&output, call.made_by.link_key()));
    read.lines.entry(call.source.clone()).or_default();
    let places = lines.iter().map(|line| line.place.clone()).collect();
    let is_whole = put_places(&mut read, places) && read.lines.len() == 1;
    (is_whole && read.styles == output.styles).then_some(read)
}

fn is_generator(block: &HssBlock) -> bool {
    matches!(
        block,
        HssBlock::Template(_) | HssBlock::Graph(_) | HssBlock::Effect(_) | HssBlock::Motion(_)
    )
}

fn loads_lua_files(block: &HssBlock) -> bool {
    let loads = |line: &String| line.contains("require") || line.contains("include");
    matches!(block, HssBlock::Template(template) if template.body.iter().any(loads))
}

/// The names and contents of the Lua files below `folder`, sorted by name.
fn lua_files(folder: &Path) -> Vec<Vec<u8>> {
    let mut files = BTreeMap::new();
    let mut folders = vec![(folder.to_path_buf(), 0)];
    let mut left = MOST_BYTES_OF_LUA;
    while let Some((at, depth)) = folders.pop() {
        for entry in fs::read_dir(at).into_iter().flatten().flatten() {
            let (path, kind) = (entry.path(), entry.file_type());
            if kind.is_ok_and(|kind| kind.is_dir()) && depth < DEEPEST_LUA_FOLDER {
                folders.push((path, depth + 1));
            } else if path.extension().is_some_and(|ending| ending == "lua") {
                let size = entry.metadata().map_or(0, |meta| meta.len());
                let content = (size <= left).then(|| fs::read(&path).ok()).flatten();
                left = left.saturating_sub(size);
                let name = path.strip_prefix(folder).unwrap_or(&path);
                let name = name.to_string_lossy().replace('\\', "/");
                files.insert(name.into_bytes(), content.unwrap_or_default());
            }
        }
    }
    files
        .into_iter()
        .flat_map(|(name, content)| [name, content])
        .collect()
}

/// Every name in the file that can be a font's, and whether it is one for sure.
fn font_names(file: &GeneratorFile<'_>) -> BTreeMap<String, bool> {
    let mut names: BTreeMap<String, bool> = BTreeMap::new();
    let mut add = |name: &str, is_font: bool| {
        let name = name.trim().trim_start_matches('@');
        if !name.is_empty() && name.len() <= LONGEST_FONT_NAME {
            *names.entry(name.to_owned()).or_default() |= is_font;
        }
    };
    for style in file.styles {
        add(&style.font_name, true);
    }
    let has_no_fonts =
        |block: &&HssBlock| matches!(block, HssBlock::Motion(_) | HssBlock::Change(_));
    for block in file.blocks.iter().filter(|block| !has_no_fonts(block)) {
        let text = encode_block(block);
        let text = String::from_utf8_lossy(&text);
        for tag in text.split("\\fn").skip(1) {
            let name = tag.split(['\\', '}', '\n']).next();
            add(name.unwrap_or_default(), true);
        }
        if is_generator(block) {
            let words = text.split(['"', '\'', '\n']);
            words.for_each(|word| add(word, false));
        }
    }
    names
}

const STYLE_KEYS: [&str; 3] = ["style: ", "kanji-style: ", "translation-style: "];

/// The fonts of the styles that the file's blocks have.
fn written_in(file: &GeneratorFile<'_>) -> BTreeSet<String> {
    let texts = file.blocks.iter().map(encode_block);
    let used: BTreeSet<String> = texts
        .flat_map(|text| {
            let text = String::from_utf8_lossy(&text);
            let styles = text.lines().filter_map(|line| {
                let mut keys = STYLE_KEYS.iter();
                keys.find_map(|key| line.strip_prefix(key))
            });
            styles.map(str::to_owned).collect::<Vec<_>>()
        })
        .collect();
    let styles = file.styles.iter();
    styles
        .filter(|style| used.contains(&style.name))
        .map(|style| style.font_name.trim().trim_start_matches('@').to_owned())
        .collect()
}

impl GeneratorProvider for CachedGenerators<'_> {
    fn outside_inputs(&self, file: &GeneratorFile<'_>) -> Vec<u8> {
        if !file.blocks.iter().any(is_generator) {
            *lock(&self.file) = None;
            return Vec::new();
        }
        let outside = self.outside_digest(file);
        let keys = self.keys_of(file, &outside);
        let all = outside.iter().chain(keys.images.values().flatten());
        let all = all.copied().collect();
        *lock(&self.file) = Some(keys);
        all
    }

    fn run_templates(
        &self,
        templates: &[&TemplateBlock],
        karaoke: &KaraokeBlock,
        ctx: &GeneratorContext<'_>,
    ) -> Made {
        let source = HssBlock::Karaoke(karaoke.clone());
        let call = self.call(MadeBy::Templates(templates), &source, ctx);
        self.lines(call, ctx, || {
            self.setup.generators.run_templates(templates, karaoke, ctx)
        })
    }

    fn run_graph(&self, graph: &GraphBlock, source: &HssBlock, ctx: &GeneratorContext<'_>) -> Made {
        let call = self.call(MadeBy::Graph(graph), source, ctx);
        self.lines(call, ctx, || {
            self.setup.generators.run_graph(graph, source, ctx)
        })
    }

    fn run_effect(
        &self,
        effect: &EffectBlock,
        source: &HssBlock,
        ctx: &GeneratorContext<'_>,
    ) -> Made {
        let mut call = self.call(MadeBy::EffectOrMotion(&effect.id), source, ctx);
        if let Some(call) = &mut call
            && effect.sources.len() > 1
            && (ctx.forced_only || ctx.no_sdh)
        {
            let version = [ctx.forced_only, ctx.no_sdh].map(u8::from);
            call.key = Hasher::default().part(call.key).part(version).finish();
        }
        self.lines(call, ctx, || {
            self.setup.generators.run_effect(effect, source, ctx)
        })
    }

    fn run_motion(
        &self,
        motion: &MotionBlock,
        source: &HssBlock,
        ctx: &GeneratorContext<'_>,
    ) -> Made {
        let call = self.call(MadeBy::EffectOrMotion(&motion.id), source, ctx);
        self.lines(call, ctx, || {
            self.setup.generators.run_motion(motion, source, ctx)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{AudioPeaks, LuaHelper};
    use hikari_fonts::{
        FontCollection, FontError, FontReport, FontRequest, FontServiceEnvironment,
        FontServicePort, ReimportCheck, RequestReport, ResolvedFace, SystemFace,
    };
    use hikari_hss::{CompiledAss, has_changed_generated_lines, parse_hss};
    use hikari_motion_data::FrameTimes;
    use hikari_seams::NoopAudioPeaksPort;
    use hikari_subtitle::DocumentTime;
    use std::sync::atomic::{AtomicBool, AtomicUsize};

    const FILE: &str = "HikariSub Source 1
seed: a2b3c4d5
playres: 1920 1080

[style Sign]
font: 60 Arial
direction: rtl

[style Song]
font: 60 Noto

[template t2b3c4d5]
class: syl
style: Song
body:
  $syl

[graph g2b3c4d5] Glow, soft
style: Song
body:
  {\"format\": 1, \"nodes\": [{\"id\": \"font\", \"type\": \"tags.tag\", \"fields\": {\"tag\": \"fn\", \"value\": \"Fancy\"}}]}

[effect e2b3c4d5] gradient
source: a2b3c4d5
source: c2b3c4d5

[motion m2b3c4d5]
source: b3b3c4d5
fps: 25
size: 1920 1080
frames: 1 1
reference: 1
playres: 1920 1080
follow: x y
generator: 1
track:
  812.5 640.25 100 100 0

@a2b3c4d5 1 2
style: Sign
> one

@b3b3c4d5 3 4
style: Sign
> two\\Nrows

@c2b3c4d5 4 5
style: Sign
> three

[karaoke k2b3c4d5] 5 6
style: Song
~ 0 ka
~ 50 ra

[karaoke k3b3c4d5] 7 8
style: Song
~ 0 o
~ 50 ke
";

    #[derive(Default)]
    struct Counting(AtomicUsize);

    impl Counting {
        fn make(&self, by: &HssId, effect: &str, style: &str, ctx: &GeneratorContext<'_>) -> Made {
            self.0.fetch_add(1, Ordering::Relaxed);
            let line = |n: i64| GeneratedAssLine {
                comment: false,
                layer: n,
                start: DocumentTime::from_microseconds(1_234_567),
                end: DocumentTime::from_microseconds(2_345_678),
                style: style.to_owned(),
                actor: "a, b".to_owned(),
                margin_left: 0,
                margin_right: 0,
                margin_vertical: 0,
                effect: effect.to_owned(),
                text: format!("\u{200F}{by} {}\\N {n} ", ctx.derived_seed),
                extradata: vec![
                    (format!("of {by}"), vec![0, 255, b'\n', n as u8]),
                    ("_hikari_from".to_owned(), b"1;zzzzzzzz".to_vec()),
                ],
                place: Some(MadePlace::new(by.clone()).number("loop", n as usize + 1)),
            };
            Ok(Some((0..3).map(line).collect()))
        }

        fn count(&self) -> usize {
            self.0.swap(0, Ordering::Relaxed)
        }
    }

    impl GeneratorProvider for Counting {
        fn run_templates(
            &self,
            by: &[&TemplateBlock],
            _: &KaraokeBlock,
            ctx: &GeneratorContext<'_>,
        ) -> Made {
            self.make(&by[0].id, "fx", "Song", ctx)
        }

        fn run_graph(&self, by: &GraphBlock, _: &HssBlock, ctx: &GeneratorContext<'_>) -> Made {
            let name = "Song-furigana";
            let mut fields = vec![b"0".to_vec(); 23];
            fields[0] = name.into();
            ctx.run.add_style(StyleRecord {
                name: name.into(),
                fields,
                inserted: true,
                edited: true,
                ..StyleRecord::default()
            });
            self.make(&by.id, &effect_of(by), name, ctx)
        }

        fn run_effect(&self, by: &EffectBlock, _: &HssBlock, ctx: &GeneratorContext<'_>) -> Made {
            self.make(&by.id, "", "Sign", ctx)
        }

        fn run_motion(&self, by: &MotionBlock, _: &HssBlock, ctx: &GeneratorContext<'_>) -> Made {
            self.make(&by.id, "", "Sign", ctx)
        }
    }

    struct Fonts(&'static str);

    impl FontServicePort for Fonts {
        fn resolve(
            &self,
            _: &FontServiceEnvironment,
            requests: &[FontRequest],
        ) -> Result<FontReport, FontError> {
            if requests.iter().any(|request| request.family.contains(',')) {
                return Err(FontError::InvalidInput);
            }
            let faces = [self.0, "fallback"].map(|sha256| ResolvedFace {
                sha256: sha256.to_owned(),
                ..ResolvedFace::default()
            });
            let requests = requests.iter().map(|request| {
                let is_found = request.family == "Fancy";
                RequestReport {
                    request: request.clone(),
                    faces: vec![usize::from(!is_found)],
                    requested_family_found: is_found,
                    ..RequestReport::default()
                }
            });
            Ok(FontReport {
                faces: faces.to_vec(),
                requests: requests.collect(),
                ..FontReport::default()
            })
        }

        fn system_faces(&self) -> Vec<SystemFace> {
            vec![SystemFace {
                families: vec!["Fancy".to_owned()],
                ..SystemFace::default()
            }]
        }

        fn collect(
            &self,
            _: &[u8],
            _: &FontServiceEnvironment,
            _: Option<&AtomicBool>,
        ) -> Result<FontCollection, FontError> {
            Err(FontError::InvalidInput)
        }

        fn verify_reimport(
            &self,
            _: &[u8],
            _: &FontCollection,
            _: &str,
        ) -> Result<ReimportCheck, FontError> {
            Err(FontError::InvalidInput)
        }
    }

    fn fonts(content: &'static str) -> InstalledFonts {
        InstalledFonts::new(Arc::new(Fonts(content)), FontServiceEnvironment::default())
    }

    struct Folder(PathBuf);

    impl Folder {
        fn new() -> Self {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let next = NEXT.fetch_add(1, Ordering::Relaxed);
            let name = format!("hikari-generated-{}-{next}", process::id());
            Self(std::env::temp_dir().join(name))
        }

        fn entries(&self) -> Vec<PathBuf> {
            let folders = fs::read_dir(&self.0).into_iter().flatten().flatten();
            let files = folders.filter_map(|folder| fs::read_dir(folder.path()).ok());
            files.flatten().flatten().map(|file| file.path()).collect()
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn setup<'a>(
        generators: &'a Counting,
        inputs: &'a Inputs,
        cache: &'a GeneratedCache,
    ) -> CacheSetup<'a> {
        CacheSetup {
            generators,
            inputs,
            file: Path::new("/show/ep01.hss"),
            app_version: "1",
            lua_version: "LuaJIT 2.1",
            fonts: None,
            cache: Some(cache),
            finished: None,
        }
    }

    fn document(text: &str) -> HssDocument {
        let parsed = parse_hss(text.as_bytes());
        assert!(!parsed.document.is_read_only(), "{:?}", parsed.diagnostics);
        parsed.document
    }

    fn compiled(setup: CacheSetup<'_>, text: &str) -> CompiledAss {
        let options = CompileOptions::default();
        let cached = CachedGenerators::new(setup);
        compile_to_ass(&document(text), None, &cached, &options).unwrap()
    }

    #[test]
    fn lines_come_from_disk_until_something_they_depend_on_changes() {
        let folder = Folder::new();
        let cache = GeneratedCache::new(folder.0.clone());
        let (runs, inputs) = (Counting::default(), Inputs::default());
        let setup = setup(&runs, &inputs, &cache);
        let (old_fonts, new_fonts) = (fonts("old"), fonts("new"));
        let setup = CacheSetup {
            fonts: Some(&old_fonts),
            ..setup
        };
        let first = compiled(setup, FILE);
        assert_eq!(runs.count(), 7);
        let again = GeneratedCache::new(folder.0.clone());
        let second = compiled(
            CacheSetup {
                cache: Some(&again),
                ..setup
            },
            FILE,
        );
        assert_eq!(runs.count(), 0);
        assert_eq!(second.ass_bytes, first.ass_bytes);
        let uncached = compiled(
            CacheSetup {
                cache: None,
                ..setup
            },
            FILE,
        );
        assert_eq!((uncached.ass_bytes, runs.count()), (first.ass_bytes, 7));

        let times = FrameTimes::from_frame_starts(vec![0, 40, 80]);
        let with_video = [
            Inputs {
                video_size: Some((1440, 1080)),
                ..Inputs::default()
            },
            Inputs {
                frame_times: times,
                ..Inputs::default()
            },
        ];
        for changed in [
            CacheSetup {
                app_version: "2",
                ..setup
            },
            CacheSetup {
                lua_version: "LuaJIT 3",
                ..setup
            },
            CacheSetup {
                fonts: Some(&new_fonts),
                ..setup
            },
            CacheSetup {
                inputs: &with_video[0],
                ..setup
            },
            CacheSetup {
                inputs: &with_video[1],
                ..setup
            },
        ] {
            let changed = compiled(changed, FILE);
            assert_ne!(changed.input_hash, first.input_hash);
            assert_eq!(runs.count(), 7);
        }
        let modules = Folder::new();
        fs::create_dir_all(modules.0.join("lib")).unwrap();
        let mut with_modules = Inputs::default();
        with_modules.services.templater = Some(LuaHelper {
            path: PathBuf::new(),
            include: modules.0.display().to_string(),
        });
        let with_modules = CacheSetup {
            inputs: &with_modules,
            ..setup
        };
        let loads = FILE.replace("  $syl", "  !require(\"lib.shine\")!");
        for (text, content, reruns) in [
            (loads.as_str(), "return 1", 7),
            (&loads, "return 2", 7),
            (&loads, "return 2", 0),
            (FILE, "return 2", 0),
        ] {
            fs::write(modules.0.join("lib/shine.lua"), content).unwrap();
            compiled(with_modules, text);
            assert_eq!(runs.count(), reruns, "{content}");
        }
        for (from, to, reruns) in [
            ("> two", "> 2", 1),
            ("> one", "> 1", 2),
            ("Glow, soft", "Glow", 2),
            ("50 ke", "50 k", 4),
            ("class: syl", "class: line", 4),
            ("style: Sign\n> three", "style: Song\n> three", 4),
            ("60 Noto", "61 Noto", 7),
            ("seed: a2b3c4d5", "seed: b2b3c4d5", 7),
        ] {
            compiled(setup, &FILE.replace(from, to));
            assert_eq!(runs.count(), reruns, "{to}");
        }
        let options = CompileOptions {
            no_sdh: true,
            ..CompileOptions::default()
        };
        let cached = CachedGenerators::new(setup);
        compile_to_ass(&document(FILE), None, &cached, &options).unwrap();
        assert_eq!(runs.count(), 2, "Lines left out move a gradient's strips");
    }

    #[test]
    fn an_open_video_changes_the_stamp_only_of_a_file_that_reads_it() {
        let runs = Counting::default();
        let folder = Folder::new();
        let cache = GeneratedCache::new(folder.0.clone());
        let command = Inputs::default();
        let with_size = |size| Inputs {
            video_size: Some(size),
            ..Inputs::default()
        };
        let (same_shape, other_shape) = (with_size((1280, 720)), with_size((1440, 1080)));
        let with_times = Inputs {
            frame_times: FrameTimes::from_frame_starts(vec![0, 40, 80]),
            ..Inputs::default()
        };
        let mut with_sound = Inputs::default();
        with_sound.services.audio = Some(AudioPeaks {
            port: Arc::new(NoopAudioPeaksPort),
            identity: "a.wav".to_owned(),
        });
        let opened = [&same_shape, &other_shape, &with_times, &with_sound];

        let own_rate = FILE.replace("follow: x y", "frame-times: fps 25\nfollow: x y");
        let (before, after) = own_rate.split_once("[template").unwrap();
        let (_, no_karaoke) = after.split_once("[effect").unwrap();
        let no_karaoke = format!("{before}[effect{no_karaoke}");
        let from = |from: &str, to: &str| {
            assert!(own_rate.contains(from), "{from}");
            own_rate.replace(from, to)
        };
        for (text, changes) in [
            (no_karaoke, [false, false, false, false]),
            (own_rate.clone(), [false, true, false, false]),
            (
                from("playres: 1920 1080\n\n", "\n"),
                [true, true, false, false],
            ),
            (
                from("  $syl", "  !_G.aegisub.video_size()!"),
                [true, true, true, false],
            ),
            (
                from("[effect e2b3c4d5] gradient", "[effect e2b3c4d5] frames"),
                [false, true, true, false],
            ),
            (
                from("frame-times: fps 25", "frame-times: video"),
                [false, true, true, false],
            ),
            (from("tags.tag", "audio.peaks"), [false, true, false, true]),
        ] {
            let stamp = |inputs| compiled(setup(&runs, inputs, &cache), &text).input_hash;
            let of_command = stamp(&command);
            assert_eq!(
                opened.map(|inputs| stamp(inputs) != of_command),
                changes,
                "{text}"
            );
        }
    }

    #[test]
    fn a_missing_font_of_any_karaoke_style_is_told() {
        let folder = Folder::new();
        let cache = GeneratedCache::new(folder.0.clone());
        let (runs, inputs) = (Counting::default(), Inputs::default());
        let fonts = fonts("old");
        let setup = CacheSetup {
            fonts: Some(&fonts),
            ..setup(&runs, &inputs, &cache)
        };
        let styles = "[style Kanji]\nfont: 60 Mincho\n\n[style Translation]\nfont: 60 Serif\n\n\
                      [style Unused]\nfont: 60 Unused\n\n[style Song]";
        let text = FILE.replace("[style Song]", styles)
            + "kanji-style: Kanji\nkanji:\n  2 x\ntranslation-style: Translation\ntranslation: y\n";
        compiled(setup, &text);
        let told = fonts.missing();
        assert_eq!(Vec::from_iter(&told), ["Arial", "Mincho", "Noto", "Serif"]);
    }

    #[test]
    fn a_damaged_entry_is_made_again_and_the_least_used_go_first() {
        let folder = Folder::new();
        let mut cache = GeneratedCache::new(folder.0.clone());
        let (runs, inputs) = (Counting::default(), Inputs::default());
        let first = compiled(setup(&runs, &inputs, &cache), FILE);
        runs.count();
        let damages: [fn(&mut Vec<u8>); 4] = [
            |entry| entry.truncate(entry.len() / 2),
            |entry| entry.clear(),
            |entry| *entry.last_mut().unwrap() ^= 1,
            |entry| entry.extend(b"Dialogue: 0"),
        ];
        for damage in damages {
            for place in folder.entries() {
                let mut entry = fs::read(&place).unwrap();
                damage(&mut entry);
                fs::write(&place, entry).unwrap();
            }
            let made = compiled(setup(&runs, &inputs, &cache), FILE);
            assert_eq!((made.ass_bytes, runs.count()), (first.ass_bytes.clone(), 7));
        }
        let places = folder.entries();
        fs::rename(&places[0], &places[1]).unwrap();
        compiled(setup(&runs, &inputs, &cache), FILE);
        assert!(runs.count() > 1, "an entry under another key is no hit");

        assert!(
            fs::read(folder.0.join(TAG_FILE))
                .unwrap()
                .starts_with(b"Signature: 8a477f597d28d172789f06886806bc55")
        );
        let places = folder.entries();
        let hours_ago = |hours| SystemTime::now() - Duration::from_secs(3600 * hours);
        for (age, place) in places.iter().enumerate() {
            let file = File::options().append(true).open(place).unwrap();
            file.set_modified(hours_ago(2 + age as u64)).unwrap();
        }
        cache.most_bytes = LEAST_BYTES_ON_DISK * 3;
        cache.remove_least_used();
        let kept: BTreeSet<_> = folder.entries().into_iter().collect();
        assert_eq!(kept, places[..2].iter().cloned().collect());
    }

    #[test]
    fn a_finished_ass_gives_its_lines_back_to_its_own_file() {
        let (folder, other) = (Folder::new(), Folder::new());
        let (cache, empty) = (
            GeneratedCache::new(folder.0.clone()),
            GeneratedCache::new(other.0.clone()),
        );
        let (runs, inputs) = (Counting::default(), Inputs::default());
        let made = compiled(setup(&runs, &inputs, &cache), FILE);
        runs.count();
        let options = CompileOptions::default();
        let setup = setup(&runs, &inputs, &empty);
        let back = |ass: &[u8], text: &str| {
            read_back(setup, &document(text), None, ass, &options).unwrap()
        };
        assert!(back(&made.ass_bytes, &FILE.replace("> one", "> 1")).is_none());
        assert!(back(b"[Events]", FILE).is_none());

        let finished = back(&made.ass_bytes, FILE).unwrap();
        assert!(!finished.is_edited());
        assert!(!has_changed_generated_lines(&made.ass_bytes));
        let from_finished = CacheSetup {
            finished: Some(&finished),
            ..setup
        };
        assert_eq!(compiled(from_finished, FILE).ass_bytes, made.ass_bytes);
        assert_eq!(compiled(setup, FILE).ass_bytes, made.ass_bytes);
        assert_eq!(runs.count(), 0);
        compiled(
            CacheSetup {
                file: Path::new("/other/ep01.hss"),
                ..setup
            },
            FILE,
        );
        assert_eq!(runs.count(), 7, "another file doesn't trust these Lines");

        let text = String::from_utf8(made.ass_bytes).unwrap();
        let edited = text.replacen("e2b3c4d5 ", "by hand ", 1);
        assert_ne!(edited, text);
        assert!(has_changed_generated_lines(edited.as_bytes()));
        let edited = back(edited.as_bytes(), FILE).unwrap();
        assert!(edited.is_edited());
        let from_edited = CacheSetup {
            finished: Some(&edited),
            ..setup
        };
        let shown = String::from_utf8(compiled(from_edited, FILE).ass_bytes).unwrap();
        assert_eq!((shown.matches("by hand").count(), runs.count()), (1, 0));
        compiled(from_edited, &FILE.replace("> one", "> 1"));
        assert_eq!(runs.count(), 2, "a changed source is made again");
        assert!(
            !String::from_utf8(compiled(setup, FILE).ass_bytes)
                .unwrap()
                .contains("by hand")
        );
    }

    const CHANGE: &str = "
[change c3p6m2qa]
source: a2b3c4d5
by: e2b3c4d5
at: loop 2
was-actor: a, b
actor: by hand
";

    #[test]
    fn a_change_stays_through_the_cache_and_a_finished_ass_and_is_never_the_old_one() {
        let (folder, other) = (Folder::new(), Folder::new());
        let cache = GeneratedCache::new(folder.0.clone());
        let empty = GeneratedCache::new(other.0.clone());
        let (runs, inputs) = (Counting::default(), Inputs::default());
        let changed = format!("{FILE}{CHANGE}");
        let other_change = changed.replace("by hand", "newer");
        let has = |made: &CompiledAss, actor: &str| {
            assert!(made.diagnostics.is_empty(), "{:?}", made.diagnostics);
            String::from_utf8_lossy(&made.ass_bytes)
                .matches(actor)
                .count()
        };
        let at_first = compiled(setup(&runs, &inputs, &cache), FILE);
        runs.count();
        let made = compiled(setup(&runs, &inputs, &cache), &changed);
        assert_eq!((has(&made, "by hand"), runs.count()), (1, 0));

        let setup = setup(&runs, &inputs, &empty);
        let options = CompileOptions::default();
        let back = |made: &CompiledAss, text: &str| {
            let read = read_back(setup, &document(text), None, &made.ass_bytes, &options);
            read.unwrap().expect("Lines of this file")
        };
        let finished = back(&made, &changed);
        let from_finished = CacheSetup {
            finished: Some(&finished),
            ..setup
        };
        let again = compiled(from_finished, &changed);
        assert_eq!((has(&again, "by hand"), runs.count()), (1, 0));
        assert_eq!(again.ass_bytes, made.ass_bytes);
        let newer = compiled(from_finished, &other_change);
        assert_eq!(has(&newer, "by hand"), 0, "the ASS has the old change");
        assert_eq!((has(&newer, "newer"), runs.count()), (1, 1));

        let folder = Folder::new();
        let beside = GeneratedCache::new(folder.0.clone());
        let setup = CacheSetup {
            cache: Some(&beside),
            ..setup
        };
        read_back(setup, &document(FILE), None, &at_first.ass_bytes, &options)
            .unwrap()
            .expect("Lines of this file");
        compiled(setup, FILE);
        assert_eq!(runs.count(), 0);
        let first_change = compiled(setup, &changed);
        assert_eq!(
            (has(&first_change, "by hand"), runs.count()),
            (1, 1),
            "an ASS has no places, so its source is made again"
        );
    }

    #[test]
    fn cached_graph_reruns_when_referenced_image_changes_on_disk() {
        use hikari_node_effects::{FsImageSource, hash_image_bytes};

        let cache_dir = Folder::new();
        let project_dir = Folder::new();
        fs::create_dir_all(&project_dir.0).unwrap();
        let img_path = project_dir.0.join("logo.png");
        fs::write(&img_path, b"first-image-bytes").unwrap();
        let digest = hash_image_bytes(b"first-image-bytes");
        let source = format!(
            "\
HikariSub Source 1
seed: a2b3c4d5
playres: 1920 1080

[style Default]
font: 60 Arial

[karaoke k3m5x2qa] 0:01 0:02
style: Default
~ 0 hi

[graph g3m5x2qa] Logo
style: Default
body:
  {{
    \"format\": 1,
    \"seed\": 0,
    \"nodes\": [
      {{\"id\": \"syl\", \"type\": \"units.for_each\"}},
      {{\"id\": \"img\", \"type\": \"textures.image\", \"fields\": {{\"file\": \"logo.png {digest}\"}}}},
      {{\"id\": \"lv\", \"type\": \"units.texture_levels\"}},
      {{\"id\": \"emit\", \"type\": \"output.emit\"}}
    ],
    \"wires\": [
      {{\"from\": \"syl.units\", \"to\": \"lv.units\"}},
      {{\"from\": \"img.texture\", \"to\": \"lv.texture\"}},
      {{\"from\": \"lv.units\", \"to\": \"emit.units\"}}
    ]
  }}
"
        );
        let cache = GeneratedCache::new(cache_dir.0.clone());
        let runs = Counting::default();
        let mut inputs = Inputs::default();
        inputs.services.images = Some(Arc::new(FsImageSource::new(
            &project_dir.0,
            Some(&project_dir.0),
        )));

        let made = compiled(setup(&runs, &inputs, &cache), &source);
        assert_eq!(runs.count(), 1);
        compiled(setup(&runs, &inputs, &cache), &source);
        assert_eq!(runs.count(), 0, "unchanged image hits disk cache");
        let options = CompileOptions::default();
        let back = || {
            let setup = setup(&runs, &inputs, &cache);
            read_back(setup, &document(&source), None, &made.ass_bytes, &options).unwrap()
        };
        assert!(back().is_some());

        fs::write(&img_path, b"edited-image-bytes").unwrap();
        assert!(back().is_none(), "the finished ASS has the old image");
        compiled(setup(&runs, &inputs, &cache), &source);
        assert_eq!(runs.count(), 1, "edited image invalidates disk cache");
    }
}
