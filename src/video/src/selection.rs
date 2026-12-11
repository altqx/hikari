use crate::overlay::{OverlayFrame, OverlaySize, PixelRect, RenderError, RenderSnapshot};
use crate::subtitle_render::{SubtitleRendererPort, render_overlay};
use std::time::Instant;

pub const LIBASS_PROVIDER: &str = "libass";
const VSFILTERMOD_PREFIX: &str = "vsfiltermod";

pub fn is_vsfilter_mod(provider: &str) -> bool {
    let lower = provider.to_ascii_lowercase();
    lower == VSFILTERMOD_PREFIX || lower.starts_with("vsfiltermod_")
}

/// Orders available subtitle providers with `libass` first and `VSFilterMod` last.
pub fn ordered_providers(external: &[&str]) -> Vec<String> {
    let mut normal = Vec::new();
    let mut mod_providers = Vec::new();
    for &p in external {
        if p.is_empty() || p == LIBASS_PROVIDER {
            continue;
        }
        if is_vsfilter_mod(p) {
            if !mod_providers.iter().any(|existing| existing == p) {
                mod_providers.push(p.to_owned());
            }
        } else if !normal.iter().any(|existing| existing == p) {
            normal.push(p.to_owned());
        }
    }
    let mut out = Vec::with_capacity(1 + normal.len() + mod_providers.len());
    out.push(LIBASS_PROVIDER.to_owned());
    out.extend(normal);
    out.extend(mod_providers);
    out
}

/// Resolves a requested provider name against installed providers, defaulting to `libass`.
pub fn resolve_provider<'a>(requested: &str, available: &'a [String]) -> &'a str {
    if requested.is_empty() {
        return LIBASS_PROVIDER;
    }
    if let Some(found) = available.iter().find(|p| p.as_str() == requested) {
        return found.as_str();
    }
    LIBASS_PROVIDER
}

type LogCallback = Box<dyn FnMut(&str) + Send>;
type CostObserver = Box<dyn FnMut(f64) + Send>;
type ExternalFactory = Box<dyn Fn(&str) -> Option<Box<dyn SubtitleRendererPort>> + Send>;

/// Selects between libass and optional platform external providers, logging missing providers once
/// and timing every render call.
pub struct SubtitleRendererSelection<L: SubtitleRendererPort> {
    libass: L,
    external_names: Vec<String>,
    external_factory: Option<ExternalFactory>,
    external_active: Option<(String, Box<dyn SubtitleRendererPort>)>,
    provider: String,
    missing_logged: String,
    log: Option<LogCallback>,
    cost_observer: Option<CostObserver>,
}

impl<L: SubtitleRendererPort> SubtitleRendererSelection<L> {
    pub fn new(libass: L) -> Self {
        Self {
            libass,
            external_names: Vec::new(),
            external_factory: None,
            external_active: None,
            provider: LIBASS_PROVIDER.to_owned(),
            missing_logged: String::new(),
            log: None,
            cost_observer: None,
        }
    }

    pub fn libass_mut(&mut self) -> &mut L {
        &mut self.libass
    }

    pub fn set_external_providers(
        &mut self,
        names: &[&str],
        factory: impl Fn(&str) -> Option<Box<dyn SubtitleRendererPort>> + Send + 'static,
    ) {
        self.external_names = names.iter().map(|s| (*s).to_owned()).collect();
        self.external_factory = Some(Box::new(factory));
    }

    pub fn set_log(&mut self, log: impl FnMut(&str) + Send + 'static) {
        self.log = Some(Box::new(log));
    }

    pub fn observe_cost(&mut self, observer: impl FnMut(f64) + Send + 'static) {
        self.cost_observer = Some(Box::new(observer));
    }

    pub fn providers(&self) -> Vec<String> {
        if cfg!(windows) {
            let refs: Vec<&str> = self.external_names.iter().map(String::as_str).collect();
            ordered_providers(&refs)
        } else {
            vec![LIBASS_PROVIDER.to_owned()]
        }
    }

    /// Selects a provider; returns `true` when the active provider changed.
    pub fn select(&mut self, provider: &str) -> bool {
        self.select_with_platform(provider, cfg!(windows))
    }

    /// Platform-parameterized selection for deterministic cross-platform unit tests.
    pub fn select_with_platform(&mut self, provider: &str, allow_external: bool) -> bool {
        if !allow_external {
            return false;
        }
        let refs: Vec<&str> = self.external_names.iter().map(String::as_str).collect();
        let available = ordered_providers(&refs);
        let chosen = resolve_provider(provider, &available).to_owned();
        if provider.is_empty() || chosen == provider {
            self.missing_logged.clear();
        } else if provider != self.missing_logged {
            self.missing_logged = provider.to_owned();
            if let Some(log) = &mut self.log {
                let message =
                    format!("The subtitle renderer {provider} is not installed; libass is used.");
                log(&message);
            }
        }
        if chosen == self.provider {
            return false;
        }
        if chosen == LIBASS_PROVIDER {
            self.external_active = None;
            self.provider = LIBASS_PROVIDER.to_owned();
            return true;
        }
        if let Some(factory) = &self.external_factory
            && let Some(ext) = factory(&chosen)
        {
            self.external_active = Some((chosen.clone(), ext));
            self.provider = chosen;
            return true;
        }
        self.external_active = None;
        self.provider = LIBASS_PROVIDER.to_owned();
        false
    }

    pub fn provider(&self) -> &str {
        &self.provider
    }

    pub fn active_name(&self) -> &str {
        self.external_active
            .as_ref()
            .map_or(LIBASS_PROVIDER, |(name, _)| name.as_str())
    }

    pub fn uses_libass(&self) -> bool {
        self.external_active.is_none()
    }
}

impl<L: SubtitleRendererPort> SubtitleRendererPort for SubtitleRendererSelection<L> {
    fn prepare(&mut self, snapshot: RenderSnapshot) -> Result<u64, RenderError> {
        if let Some((_, ext)) = &mut self.external_active {
            ext.prepare(snapshot)
        } else {
            self.libass.prepare(snapshot)
        }
    }

    fn render(
        &mut self,
        time_us: i64,
        width: i32,
        height: i32,
    ) -> Result<OverlayFrame, RenderError> {
        self.render_scaled(time_us, width, height, width, height)
    }

    fn render_scaled(
        &mut self,
        time_us: i64,
        width: i32,
        height: i32,
        video_width: i32,
        video_height: i32,
    ) -> Result<OverlayFrame, RenderError> {
        self.render_window(
            time_us,
            width,
            height,
            video_width,
            video_height,
            PixelRect::EMPTY,
        )
    }

    fn render_window(
        &mut self,
        time_us: i64,
        width: i32,
        height: i32,
        video_width: i32,
        video_height: i32,
        window: PixelRect,
    ) -> Result<OverlayFrame, RenderError> {
        let started = Instant::now();
        let size = OverlaySize {
            width,
            height,
            video_width,
            video_height,
            window,
        };
        let mut frame = if let Some((_, ext)) = &mut self.external_active {
            render_overlay(ext.as_mut(), time_us, size)?
        } else {
            render_overlay(&mut self.libass, time_us, size)?
        };
        let elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
        frame.cost.milliseconds = (elapsed_ms - frame.cost.count_milliseconds).max(0.0);
        if let Some(observer) = &mut self.cost_observer {
            observer(frame.cost.milliseconds);
        }
        Ok(frame)
    }
}
