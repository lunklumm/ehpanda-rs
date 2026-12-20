//! Record/Lift benchmark for the 48-page fixture gallery.
//!
//! Everything here runs against a local synthetic server with large,
//! deterministic image bytes.  No numbers from the Swift iOS build are
//! fabricated: the Swift baseline is source-derived (see docs/RECORD.md), while
//! every millisecond in the report is measured on this machine.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{anyhow, Result};
use ehpanda_core::client::ClientConfig;
use ehpanda_core::cookies::CookieStore;
use ehpanda_core::urls::is_mpv_url;
use ehpanda_core::{EhClient, GalleryHost, PreviewConfig};
use ehpanda_image::cache::{CacheConfig, DiskCacheStats, PageCacheKey};
use ehpanda_image::download::{ImageClient, ImageClientConfig};
use ehpanda_image::reader::{PageTiming, Reader, ReaderConfig, ReaderGallery};
use ehpanda_image::{ClientMetricsReport, ReaderMetricsReport};
use image::{DynamicImage, Rgba, RgbaImage};
use serde::Serialize;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use url::Url;

const GID: &str = "3103480";
const PAGE_COUNT: u32 = 48;
const SLOW_STRAGGLER_PAGE: u32 = 48;

#[derive(Debug, Clone)]
struct MockResponse {
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
    delay: Duration,
}

impl MockResponse {
    fn ok(body: Vec<u8>, content_type: &str) -> Self {
        Self {
            status: 200,
            headers: vec![("Content-Type".to_string(), content_type.to_string())],
            body,
            delay: Duration::ZERO,
        }
    }

    fn status(status: u16) -> Self {
        Self {
            status,
            headers: Vec::new(),
            body: Vec::new(),
            delay: Duration::ZERO,
        }
    }

    fn delayed(mut self, delay: Duration) -> Self {
        self.delay = delay;
        self
    }
}

type Handler = Arc<dyn Fn(&str, &str) -> MockResponse + Send + Sync>;

struct BenchServer {
    base: Url,
    counts: Arc<parking_lot::Mutex<HashMap<String, usize>>>,
}

impl BenchServer {
    async fn start(handler: Handler) -> Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let addr = listener.local_addr()?;
        let counts = Arc::new(parking_lot::Mutex::new(HashMap::new()));
        let state_counts = counts.clone();
        tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = listener.accept().await else {
                    break;
                };
                let handler = handler.clone();
                let counts = state_counts.clone();
                tokio::spawn(async move {
                    let mut buffer = Vec::new();
                    let mut buf = [0u8; 2048];
                    loop {
                        match socket.read(&mut buf).await {
                            Ok(0) => return,
                            Ok(n) => {
                                buffer.extend_from_slice(&buf[..n]);
                                if buffer.windows(4).any(|w| w == b"\r\n\r\n")
                                    || buffer.len() > 64 * 1024
                                {
                                    break;
                                }
                            }
                            Err(_) => return,
                        }
                    }
                    let head = String::from_utf8_lossy(&buffer);
                    let target = head
                        .lines()
                        .next()
                        .and_then(|line| line.split_whitespace().nth(1))
                        .unwrap_or("/");
                    let (path, query) = match target.split_once('?') {
                        Some((p, q)) => (p.to_string(), q.to_string()),
                        None => (target.to_string(), String::new()),
                    };
                    *counts.lock().entry(path.clone()).or_insert(0) += 1;
                    let response = handler(&path, &query);
                    if !response.delay.is_zero() {
                        tokio::time::sleep(response.delay).await;
                    }
                    let mut out = Vec::new();
                    out.extend_from_slice(format!("HTTP/1.1 {} X\r\n", response.status).as_bytes());
                    for (name, value) in &response.headers {
                        out.extend_from_slice(format!("{name}: {value}\r\n").as_bytes());
                    }
                    out.extend_from_slice(b"Connection: close\r\n");
                    out.extend_from_slice(
                        format!("Content-Length: {}\r\n\r\n", response.body.len()).as_bytes(),
                    );
                    if socket.write_all(&out).await.is_err() {
                        return;
                    }
                    let _ = socket.write_all(&response.body).await;
                    let _ = socket.flush().await;
                    let _ = socket.shutdown().await;
                });
            }
        });
        let base = Url::parse(&format!("http://{addr}/"))?;
        Ok(Self { base, counts })
    }

    fn snapshot(&self) -> HashMap<String, usize> {
        self.counts.lock().clone()
    }

    fn delta(&self, before: &HashMap<String, usize>, path: &str) -> usize {
        self.counts
            .lock()
            .get(path)
            .copied()
            .unwrap_or(0)
            .saturating_sub(*before.get(path).unwrap_or(&0))
    }

    fn delta_under(&self, before: &HashMap<String, usize>, prefix: &str) -> usize {
        let after = self.counts.lock();
        after
            .iter()
            .filter(|(path, _)| path.starts_with(prefix))
            .map(|(path, count)| count.saturating_sub(*before.get(path).unwrap_or(&0)))
            .sum()
    }
}

fn noise_png(width: u32, height: u32) -> Vec<u8> {
    let mut state: u64 = 0x0bad_f00d_dead_beef;
    let image = RgbaImage::from_fn(width, height, |_, _| {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        Rgba([
            (state >> 33) as u8,
            (state >> 41) as u8,
            (state >> 49) as u8,
            255,
        ])
    });
    let mut bytes = Vec::new();
    DynamicImage::ImageRgba8(image)
        .write_to(
            &mut std::io::Cursor::new(&mut bytes),
            image::ImageFormat::Png,
        )
        .expect("encode bench png");
    bytes
}

fn thumbnails_html(page_count: u32) -> String {
    let mut anchors = String::new();
    for page in 1..=page_count {
        anchors.push_str(&format!(
            r#"<a href="https://e-hentai.org/s/abc/{page}"><div title="Page {page}: p{page}.png" style="width:100px;height:145px;background:transparent url(https://img.local/thumb-{page}.png) -0px 0 no-repeat"></div></a>"#
        ));
    }
    format!(r#"<html><body><div id="gdt">{anchors}</div></body></html>"#)
}

fn image_page_html(image_url: &str) -> String {
    format!(r#"<html><body><div id="i3"><img src="{image_url}"></div></body></html>"#)
}

fn build_handler(png: Arc<Vec<u8>>, s12_calls: Arc<AtomicU64>) -> Handler {
    let thumbnails = Arc::new(thumbnails_html(PAGE_COUNT));
    Arc::new(move |path: &str, _query: &str| {
        if path == "/g/3103480/token/" {
            return MockResponse::ok(thumbnails.as_bytes().to_vec(), "text/html");
        }
        if let Some(page_str) = path.strip_prefix("/s/abc/") {
            let page: u32 = page_str.parse().unwrap_or(0);
            if page == 0 {
                return MockResponse::status(404);
            }
            let delay = if page == 1 {
                Duration::ZERO
            } else if page == SLOW_STRAGGLER_PAGE {
                Duration::from_millis(450)
            } else {
                Duration::from_millis(40)
            };
            let image_url = if page == 12 && s12_calls.fetch_add(1, Ordering::SeqCst) == 0 {
                "https://img.local/h/expired-12.png".to_string()
            } else {
                format!("https://img.local/h/{page}.png")
            };
            return MockResponse::ok(image_page_html(&image_url).into_bytes(), "text/html")
                .delayed(delay);
        }
        if path == "/h/expired-12.png" {
            return MockResponse::status(403);
        }
        if path.starts_with("/h/") && path.ends_with(".png") {
            return MockResponse::ok(png.as_ref().clone(), "image/png")
                .delayed(Duration::from_millis(3));
        }
        MockResponse::status(404)
    })
}

fn core_config(base: &Url) -> ClientConfig {
    ClientConfig {
        base_url_override: Some(base.clone()),
        max_attempts: 4,
        retry_base_delay: Duration::from_millis(20),
        max_retry_after: Duration::from_secs(1),
        connect_timeout: Duration::from_secs(2),
        request_timeout: Duration::from_secs(10),
        ..ClientConfig::default()
    }
}

fn image_config(base: &Url, cache_root: &std::path::Path) -> ImageClientConfig {
    ImageClientConfig {
        base_url_override: Some(base.clone()),
        max_attempts: 4,
        retry_base_delay: Duration::from_millis(20),
        max_retry_after: Duration::from_secs(1),
        connect_timeout: Duration::from_secs(2),
        request_timeout: Duration::from_secs(20),
        cache: CacheConfig {
            root: cache_root.to_path_buf(),
            disk_max_bytes: 2 * 1024 * 1024 * 1024,
            disk_ttl: Duration::from_secs(24 * 60 * 60),
            verify_hash_on_read: true,
            memory_decoded_max_bytes: 512 * 1024 * 1024,
        },
        ..ImageClientConfig::default()
    }
}

fn new_reader(base: &Url, cache_root: &std::path::Path) -> Result<Arc<Reader>> {
    let api = EhClient::new(GalleryHost::Ehentai, core_config(base))?;
    let cookies: CookieStore = api.cookies();
    let images = ImageClient::new(image_config(base, cache_root), cookies)?;
    let gallery = ReaderGallery {
        gid: GID.to_string(),
        gallery_url: Url::parse(&format!("https://e-hentai.org/g/{GID}/token/"))?,
        page_count: PAGE_COUNT,
        preview_config: Some(PreviewConfig {
            rows: 4,
            large: false,
        }),
    };
    Ok(Reader::new(
        api,
        images,
        gallery,
        ReaderConfig {
            prefetch_ahead: 3,
            prefetch_behind: 2,
            prefetch_concurrency: 2,
            default_batch_pages: 40,
            resolve_url_ttl: Duration::from_secs(300),
        },
    ))
}

#[derive(Debug, Clone, Serialize)]
struct RunReport {
    first_image_ready_ms: f64,
    first_image_decode_ms: f64,
    first_image_display_ms: f64,
    gallery_total_ms: f64,
    first_page_timing: Option<PageTiming>,
    reader_metrics: ReaderMetricsReport,
    image_metrics: ClientMetricsReport,
    disk_cache: DiskCacheStats,
    network_s_requests: usize,
    network_image_downloads: usize,
    duplicate_image_downloads: usize,
    prefetch_duplicate_suppressed: u64,
    recovered_failures: u64,
    pages_failed: u64,
}

async fn run_reader_phase(server: &BenchServer, cache_root: &std::path::Path) -> Result<RunReport> {
    let reader = new_reader(&server.base, cache_root)?;
    let before = server.snapshot();
    let start = Instant::now();

    // Overlapping viewport windows (what several cells' onAppear used to do):
    // the second call must not start duplicate jobs for the same pages.
    reader.set_viewport(1);
    reader.set_viewport(1);
    reader.set_viewport(1);

    let _first = reader.request_page(1).await?;
    let first_ready_ms = start.elapsed().as_secs_f64() * 1000.0;
    let decode_started = Instant::now();
    let decoded = reader.decode_page(1).await?;
    assert_eq!(decoded.width, 480);
    let first_decode_ms = decode_started.elapsed().as_secs_f64() * 1000.0;
    let first_display_ms = start.elapsed().as_secs_f64() * 1000.0;

    for page in 2..=PAGE_COUNT {
        reader.set_viewport(page);
        reader.request_page(page).await?;
    }
    let total_ms = start.elapsed().as_secs_f64() * 1000.0;

    let reader_metrics = reader.metrics_report();
    let image_stats = reader.image_client_stats().await;
    let page_timing = reader.page_timing(1);

    let network_s_requests = server.delta_under(&before, "/s/abc/");
    let network_image_downloads = server.delta_under(&before, "/h/");
    let mut duplicate_image_downloads = 0usize;
    for page in 1..=PAGE_COUNT {
        let count = server.delta(&before, &format!("/h/{page}.png"));
        duplicate_image_downloads += count.saturating_sub(1);
    }
    let expired_count = server.delta(&before, "/h/expired-12.png");
    duplicate_image_downloads += expired_count.saturating_sub(1);

    Ok(RunReport {
        first_image_ready_ms: round2(first_ready_ms),
        first_image_decode_ms: round2(first_decode_ms),
        first_image_display_ms: round2(first_display_ms),
        gallery_total_ms: round2(total_ms),
        first_page_timing: page_timing,
        prefetch_duplicate_suppressed: reader_metrics.duplicate_prefetch_suppressed,
        recovered_failures: reader_metrics.recovered_failures,
        pages_failed: reader_metrics.pages_failed,
        reader_metrics,
        image_metrics: image_stats.metrics,
        disk_cache: image_stats.disk_cache,
        network_s_requests,
        network_image_downloads,
        duplicate_image_downloads,
    })
}

#[derive(Debug, Clone, Serialize)]
struct LegacyBarrierReport {
    all_s_pages_ms: f64,
    first_image_display_ms: f64,
    note: String,
}

async fn run_legacy_barrier(
    server: &BenchServer,
    cache_root: &std::path::Path,
) -> Result<LegacyBarrierReport> {
    let api = EhClient::new(GalleryHost::Ehentai, core_config(&server.base))?;
    let cookies = api.cookies();
    let images = ImageClient::new(image_config(&server.base, cache_root), cookies)?;
    let gallery_url = Url::parse(&format!("https://e-hentai.org/g/{GID}/token/"))?;
    let start = Instant::now();
    let thumbnails = api.fetch_thumbnail_urls(&gallery_url, 0).await?;

    // Swift's GalleryNormalImageURLsRequest fan-out: spawn every /s/ request,
    // then wait for the whole TaskGroup before returning any image URL.
    let mut tasks = Vec::new();
    for page in 1..=PAGE_COUNT {
        let url = thumbnails
            .get(&page)
            .cloned()
            .ok_or_else(|| anyhow!("thumbnail missing for page {page}"))?;
        if is_mpv_url(&url) {
            return Err(anyhow!("benchmark fixture must use normal image pages"));
        }
        let api = api.clone();
        tasks.push(tokio::spawn(async move {
            api.fetch_image_page(&url, page).await
        }));
    }
    let mut first_url = None;
    for (index, task) in tasks.into_iter().enumerate() {
        let info = task.await??;
        if index == 0 {
            first_url = Some(info.image_url);
        }
    }
    let all_s_pages_ms = start.elapsed().as_secs_f64() * 1000.0;
    let first_url = first_url.ok_or_else(|| anyhow!("page 1 URL missing"))?;
    let key = PageCacheKey::new(GID, 1, first_url.as_str(), "v1");
    let image = images.fetch(key, &first_url, None, None).await?;
    let _decoded = images.decode(&image).await?;
    let first_image_display_ms = start.elapsed().as_secs_f64() * 1000.0;

    Ok(LegacyBarrierReport {
        all_s_pages_ms: round2(all_s_pages_ms),
        first_image_display_ms: round2(first_image_display_ms),
        note:
            "Rust simulation of the Swift TaskGroup batch barrier against the same local server; \
               the real Swift runtime was not built on this Windows machine"
                .to_string(),
    })
}

fn round2(value: f64) -> f64 {
    (value * 100.0).round() / 100.0
}

#[cfg(windows)]
fn peak_working_set_bytes() -> Option<u64> {
    use windows_sys::Win32::System::ProcessStatus::{
        GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS,
    };
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    unsafe {
        let mut counters: PROCESS_MEMORY_COUNTERS = std::mem::zeroed();
        counters.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
        let ok = GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, counters.cb);
        if ok != 0 {
            Some(counters.PeakWorkingSetSize as u64)
        } else {
            None
        }
    }
}

#[cfg(not(windows))]
fn peak_working_set_bytes() -> Option<u64> {
    None
}

#[derive(Serialize)]
struct Environment {
    os: String,
    arch: String,
    processor: Option<String>,
    rust_profile: &'static str,
    pages: u32,
    straggler_page: u32,
    straggler_delay_ms: u64,
    sibling_delay_ms: u64,
    image_bytes: usize,
}

#[derive(Serialize)]
struct PerfReport {
    environment: Environment,
    cold: RunReport,
    warm: RunReport,
    legacy_barrier_simulation: LegacyBarrierReport,
    peak_working_set_bytes: Option<u64>,
    notes: Vec<String>,
}

fn markdown_report(report: &PerfReport) -> String {
    let cold = &report.cold;
    let warm = &report.warm;
    let legacy = &report.legacy_barrier_simulation;
    let ttfb = |run: &RunReport| {
        run.first_page_timing
            .and_then(|timing| timing.ttfb_ms)
            .map(|v| format!("{v:.2}"))
            .unwrap_or_else(|| "n/a (disk hit)".to_string())
    };
    let peak_mb = report
        .peak_working_set_bytes
        .map(|bytes| format!("{:.1}", bytes as f64 / 1024.0 / 1024.0))
        .unwrap_or_else(|| "n/a".to_string());
    format!(
        "# EhPanda Rust — 48-page benchmark\n\n\
         Generated from a local synthetic server on this machine. Live E-Hentai was not contacted.\n\n\
         | 指标 | 冷启动（空缓存） | 暖缓存（磁盘命中） |\n\
         |---|---|---|\n\
         | 首图 TTFB（首块到达，ms） | {ttfb_cold} | {ttfb_warm} |\n\
         | 首图 ready（含解析+下载+校验，ms） | {first_ready_cold:.2} | {first_ready_warm:.2} |\n\
         | 首图解压耗时（ms） | {decode_cold:.2} | {decode_warm:.2} |\n\
         | 首图显示总时间（ms） | {display_cold:.2} | {display_warm:.2} |\n\
         | 当前页 /s/ 解析耗时（ms） | {resolve_cold} | {resolve_warm} |\n\
         | 单页下载 p50 / p95（ms） | {dl_p50_cold:.2} / {dl_p95_cold:.2} | {dl_p50_warm:.2} / {dl_p95_warm:.2} |\n\
         | 页面总耗时 p50 / p95（ms） | {total_p50_cold:.2} / {total_p95_cold:.2} | {total_p50_warm:.2} / {total_p95_warm:.2} |\n\
         | {pages} 页总完成时间（ms） | {gallery_cold:.2} | {gallery_warm:.2} |\n\
         | 预取请求 / 重复抑制数 | {pref_cold} / {dup_pref_cold} | {pref_warm} / {dup_pref_warm} |\n\
         | 图片网络请求数（含 1 次过期 URL 重试） | {net_img_cold} | {net_img_warm} |\n\
         | 重复图片下载数 | {dup_img_cold} | {dup_img_warm} |\n\
         | 磁盘缓存命中 / 未命中 | {hit_cold} / {miss_cold} | {hit_warm} / {miss_warm} |\n\
         | 缓存命中率 | {rate_cold:.1}% | {rate_warm:.1}% |\n\
         | 失败页 / 恢复成功 | {failed_cold} / {recovered_cold} | {failed_warm} / {recovered_warm} |\n\
         | 进程峰值工作集（MiB） | {peak_mb} (whole process) | |\n\n\
         ## Legacy batch-barrier simulation\n\n\
         - 全部 {pages} 个 `/s/` 请求完成（ms）：{legacy_all:.2}\n\
         - 等待整批后才显示首图（ms）：{legacy_display:.2}\n\
         - 当前页优先首图显示（冷启动，ms）：{display_cold:.2}\n\
         - 说明：{legacy_note}\n\n\
         ## Environment\n\n\
         - OS/arch: `{os}/{arch}`\n\
         - Processor: `{processor}`\n\
         - Pages: {pages}, sibling `/s/` delay {sibling_delay} ms, straggler page {straggler_page} delay {straggler_delay} ms\n\
         - Image bytes: {image_bytes}\n",
        ttfb_cold = ttfb(cold),
        ttfb_warm = ttfb(warm),
        first_ready_cold = cold.first_image_ready_ms,
        first_ready_warm = warm.first_image_ready_ms,
        decode_cold = cold.first_image_decode_ms,
        decode_warm = warm.first_image_decode_ms,
        display_cold = cold.first_image_display_ms,
        display_warm = warm.first_image_display_ms,
        resolve_cold = cold
            .first_page_timing
            .map(|t| format!("{:.2}", t.resolve_ms))
            .unwrap_or_else(|| "n/a".to_string()),
        resolve_warm = warm
            .first_page_timing
            .map(|t| format!("{:.2}", t.resolve_ms))
            .unwrap_or_else(|| "n/a".to_string()),
        dl_p50_cold = cold.reader_metrics.download_ms_p50,
        dl_p95_cold = cold.reader_metrics.download_ms_p95,
        dl_p50_warm = warm.reader_metrics.download_ms_p50,
        dl_p95_warm = warm.reader_metrics.download_ms_p95,
        total_p50_cold = cold.reader_metrics.page_total_ms_p50,
        total_p95_cold = cold.reader_metrics.page_total_ms_p95,
        total_p50_warm = warm.reader_metrics.page_total_ms_p50,
        total_p95_warm = warm.reader_metrics.page_total_ms_p95,
        pages = PAGE_COUNT,
        gallery_cold = cold.gallery_total_ms,
        gallery_warm = warm.gallery_total_ms,
        pref_cold = cold.reader_metrics.prefetch_requests,
        dup_pref_cold = cold.prefetch_duplicate_suppressed,
        pref_warm = warm.reader_metrics.prefetch_requests,
        dup_pref_warm = warm.prefetch_duplicate_suppressed,
        net_img_cold = cold.network_image_downloads,
        net_img_warm = warm.network_image_downloads,
        dup_img_cold = cold.duplicate_image_downloads,
        dup_img_warm = warm.duplicate_image_downloads,
        hit_cold = cold.image_metrics.disk_cache_hits,
        miss_cold = cold.image_metrics.cache_misses,
        hit_warm = warm.image_metrics.disk_cache_hits,
        miss_warm = warm.image_metrics.cache_misses,
        rate_cold = cold.image_metrics.cache_hit_rate * 100.0,
        rate_warm = warm.image_metrics.cache_hit_rate * 100.0,
        failed_cold = cold.pages_failed,
        recovered_cold = cold.recovered_failures,
        failed_warm = warm.pages_failed,
        recovered_warm = warm.recovered_failures,
        peak_mb = peak_mb,
        legacy_all = legacy.all_s_pages_ms,
        legacy_display = legacy.first_image_display_ms,
        legacy_note = legacy.note,
        os = report.environment.os,
        arch = report.environment.arch,
        processor = report
            .environment
            .processor
            .clone()
            .unwrap_or_else(|| "unknown".to_string()),
        sibling_delay = report.environment.sibling_delay_ms,
        straggler_page = report.environment.straggler_page,
        straggler_delay = report.environment.straggler_delay_ms,
        image_bytes = report.environment.image_bytes,
    )
}

#[tokio::main]
async fn main() -> Result<()> {
    let out_dir = std::env::args()
        .skip_while(|arg| arg != "--out-dir")
        .nth(1)
        .map(std::path::PathBuf::from);
    let png = Arc::new(noise_png(480, 720));
    let s12_calls = Arc::new(AtomicU64::new(0));
    let handler = build_handler(png.clone(), s12_calls);
    let server = BenchServer::start(handler).await?;
    let cold_dir = tempfile::tempdir()?;
    let cold = run_reader_phase(&server, cold_dir.path()).await?;
    let warm = run_reader_phase(&server, cold_dir.path()).await?;

    let legacy_dir = tempfile::tempdir()?;
    let barrier_calls = Arc::new(AtomicU64::new(0));
    let legacy_handler = build_handler(png.clone(), barrier_calls);
    let legacy_server = BenchServer::start(legacy_handler).await?;
    let legacy = run_legacy_barrier(&legacy_server, legacy_dir.path()).await?;

    let environment = Environment {
        os: std::env::consts::OS.to_string(),
        arch: std::env::consts::ARCH.to_string(),
        processor: std::env::var("PROCESSOR_IDENTIFIER").ok(),
        rust_profile: if cfg!(debug_assertions) {
            "debug"
        } else {
            "release"
        },
        pages: PAGE_COUNT,
        straggler_page: SLOW_STRAGGLER_PAGE,
        straggler_delay_ms: 450,
        sibling_delay_ms: 40,
        image_bytes: png.len(),
    };
    let report = PerfReport {
        environment,
        cold,
        warm,
        legacy_barrier_simulation: legacy,
        peak_working_set_bytes: peak_working_set_bytes(),
        notes: vec![
            "All numbers are measured against a local synthetic 48-page fixture server.".to_string(),
            "The Swift iOS build was not available on this Windows machine; no Swift runtime numbers are fabricated.".to_string(),
            "Cold run uses an empty cache directory; warm run reuses the same directory with new clients.".to_string(),
            "Page 12's first /s/ mapping points at an expired image URL (403); one refresh recovers it.".to_string(),
        ],
    };

    println!("{}", serde_json::to_string_pretty(&report)?);
    if let Some(dir) = out_dir {
        std::fs::create_dir_all(&dir)?;
        std::fs::write(
            dir.join("bench.json"),
            serde_json::to_string_pretty(&report)?,
        )?;
        std::fs::write(dir.join("bench.md"), markdown_report(&report))?;
        println!("wrote {}", dir.join("bench.json").display());
        println!("wrote {}", dir.join("bench.md").display());
    }
    Ok(())
}
