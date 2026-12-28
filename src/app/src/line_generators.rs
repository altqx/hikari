//! Makes the Lines of a `.hss`, or finds them in the cache or in its finished `.ass`.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf, absolute};
use std::sync::Arc;
use std::time::Duration;

use gpui::{App, Global};
use hikari_document::DocumentId;
use hikari_export::ExportOptions;
use hikari_ffms2::Ffms2DecoderFactory;
use hikari_font_sys::LibassFontService;
use hikari_fonts::{FontAttachment, FontServicePort, fonts_of_video};
use hikari_fonts_ui::FontServiceGlobal;
use hikari_hss::{
    CompileError, EffectBlock, GeneratedAssLine, GeneratorContext, GeneratorProvider, GraphBlock,
    HssBlock, HssId, KaraokeBlock, MotionBlock, TemplateBlock,
};
use hikari_hss_compile::{CompileJob, Problem, Target, VideoNeeds, needs_of_video, own_fonts};
use hikari_hss_generate::{
    CacheSetup, CachedGenerators, DEFAULT_LUA_TIMEOUT, FinishedLines, GeneratedCache, Generators,
    Inputs, LuaPermission, Services, Stop,
};
use hikari_matroska::mux::resolved;
use hikari_node_effects::FsImageSource;
use hikari_settings::WindowId;
use hikari_shell::{RememberedLua, WorkspaceHandle};
use hikari_tools_ui::hss_export::WithGenerators;
use hikari_workspace::nearest_project_root;

use crate::api_host::ApiVideoDecoders;
use crate::audio_wiring::index_files_in;
use crate::file_fonts::FileFonts;
use crate::lifecycle::hss_finished::{lines_of, may_use_finished_lines, may_use_finished_lines_in};
use crate::mux::{fonts_in_folders, open_saved_hss};
use crate::named_video::{NamedVideo, ReadVideo, VideoReader};
use crate::projects::{TrustedFolders, real_folder};
use crate::tab_media::tab_videos;

const CACHE_FOLDER: &str = "generated";
const LUA_VERSION: &str = include_str!("../../../ports/luajit/vcpkg.json");

struct AppCache(Arc<GeneratedCache>);

impl Global for AppCache {}

pub(crate) fn install_cache(user_cache: &Path, cx: &mut App) {
    let cache = GeneratedCache::new(user_cache.join(CACHE_FOLDER));
    cx.set_global(AppCache(Arc::new(cache)));
}

/// What the Lines of a saved file need on the command line, which has no window.
pub(crate) fn install_for_command(user_cache: &Path, cx: &mut App) {
    install_cache(user_cache, cx);
    let index_files = Some(index_files_in(user_cache));
    let videos = Ffms2DecoderFactory::new(0, crate::media_helper_path(), index_files);
    cx.set_global(ApiVideoDecoders(Arc::new(videos)));
}

fn app_cache(cx: &App) -> Option<Arc<GeneratedCache>> {
    let cache = cx.try_global::<AppCache>()?;
    Some(Arc::clone(&cache.0))
}

/// What makes the Lines of one `.hss`. Any thread can use it.
#[derive(Clone, Default)]
pub(crate) struct LineGenerators {
    pub inputs: Inputs,
    pub finished: Option<Arc<FinishedLines>>,
    /// The source whose Lines the user changes one by one.
    changed_source: Option<HssId>,
    fonts: Option<Arc<FileFonts>>,
    /// The video that a saved file names and that can't be read, as it is written there.
    unread_video: Option<String>,
    cache: Option<Arc<GeneratedCache>>,
    leaves_lines_out: bool,
}

impl LineGenerators {
    pub(crate) fn of(document: DocumentId, cx: &App) -> Self {
        let is_cached = may_use_finished_lines(document, cx);
        Self {
            inputs: crate::generated_lines::inputs(document, cx),
            finished: lines_of(document, cx),
            changed_source: crate::generated_lines::changed_source(document, cx),
            fonts: crate::generated_lines::fonts(document, cx)
                .or_else(|| FileFonts::of(document, None, cx)),
            unread_video: None,
            cache: is_cached.then(|| app_cache(cx)).flatten(),
            leaves_lines_out: false,
        }
    }

    pub(crate) fn for_export(document: DocumentId, cx: &App) -> WithGenerators {
        let own = Self::of(document, cx);
        WithGenerators(Arc::new(move |file, export| own.run(file, export)))
    }

    /// The families that the text of the last file, `source` in `file`, is in and no font has, after the video that
    /// may have them but can't be read.
    pub(crate) fn font_problems(&self, file: &Path, source: &[u8]) -> Vec<Problem> {
        let fonts = self.fonts.as_ref();
        let missing = fonts.map(|fonts| fonts.missing()).unwrap_or_default();
        let video = self.unread_video.clone().filter(|_| !missing.is_empty());
        let video = video.map(|name| Problem::of_video(file, source, name));
        let missing = missing.into_iter();
        let missing = missing.map(|family| Problem::of_font(file, source, family));
        video.into_iter().chain(missing).collect()
    }

    /// `file` is where the `.hss` is saved, or would be.
    pub(crate) fn run<R>(&self, file: &Path, make: impl FnOnce(&dyn GeneratorProvider) -> R) -> R {
        if self.leaves_lines_out {
            return make(&NoLines);
        }
        self.with_setup(file, |setup| {
            let generators = CachedGenerators::new(setup);
            make(&match &self.changed_source {
                Some(source) => generators.with_places_of(source.clone()),
                None => generators,
            })
        })
    }

    /// As [`Self::run`], as a compile of `file` to ASS.
    pub(crate) fn run_job<R>(
        &self,
        file: &Path,
        project: Option<&Path>,
        make: impl FnOnce(&CompileJob<'_>) -> R,
    ) -> R {
        self.run(file, |generators| {
            make(&CompileJob {
                file,
                project,
                output: file,
                target: Target::Ass {
                    include_sources: false,
                    embed_fonts: false,
                },
                forced_only: false,
                no_sdh: false,
                app_version: "",
                export: ExportOptions::default(),
                generators,
            })
        })
    }

    pub(crate) fn with_setup<R>(&self, file: &Path, use_it: impl FnOnce(CacheSetup<'_>) -> R) -> R {
        let mut inputs = self.inputs.clone();
        let fonts = self.fonts.as_ref();
        let fonts = fonts.map(|fonts| fonts.measure_in(&mut inputs.services));
        if inputs.services.images.is_none() && !file.as_os_str().is_empty() {
            let abs = absolute(file).ok();
            let folder = abs
                .as_deref()
                .and_then(Path::parent)
                .or_else(|| file.parent())
                .unwrap_or(Path::new("."));
            let project = abs
                .as_deref()
                .and_then(nearest_project_root)
                .or_else(|| nearest_project_root(file));
            inputs.services.images = Some(Arc::new(FsImageSource::new(folder, project.as_deref())));
        }
        let generators = Generators { inputs };
        use_it(CacheSetup {
            generators: &generators,
            inputs: &generators.inputs,
            file,
            app_version: &crate::app_version(),
            lua_version: LUA_VERSION,
            fonts,
            cache: self.cache.as_deref(),
            finished: self.finished.as_deref(),
        })
    }
}

/// What makes the Lines of `.hss` files as they are saved. Any thread can use it.
#[derive(Clone, Default)]
pub(crate) struct SavedFileGenerators {
    of_any_file: LineGenerators,
    font_service: Option<Arc<dyn FontServicePort>>,
    /// The fonts of the folders, which come after a file's own ones.
    fonts: Vec<FontAttachment>,
    trusts_all: bool,
    trusted: TrustedFolders,
    remembered: RememberedLua,
    open: HashMap<PathBuf, OpenFile>,
    videos: Option<VideoReader>,
}

/// What the tab of a file that is open too gives it.
#[derive(Clone)]
struct OpenFile {
    inputs: Inputs,
    video: Option<PathBuf>,
}

/// The video that a saved file is muxed with.
#[derive(Clone, Copy)]
pub(crate) struct MuxedVideo<'a> {
    pub file: &'a Path,
    pub size: Option<(u32, u32)>,
}

impl SavedFileGenerators {
    /// `window` is the one whose settings count.
    pub(crate) fn for_app(window: WindowId, stop: Stop, cx: &App) -> Self {
        let service = cx.try_global::<FontServiceGlobal>();
        let cache = app_cache(cx).filter(|_| may_use_finished_lines_in(window, cx));
        Self {
            of_any_file: LineGenerators {
                inputs: Inputs {
                    services: crate::generated_lines::services(cx),
                    stop,
                    ..Inputs::default()
                },
                cache,
                ..LineGenerators::default()
            },
            font_service: service.map(|service| Arc::clone(&service.0)),
            fonts: fonts_in_folders(window, cx),
            trusts_all: false,
            trusted: TrustedFolders::of(cx),
            remembered: RememberedLua::of(cx),
            open: open_files(cx),
            videos: VideoReader::of(cx),
        }
    }

    /// The command line runs Lua only in a Trusted folder, or when `trusts_all`.
    pub(crate) fn for_command(trusts_all: bool, stop: Stop, cx: &App) -> Self {
        Self::for_command_with_timeout(trusts_all, DEFAULT_LUA_TIMEOUT, stop, cx)
    }

    /// As [`Self::for_command`], enforcing `lua_timeout` on template and node Lua execution.
    pub(crate) fn for_command_with_timeout(
        trusts_all: bool,
        lua_timeout: Duration,
        stop: Stop,
        cx: &App,
    ) -> Self {
        let fonts = LibassFontService::new();
        let node_helper = crate::lua_node_helper();
        node_helper.set_time_limit(lua_timeout);
        let services = Services {
            text: Some(Arc::new(fonts.text_measure_port())),
            glyphs: Some(Arc::new(fonts.glyph_outline_port())),
            lua_nodes: Some(Arc::new(node_helper)),
            templater: Some(crate::template_helper()),
            ..Services::default()
        };
        Self {
            of_any_file: LineGenerators {
                inputs: Inputs {
                    services,
                    lua_timeout: Some(lua_timeout),
                    stop,
                    ..Inputs::default()
                },
                cache: app_cache(cx),
                ..LineGenerators::default()
            },
            font_service: Some(Arc::new(fonts)),
            fonts: Vec::new(),
            trusts_all,
            trusted: TrustedFolders::of(cx),
            remembered: RememberedLua::default(),
            open: HashMap::new(),
            videos: VideoReader::of(cx),
        }
    }

    /// Runs no block, for a compile that only has to tell what else a file holds.
    pub(crate) fn without_lines(&self) -> Self {
        let mut without = self.clone();
        without.of_any_file.leaves_lines_out = true;
        without
    }

    pub(crate) fn with_fonts(mut self, of_the_folders: Vec<FontAttachment>) -> Self {
        self.fonts = of_the_folders;
        self
    }

    pub(crate) fn of(&self, file: &Path, muxed: Option<MuxedVideo<'_>>) -> LineGenerators {
        let source = match self.of_any_file.leaves_lines_out {
            true => Vec::new(),
            false => fs::read(file).unwrap_or_default(),
        };
        let (own, _) = own_fonts(file, nearest_project_root(file).as_deref(), &source);
        self.with_own_fonts(file, &source, own, muxed)
    }

    /// As [`Self::of`], with `source`, the bytes of `file`, and the fonts it brings read already.
    pub(crate) fn with_own_fonts(
        &self,
        file: &Path,
        source: &[u8],
        own: Vec<(String, Vec<u8>)>,
        muxed: Option<MuxedVideo<'_>>,
    ) -> LineGenerators {
        let own = own.into_iter().map(|(name, bytes)| FontAttachment {
            name,
            bytes: bytes.into(),
        });
        let needs = match self.of_any_file.leaves_lines_out {
            true => VideoNeeds::default(),
            false => needs_of_video(file, nearest_project_root(file).as_deref(), source),
        };
        let named = (needs != VideoNeeds::default())
            .then(|| NamedVideo::of(&open_saved_hss(source, file), file))
            .flatten();
        let open = self.open.get(&resolved(file));
        let mut generators = self.of_any_file.clone();
        let mut of_video = Vec::new();
        if needs.fonts {
            let of_tab = open.and_then(|open| fonts_of_video(open.video.as_deref()?));
            let of_file = of_tab.or_else(|| named.as_ref()?.fonts());
            if of_file.is_none() {
                generators.unread_video = named.as_ref().map(|named| named.name.clone());
            }
            let fonts = of_file.or_else(|| fonts_of_video(muxed?.file));
            of_video = fonts.unwrap_or_default();
        }
        let fonts = own.chain(of_video).chain(self.fonts.iter().cloned());
        let fonts = fonts.collect();
        let service = self.font_service.clone();
        generators.fonts = service.map(|service| Arc::new(FileFonts::new(service, fonts)));
        let inputs = &mut generators.inputs;
        inputs.video_size = muxed.and_then(|muxed| muxed.size);
        if let Some(OpenFile { inputs: open, .. }) = open {
            inputs.frame_times = open.frame_times.clone();
            inputs.video_size = inputs.video_size.or(open.video_size);
            inputs.services.audio = open.services.audio.clone();
        }
        if needs.frame_times
            && inputs.frame_times.is_none()
            && let Some(read) = self.frame_times_for(named.as_ref(), muxed)
        {
            inputs.frame_times = read.frame_times;
            inputs.video_size = inputs.video_size.or(read.size);
        }
        generators.inputs.lua = match self.trusts(file) {
            true => LuaPermission::Allowed,
            false => LuaPermission::Only(Arc::new(self.remembered.in_file(file))),
        };
        generators
    }

    /// From the video that the file names, else from the one it is muxed with.
    fn frame_times_for(
        &self,
        named: Option<&NamedVideo>,
        muxed: Option<MuxedVideo<'_>>,
    ) -> Option<ReadVideo> {
        let reader = self.videos.as_ref()?;
        let stop = &self.of_any_file.inputs.stop;
        let named = named.and_then(|named| named.read(reader, stop));
        named
            .filter(|read| read.frame_times.is_some())
            .or_else(|| reader.read(muxed?.file, None, stop))
    }

    pub(crate) fn trusts(&self, file: &Path) -> bool {
        let full = absolute(file).ok();
        let folder = full.as_deref().and_then(Path::parent);
        self.trusts_all || folder.is_some_and(|folder| self.trusted.hold(&real_folder(folder)))
    }
}

fn open_files(cx: &App) -> HashMap<PathBuf, OpenFile> {
    let Some(workspace) = cx.try_global::<WorkspaceHandle>() else {
        return HashMap::new();
    };
    let workspace = workspace.0.read(cx);
    let mut videos = tab_videos(cx);
    let open = workspace.documents().into_iter().filter_map(|id| {
        let open = OpenFile {
            inputs: crate::generated_lines::inputs(id, cx),
            video: videos.remove(&id),
        };
        Some((resolved(workspace.destination(id)?), open))
    });
    open.collect()
}

/// Makes nothing of every block.
struct NoLines;

type Made = Result<Option<Vec<GeneratedAssLine>>, CompileError>;

impl GeneratorProvider for NoLines {
    fn run_templates(
        &self,
        _: &[&TemplateBlock],
        _: &KaraokeBlock,
        _: &GeneratorContext<'_>,
    ) -> Made {
        Ok(Some(Vec::new()))
    }

    fn run_graph(&self, _: &GraphBlock, _: &HssBlock, _: &GeneratorContext<'_>) -> Made {
        Ok(Some(Vec::new()))
    }

    fn run_effect(&self, _: &EffectBlock, _: &HssBlock, _: &GeneratorContext<'_>) -> Made {
        Ok(Some(Vec::new()))
    }

    fn run_motion(&self, _: &MotionBlock, _: &HssBlock, _: &GeneratorContext<'_>) -> Made {
        Ok(Some(Vec::new()))
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use gpui::{AppContext as _, TestAppContext};
    use hikari_hss_generate::LuaCodeId;
    use hikari_settings::{Defaults, SettingValue, ids};
    use hikari_shell::{SettingsEntity, SettingsHandle};

    use super::*;

    #[gpui::test]
    fn a_saved_file_runs_only_the_lua_that_its_folder_or_the_user_allows(cx: &mut TestAppContext) {
        let name = format!("hikari-saved-lua-{}", std::process::id());
        let root = std::env::temp_dir().join(name);
        for folder in ["show/subs", "away"] {
            fs::create_dir_all(root.join(folder)).unwrap();
        }
        let root = real_folder(&root);
        let (trusted, away) = (root.join("show/subs/ep.hss"), root.join("away/ep.hss"));
        let around = root.join("show/subs/../../away/ep.hss");
        let code = LuaCodeId::of([&b"code"[..]]);
        let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
        settings.update(cx, |settings, cx| {
            let folder = root.join("show").display().to_string();
            let allowed = format!("{} {}", code.as_str(), away.display());
            for (id, entry) in [(ids::TRUST_FOLDERS, folder), (ids::TRUST_HSS_LUA, allowed)] {
                let list = SettingValue::List(vec![entry]);
                settings.set(id, list, cx).unwrap();
            }
        });
        cx.update(|cx| {
            cx.set_global(SettingsHandle(settings));
            let app = SavedFileGenerators::for_app(WindowId(0), Stop::default(), cx);
            let command =
                |trusts_all| SavedFileGenerators::for_command(trusts_all, Stop::default(), cx);
            let runs = |generators: &SavedFileGenerators| {
                [&trusted, &away, &around]
                    .map(|file| generators.of(file, None).inputs.lua.allows(&code))
            };
            assert_eq!(runs(&app), [true, true, false]);
            assert_eq!(runs(&command(false)), [true, false, false]);
            assert_eq!(runs(&command(true)), [true, true, true]);
        });
        fs::remove_dir_all(root).unwrap();
    }

    const EPISODE: &str = "playres: 1920 1080

[style Default]
font: 40 Arial

@aaaaaaaa 0:01.000 0:01.500
style: Default
> Split

[effect eeeeeeee] frames
source: aaaaaaaa
animations: bake
";

    #[gpui::test]
    fn a_saved_file_is_measured_with_the_fonts_of_the_video_it_names_or_is_muxed_with(
        cx: &mut TestAppContext,
    ) {
        let name = format!("hikari-saved-fonts-{}", std::process::id());
        let root = std::env::temp_dir().join(name);
        fs::create_dir_all(&root).unwrap();
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures");
        let (file, video) = (root.join("ep.hss"), root.join("ep.mkv"));
        fs::copy(fixtures.join("matroska-muxed/multi.mkv"), &video).unwrap();
        let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
        cx.update(|cx| {
            cx.set_global(SettingsHandle(settings));
            let saved = SavedFileGenerators::for_command(false, Stop::default(), cx);
            let found = |header: &str, muxed: Option<&Path>| {
                fs::write(&file, format!("HikariSub Source 1\n{header}{EPISODE}")).unwrap();
                let muxed = muxed.map(|file| MuxedVideo { file, size: None });
                let made = saved.of(&file, muxed);
                let has_font = |fonts: &Arc<FileFonts>| {
                    let mut fonts = fonts.others.iter();
                    fonts.any(|font| font.name == "a.ttf")
                };
                (made.fonts.as_ref().is_some_and(has_font), made.unread_video)
            };
            let gone = Some("gone.mkv".to_owned());
            assert_eq!(found("", None), (false, None));
            assert_eq!(found("video: ep.mkv\n", None), (true, None));
            assert_eq!(found("video: gone.mkv\n", None), (false, gone.clone()));
            assert_eq!(found("video: gone.mkv\n", Some(&video)), (true, gone));
        });
        fs::remove_dir_all(root).unwrap();
    }
}
