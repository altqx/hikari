//! Makes the Lines of a `.hss`, or finds them in the cache or in its finished `.ass`.

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::Arc;

use gpui::{App, Global};
use hikari_document::DocumentId;
use hikari_export::ExportOptions;
use hikari_hss::{GeneratorProvider, HssId};
use hikari_hss_compile::{CompileJob, Target};
use hikari_hss_generate::{
    CacheSetup, CachedGenerators, FinishedLines, GeneratedCache, Generators, Inputs,
};
use hikari_tools_ui::hss_export::WithGenerators;

use crate::file_fonts::FileFonts;
use crate::lifecycle::hss_finished::{lines_of, may_use_finished_lines};

const CACHE_FOLDER: &str = "generated";
const LUA_VERSION: &str = include_str!("../../../ports/luajit/vcpkg.json");

struct AppCache(Arc<GeneratedCache>);

impl Global for AppCache {}

pub(crate) fn install_cache(user_cache: &Path, cx: &mut App) {
    let cache = GeneratedCache::new(user_cache.join(CACHE_FOLDER));
    cx.set_global(AppCache(Arc::new(cache)));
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
    cache: Option<Arc<GeneratedCache>>,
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
            cache: is_cached.then(|| app_cache(cx)).flatten(),
        }
    }

    pub(crate) fn for_command(inputs: Inputs, fonts: Arc<FileFonts>, cx: &App) -> Self {
        Self {
            inputs,
            finished: None,
            changed_source: None,
            fonts: Some(fonts),
            cache: app_cache(cx),
        }
    }

    pub(crate) fn for_export(document: DocumentId, cx: &App) -> WithGenerators {
        let own = Self::of(document, cx);
        WithGenerators(Arc::new(move |file, export| own.run(file, export)))
    }

    /// The families that the text of the last file is in and no font has.
    pub(crate) fn missing_fonts(&self) -> BTreeSet<String> {
        let fonts = self.fonts.as_ref();
        fonts.map(|fonts| fonts.missing()).unwrap_or_default()
    }

    /// `file` is where the `.hss` is saved, or would be.
    pub(crate) fn run<R>(&self, file: &Path, make: impl FnOnce(&dyn GeneratorProvider) -> R) -> R {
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
