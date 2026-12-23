//! Makes the Lines of a `.hss`, or finds them in the cache or in its finished `.ass`.

use std::path::Path;
use std::sync::Arc;

use gpui::{App, Global};
use hikari_document::DocumentId;
use hikari_export::ExportOptions;
use hikari_fonts::{FontServiceEnvironment, FontServicePort};
use hikari_fonts_ui::FontServiceGlobal;
use hikari_hss::{GeneratorProvider, HssId};
use hikari_hss_compile::{CompileJob, Target};
use hikari_hss_generate::{
    CacheSetup, CachedGenerators, FinishedLines, GeneratedCache, Generators, Inputs, InstalledFonts,
};
use hikari_tools_ui::hss_export::WithGenerators;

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

fn installed_fonts(service: Arc<dyn FontServicePort>) -> Arc<InstalledFonts> {
    Arc::new(InstalledFonts::new(
        service,
        FontServiceEnvironment::default(),
    ))
}

/// What makes the Lines of one `.hss`. Any thread can use it.
#[derive(Clone, Default)]
pub(crate) struct LineGenerators {
    pub inputs: Inputs,
    pub finished: Option<Arc<FinishedLines>>,
    /// The source whose Lines the user changes one by one.
    changed_source: Option<HssId>,
    fonts: Option<Arc<InstalledFonts>>,
    cache: Option<Arc<GeneratedCache>>,
}

impl LineGenerators {
    pub(crate) fn of(document: DocumentId, cx: &App) -> Self {
        let service = cx.try_global::<FontServiceGlobal>();
        let is_cached = may_use_finished_lines(document, cx);
        Self {
            inputs: crate::generated_lines::inputs(document, cx),
            finished: lines_of(document, cx),
            changed_source: crate::generated_lines::changed_source(document, cx),
            fonts: service.map(|service| installed_fonts(Arc::clone(&service.0))),
            cache: is_cached.then(|| app_cache(cx)).flatten(),
        }
    }

    pub(crate) fn for_command(inputs: Inputs, fonts: Arc<dyn FontServicePort>, cx: &App) -> Self {
        Self {
            inputs,
            finished: None,
            changed_source: None,
            fonts: Some(installed_fonts(fonts)),
            cache: app_cache(cx),
        }
    }

    pub(crate) fn for_export(document: DocumentId, cx: &App) -> WithGenerators {
        let own = Self::of(document, cx);
        WithGenerators(Arc::new(move |file, export| own.run(file, export)))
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
        let generators = Generators {
            inputs: self.inputs.clone(),
        };
        use_it(CacheSetup {
            generators: &generators,
            inputs: &self.inputs,
            file,
            app_version: &crate::app_version(),
            lua_version: LUA_VERSION,
            fonts: self.fonts.as_deref(),
            cache: self.cache.as_deref(),
            finished: self.finished.as_deref(),
        })
    }
}
