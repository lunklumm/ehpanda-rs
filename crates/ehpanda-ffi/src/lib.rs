//! C ABI used by the iOS SwiftUI shell (`ios/EhPandaRS`).
//!
//! All functions are synchronous and safe to call from a background Swift
//! task.  A private Tokio runtime keeps the reader's prefetch jobs alive
//! between calls.  JSON strings returned to Swift must be released with
//! `ehpanda_free_string`.

use std::ffi::{CStr, CString};
use std::os::raw::c_char;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::{Arc, OnceLock};

use ehpanda_core::client::ClientConfig;
use ehpanda_core::cookies::CookieStore;
use ehpanda_core::{EhClient, GalleryHost, GalleryInput};
use ehpanda_image::download::{ImageClient, ImageClientConfig};
use ehpanda_image::reader::{Reader, ReaderConfig, ReaderGallery};
use parking_lot::Mutex;
use serde::Serialize;
use tokio::runtime::Runtime;

const IOS_USER_AGENT: &str =
    "Mozilla/5.0 (iPhone; CPU iPhone OS 17_0 like Mac OS X) AppleWebKit/605.1.15 \
     (KHTML, like Gecko) Version/17.0 Mobile/15E148 Safari/604.1";

struct Session {
    reader: Arc<Reader>,
    page_count: u32,
}

fn runtime() -> &'static Runtime {
    static RUNTIME: OnceLock<Runtime> = OnceLock::new();
    RUNTIME.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .thread_name("ehpanda-ffi")
            .build()
            .expect("tokio runtime")
    })
}

fn session() -> &'static Mutex<Option<Session>> {
    static SESSION: OnceLock<Mutex<Option<Session>>> = OnceLock::new();
    SESSION.get_or_init(|| Mutex::new(None))
}

#[derive(Serialize)]
struct ErrorResponse {
    ok: bool,
    error: String,
}

#[derive(Serialize)]
struct OpenResponse {
    ok: bool,
    gid: String,
    title: String,
    jp_title: Option<String>,
    page_count: u32,
    rating: f32,
    uploader: String,
    category: String,
    gallery_url: String,
}

#[derive(Serialize)]
struct PageResponse {
    ok: bool,
    page: u32,
    width: u32,
    height: u32,
    byte_len: u64,
    path: String,
    animated: bool,
}

fn to_c_string(json: &str) -> *mut c_char {
    let safe = json.replace('\0', " ");
    match CString::new(safe) {
        Ok(value) => value.into_raw(),
        Err(_) => std::ptr::null_mut(),
    }
}

fn error_json(message: &str) -> *mut c_char {
    let response = ErrorResponse {
        ok: false,
        error: message.to_string(),
    };
    to_c_string(
        &serde_json::to_string(&response)
            .unwrap_or_else(|_| "{\"ok\":false,\"error\":\"serialization failed\"}".to_string()),
    )
}

fn read_c_string(ptr: *const c_char) -> Option<String> {
    if ptr.is_null() {
        return None;
    }
    unsafe { CStr::from_ptr(ptr) }
        .to_str()
        .ok()
        .map(|value| value.to_string())
}

fn client_config() -> ClientConfig {
    ClientConfig {
        user_agent: IOS_USER_AGENT.to_string(),
        ..ClientConfig::default()
    }
}

fn image_config() -> ImageClientConfig {
    ImageClientConfig {
        user_agent: IOS_USER_AGENT.to_string(),
        ..ImageClientConfig::default()
    }
}

async fn open_gallery_inner(input: &str, cookie_header: &str) -> Result<OpenResponse, String> {
    let gallery = GalleryInput::parse(input, GalleryHost::Ehentai)
        .ok_or_else(|| "无法解析画廊 URL 或 gid".to_string())?;
    let cookies = CookieStore::new();
    if !cookie_header.trim().is_empty() {
        cookies.add_raw_cookie_header(GalleryHost::Ehentai, cookie_header);
        cookies.add_raw_cookie_header(GalleryHost::Exhentai, cookie_header);
    }
    let api = EhClient::with_cookies(gallery.host, client_config(), cookies.clone())
        .map_err(|error| error.user_message_zh())?;
    let detail = api
        .fetch_gallery_detail(&gallery.gid, &gallery.url)
        .await
        .map_err(|error| error.user_message_zh())?;
    let canonical = detail
        .gallery_url
        .clone()
        .unwrap_or_else(|| gallery.url.clone());
    let images =
        ImageClient::new(image_config(), cookies).map_err(|error| error.user_message_zh())?;
    let reader_gallery =
        ReaderGallery::from_detail(gallery.gid.clone(), canonical.clone(), &detail);
    let reader = Reader::new(api, images, reader_gallery, ReaderConfig::default());
    let response = OpenResponse {
        ok: true,
        gid: gallery.gid.clone(),
        title: detail.detail.title.clone(),
        jp_title: detail.detail.jpn_title.clone(),
        page_count: detail.detail.page_count,
        rating: detail.detail.rating,
        uploader: detail.detail.uploader.clone(),
        category: detail.detail.category.raw().to_string(),
        gallery_url: canonical.to_string(),
    };
    *session().lock() = Some(Session {
        reader,
        page_count: detail.detail.page_count,
    });
    Ok(response)
}

fn request_page_inner(page: u32) -> Result<PageResponse, String> {
    let current = {
        let guard = session().lock();
        let Some(current) = guard.as_ref() else {
            return Err("画廊尚未加载".to_string());
        };
        (current.reader.clone(), current.page_count)
    };
    let (reader, page_count) = current;
    if page == 0 || page > page_count {
        return Err(format!("页码无效：{page}（共 {page_count} 页）"));
    }
    runtime().block_on(async move {
        reader.set_viewport(page);
        let image = reader
            .request_page(page)
            .await
            .map_err(|error| error.user_message_zh())?;
        Ok(PageResponse {
            ok: true,
            page,
            width: image.meta.width,
            height: image.meta.height,
            byte_len: image.meta.byte_len,
            path: image.path.display().to_string(),
            animated: image.meta.animated,
        })
    })
}

/// Opens a gallery and prepares the running reader.  `cookie_header` may be
/// empty or a raw `k=v; k2=v2` Cookie header; it is never logged.  Returns a
/// JSON `OpenResponse` or `{ok:false,error}`.
#[no_mangle]
pub extern "C" fn ehpanda_open_gallery(
    cookie_header: *const c_char,
    gallery_input: *const c_char,
) -> *mut c_char {
    let result = catch_unwind(AssertUnwindSafe(|| {
        let input = read_c_string(gallery_input).unwrap_or_default();
        let cookie = read_c_string(cookie_header).unwrap_or_default();
        let response = runtime().block_on(open_gallery_inner(&input, &cookie));
        match response {
            Ok(value) => serde_json::to_string(&value).unwrap_or_else(|_| {
                "{\"ok\":false,\"error\":\"serialization failed\"}".to_string()
            }),
            Err(message) => serde_json::to_string(&ErrorResponse {
                ok: false,
                error: message,
            })
            .unwrap_or_else(|_| "{\"ok\":false,\"error\":\"serialization failed\"}".to_string()),
        }
    }));
    match result {
        Ok(json) => to_c_string(&json),
        Err(_) => error_json("内部错误（Rust panic）"),
    }
}

/// Loads one page (current page first; siblings are prefetched in the
/// background by the reader).  Returns a JSON `PageResponse` or
/// `{ok:false,error}`.
#[no_mangle]
pub extern "C" fn ehpanda_request_page(page: u32) -> *mut c_char {
    let result = catch_unwind(AssertUnwindSafe(|| request_page_inner(page)));
    match result {
        Ok(Ok(response)) => {
            to_c_string(&serde_json::to_string(&response).unwrap_or_else(|_| {
                "{\"ok\":false,\"error\":\"serialization failed\"}".to_string()
            }))
        }
        Ok(Err(message)) => error_json(&message),
        Err(_) => error_json("内部错误（Rust panic）"),
    }
}

/// Drops the current gallery/reader.  In-flight prefetch jobs are cancelled
/// when their last Arc is released.
#[no_mangle]
pub extern "C" fn ehpanda_close_gallery() {
    *session().lock() = None;
}

/// Frees a string returned by `ehpanda_open_gallery` / `ehpanda_request_page`.
///
/// # Safety
///
/// `ptr` must be null or a pointer previously returned by this library that has
/// not already been freed.  Passing any other pointer is undefined behaviour.
#[no_mangle]
pub unsafe extern "C" fn ehpanda_free_string(ptr: *mut c_char) {
    if !ptr.is_null() {
        drop(CString::from_raw(ptr));
    }
}

/// Returns a heap-allocated version string (free with `ehpanda_free_string`).
#[no_mangle]
pub extern "C" fn ehpanda_version() -> *mut c_char {
    to_c_string(env!("CARGO_PKG_VERSION"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_responses_are_valid_json() {
        let ptr = error_json("boom");
        let text = unsafe { CStr::from_ptr(ptr) }.to_str().unwrap().to_string();
        unsafe { ehpanda_free_string(ptr) };
        let value: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(value["ok"], false);
        assert_eq!(value["error"], "boom");
    }

    #[test]
    fn request_page_without_session_reports_error() {
        *session().lock() = None;
        let ptr = ehpanda_request_page(1);
        let text = unsafe { CStr::from_ptr(ptr) }.to_str().unwrap().to_string();
        unsafe { ehpanda_free_string(ptr) };
        let value: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(value["ok"], false);
        assert!(value["error"].as_str().unwrap().contains("尚未加载"));
    }
}
