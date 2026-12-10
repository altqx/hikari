use hikari_bridge_guard::{Panicked, guard};
use hikari_icon_cache::{KeyParams, Rgb};

pub struct IconCache(hikari_icon_cache::IconCache);

#[cxx::bridge(namespace = "hikari::rust::icon_cache")]
mod ffi {
    #[derive(Clone, Copy)]
    struct IconKey {
        colour_rgb: u32,
        accent_rgb: u32,
        width: u16,
        height: u16,
        mirrored: bool,
    }

    struct CacheStats {
        hits: u64,
        misses: u64,
        renders: u64,
        evictions: u64,
        entries: usize,
        bytes: usize,
    }

    extern "Rust" {
        type IconCache;

        fn new_cache(max_bytes: usize) -> Result<Box<IconCache>>;
        fn lookup(cache: &IconCache, role: &str, key: IconKey, out: &mut [u8]) -> Result<bool>;
        fn render_and_insert(
            cache: &IconCache,
            role: &str,
            key: IconKey,
            svg: &[u8],
            out: &mut [u8],
        ) -> Result<bool>;
        fn clear(cache: &IconCache) -> Result<()>;
        fn stats(cache: &IconCache) -> Result<CacheStats>;
        fn tint_svg(svg: &[u8], colour_rgb: u32, accent_rgb: u32) -> Result<Vec<u8>>;
    }
}

fn to_params(key: ffi::IconKey) -> KeyParams {
    KeyParams {
        colour: Rgb::from_u32(key.colour_rgb),
        accent: Rgb::from_u32(key.accent_rgb),
        width: key.width,
        height: key.height,
        mirrored: key.mirrored,
    }
}

fn new_cache(max_bytes: usize) -> Result<Box<IconCache>, Panicked> {
    guard(|| Box::new(IconCache(hikari_icon_cache::IconCache::new(max_bytes))))
}

fn lookup(
    cache: &IconCache,
    role: &str,
    key: ffi::IconKey,
    out: &mut [u8],
) -> Result<bool, Panicked> {
    guard(|| cache.0.lookup_into(role, to_params(key), out))
}

fn render_and_insert(
    cache: &IconCache,
    role: &str,
    key: ffi::IconKey,
    svg: &[u8],
    out: &mut [u8],
) -> Result<bool, Panicked> {
    guard(|| {
        cache
            .0
            .render_and_insert_into(role, to_params(key), svg, out)
    })
}

fn clear(cache: &IconCache) -> Result<(), Panicked> {
    guard(|| cache.0.clear())
}

fn stats(cache: &IconCache) -> Result<ffi::CacheStats, Panicked> {
    guard(|| {
        let s = cache.0.stats();
        ffi::CacheStats {
            hits: s.hits,
            misses: s.misses,
            renders: s.renders,
            evictions: s.evictions,
            entries: s.entries,
            bytes: s.bytes,
        }
    })
}

fn tint_svg(svg: &[u8], colour_rgb: u32, accent_rgb: u32) -> Result<Vec<u8>, Panicked> {
    guard(|| hikari_icon_cache::tint_svg(svg, Rgb::from_u32(colour_rgb), Rgb::from_u32(accent_rgb)))
}

#[cfg(test)]
mod tests {
    use super::*;

    const DOT: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><circle cx="8" cy="8" r="6" fill="currentColor"/></svg>"#;

    #[test]
    fn bridge_renders_caches_and_clears() {
        let cache = new_cache(64 * 1024).unwrap();
        let key = ffi::IconKey {
            colour_rgb: 0x1e2329,
            accent_rgb: 0x145c4c,
            width: 16,
            height: 16,
            mirrored: false,
        };
        let mut out = vec![0u8; 16 * 16 * 4];
        assert_eq!(lookup(&cache, "dot", key, &mut out), Ok(false));
        assert_eq!(
            render_and_insert(&cache, "dot", key, DOT, &mut out),
            Ok(true)
        );
        let mut hit = vec![0u8; 16 * 16 * 4];
        assert_eq!(lookup(&cache, "dot", key, &mut hit), Ok(true));
        assert_eq!(out, hit);
        assert_eq!(stats(&cache).unwrap().renders, 1);
        clear(&cache).unwrap();
        assert_eq!(stats(&cache).unwrap().entries, 0);
    }
}
