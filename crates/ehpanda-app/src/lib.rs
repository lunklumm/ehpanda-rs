//! Application layer shared by the CLI, benchmark and optional desktop client.

#[cfg(feature = "desktop")]
pub mod desktop;

use std::path::PathBuf;

use ehpanda_core::cookies::CookieStore;

/// Cookies for the GUI entry: Netscape file first, then an optional raw
/// `EHPANDA_COOKIE` header applied to both gallery hosts.  Values are never
/// logged.
pub fn cookie_store_from_env() -> CookieStore {
    let store = CookieStore::new();
    if let Some(path) = std::env::var_os("EHPANDA_COOKIE_FILE") {
        let _ = store.load_netscape_file(std::path::Path::new(&path));
    }
    if let Ok(raw) = std::env::var("EHPANDA_COOKIE") {
        if !raw.trim().is_empty() {
            store.add_raw_cookie_header(ehpanda_core::GalleryHost::Ehentai, &raw);
            store.add_raw_cookie_header(ehpanda_core::GalleryHost::Exhentai, &raw);
        }
    }
    store
}

/// Default cache root used by the GUI entry.
pub fn default_cache_root() -> PathBuf {
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        PathBuf::from(local).join("EhPandaRS").join("cache")
    } else {
        std::env::temp_dir().join("ehpanda-rs-cache")
    }
}
