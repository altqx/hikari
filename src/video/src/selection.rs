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

/// The provider after `current`, and after the last one the first; `None` with fewer than two.
pub fn next_provider<'a>(current: &str, available: &'a [String]) -> Option<&'a str> {
    if available.len() < 2 {
        return None;
    }
    let shown = resolve_provider(current, available);
    let at = available.iter().position(|name| name == shown)?;
    Some(&available[(at + 1) % available.len()])
}
