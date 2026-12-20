use std::path::{Path, PathBuf};

use anyhow::{anyhow, Context, Result};
use clap::{Parser, Subcommand, ValueEnum};
use ehpanda_core::client::ClientConfig;
use ehpanda_core::cookies::CookieStore;
use ehpanda_core::{EhClient, Filter, GalleryHost, GalleryInput, GalleryListResult};
use ehpanda_image::cache::CacheConfig;
use ehpanda_image::download::{ImageClient, ImageClientConfig};
use ehpanda_image::reader::{Reader, ReaderConfig, ReaderGallery};
use serde::Serialize;
use url::Url;

#[derive(Debug, Clone, Copy, ValueEnum)]
enum HostArg {
    Ehentai,
    Exhentai,
}

impl From<HostArg> for GalleryHost {
    fn from(value: HostArg) -> Self {
        match value {
            HostArg::Ehentai => GalleryHost::Ehentai,
            HostArg::Exhentai => GalleryHost::Exhentai,
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum, PartialEq, Eq)]
enum SiteArg {
    Front,
    Popular,
    Watched,
    Favorites,
    Toplists,
}

#[derive(Parser, Debug)]
#[command(
    name = "ehpanda-cli",
    version,
    about = "EhPanda Rust client: list / detail / read (Windows CLI entry)"
)]
struct Cli {
    /// Which site host list commands and API calls target.
    #[arg(long, global = true, value_enum, default_value = "ehentai")]
    host: HostArg,
    /// Netscape cookies.txt export (for ExHentai login state).
    #[arg(long, global = true)]
    cookie_file: Option<PathBuf>,
    /// Raw Cookie header value, e.g. "ipb_member_id=...; ipb_pass_hash=...; igneous=...".
    /// Prefer --cookie-file or EHPANDA_COOKIE to keep it out of the process list.
    #[arg(long, global = true)]
    cookie: Option<String>,
    /// Cache directory (default: %LOCALAPPDATA%\EhPandaRS\cache).
    #[arg(long, global = true)]
    cache_dir: Option<PathBuf>,
    /// Test/benchmark hook: route e-hentai/exhentai/image hosts to this base URL.
    #[arg(long, global = true, hide = true)]
    base_url: Option<String>,
    /// Override the HTTP User-Agent.
    #[arg(long, global = true)]
    user_agent: Option<String>,
    /// Print machine-readable JSON.
    #[arg(long, global = true)]
    json: bool,
    /// Total attempts for retryable HTTP failures.
    #[arg(long, global = true, default_value_t = 4)]
    http_attempts: u32,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand, Debug)]
enum Command {
    /// List galleries (front page, search, popular, watched, favorites, toplists).
    List {
        #[arg(long, value_enum, default_value = "front")]
        site: SiteArg,
        /// Keyword for the search list.
        #[arg(long)]
        search: Option<String>,
        /// Cursor (`next` value) for the next page.
        #[arg(long)]
        cursor: Option<String>,
        /// Favorites folder index (-1 = all).
        #[arg(long, default_value_t = -1)]
        fav_index: i32,
        /// Toplist category index.
        #[arg(long, default_value_t = 0)]
        cat_index: u32,
        /// Toplist page number.
        #[arg(long)]
        page: Option<u32>,
        /// Maximum rows printed in text mode (0 = all).
        #[arg(long, default_value_t = 20)]
        limit: usize,
    },
    /// Fetch and print one gallery's detail page.
    Detail { gallery: String },
    /// Open the reader and load actual reading pages (resolves /s/, downloads, validates, optionally decodes).
    Read {
        gallery: String,
        #[arg(long, default_value_t = 1)]
        start: u32,
        #[arg(long, default_value_t = 1)]
        count: u32,
        /// Read every page from 1..=page_count.
        #[arg(long)]
        all: bool,
        #[arg(long, default_value_t = 2)]
        prefetch_ahead: u32,
        #[arg(long, default_value_t = 2)]
        prefetch_behind: u32,
        #[arg(long, default_value_t = 2)]
        prefetch_concurrency: usize,
        /// Skip the decode step (download + header validation only).
        #[arg(long)]
        no_decode: bool,
        /// Save validated image files into this directory.
        #[arg(long)]
        out: Option<PathBuf>,
    },
}

fn default_cache_dir() -> PathBuf {
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        PathBuf::from(local).join("EhPandaRS").join("cache")
    } else {
        std::env::temp_dir().join("ehpanda-rs-cache")
    }
}

fn make_cookie_store(cli: &Cli) -> Result<CookieStore> {
    let store = CookieStore::new();
    if let Some(path) = &cli.cookie_file {
        let loaded = store
            .load_netscape_file(path)
            .map_err(|e| anyhow!(e.to_string()))
            .with_context(|| format!("load cookie file {}", path.display()))?;
        tracing::info!(cookies = loaded, "loaded cookies file");
    }
    let raw = cli
        .cookie
        .clone()
        .or_else(|| std::env::var("EHPANDA_COOKIE").ok());
    if let Some(raw) = raw {
        if !raw.trim().is_empty() {
            // Apply to both hosts so an ExHentai gallery URL works without
            // repeating the flag; values are never logged.
            store.add_raw_cookie_header(GalleryHost::Ehentai, &raw);
            store.add_raw_cookie_header(GalleryHost::Exhentai, &raw);
        }
    }
    Ok(store)
}

fn base_override(cli: &Cli) -> Result<Option<Url>> {
    cli.base_url
        .as_deref()
        .map(|value| Url::parse(value).context("invalid --base-url"))
        .transpose()
}

fn core_config(cli: &Cli, base: Option<Url>) -> ClientConfig {
    let defaults = ClientConfig::default();
    ClientConfig {
        max_attempts: cli.http_attempts.max(1),
        user_agent: cli
            .user_agent
            .clone()
            .unwrap_or_else(|| defaults.user_agent.clone()),
        base_url_override: base,
        ..defaults
    }
}

fn image_config(cli: &Cli, base: Option<Url>, cache_root: PathBuf) -> ImageClientConfig {
    let defaults = ImageClientConfig::default();
    ImageClientConfig {
        base_url_override: base,
        max_attempts: cli.http_attempts.max(1),
        user_agent: cli
            .user_agent
            .clone()
            .unwrap_or_else(|| defaults.user_agent.clone()),
        cache: CacheConfig {
            root: cache_root,
            ..CacheConfig::default()
        },
        ..defaults
    }
}

struct Clients {
    api: EhClient,
    images: ImageClient,
}

async fn build_clients(cli: &Cli, host: GalleryHost) -> Result<Clients> {
    let cookies = make_cookie_store(cli)?;
    let base = base_override(cli)?;
    let api = EhClient::with_cookies(host, core_config(cli, base.clone()), cookies.clone())
        .map_err(|e| anyhow!(e.to_string()))?;
    let cache_root = cli.cache_dir.clone().unwrap_or_else(default_cache_dir);
    let images = ImageClient::new(image_config(cli, base, cache_root), cookies)
        .map_err(|e| anyhow!(e.to_string()))?;
    Ok(Clients { api, images })
}

#[derive(Serialize)]
struct ReadPageSummary {
    page: u32,
    ok: bool,
    width: Option<u32>,
    height: Option<u32>,
    animated: Option<bool>,
    bytes: Option<u64>,
    cache_path: Option<String>,
    saved_to: Option<String>,
    error: Option<String>,
    status: String,
}

#[derive(Serialize)]
struct ReadSummary {
    gid: String,
    title: String,
    page_count: u32,
    pages: Vec<ReadPageSummary>,
    reader_metrics: ehpanda_image::ReaderMetricsReport,
    image_metrics: ehpanda_image::ClientMetricsReport,
    disk_cache: ehpanda_image::cache::DiskCacheStats,
    page_timings: Vec<ehpanda_image::PageTiming>,
}

fn setup_logging() {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("warn"));
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .try_init();
}

fn extension_for_format(format: &str) -> &str {
    match format {
        "jpeg" => "jpg",
        "png" => "png",
        "gif" => "gif",
        "webp" => "webp",
        "avif" => "avif",
        "bmp" => "bmp",
        _ => "img",
    }
}

#[tokio::main]
async fn main() {
    setup_logging();
    if let Err(error) = run().await {
        eprintln!("error: {error:#}");
        std::process::exit(1);
    }
}

async fn run() -> Result<()> {
    let cli = Cli::parse();
    match &cli.command {
        Command::List {
            site,
            search,
            cursor,
            fav_index,
            cat_index,
            page,
            limit,
        } => {
            run_list(
                &cli,
                *site,
                search.as_deref(),
                cursor.as_deref(),
                *fav_index,
                *cat_index,
                *page,
                *limit,
            )
            .await
        }
        Command::Detail { gallery } => run_detail(&cli, gallery).await,
        Command::Read {
            gallery,
            start,
            count,
            all,
            prefetch_ahead,
            prefetch_behind,
            prefetch_concurrency,
            no_decode,
            out,
        } => {
            run_read(
                &cli,
                gallery,
                *start,
                *count,
                *all,
                *prefetch_ahead,
                *prefetch_behind,
                *prefetch_concurrency,
                *no_decode,
                out.as_deref(),
            )
            .await
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn run_list(
    cli: &Cli,
    site: SiteArg,
    search: Option<&str>,
    cursor: Option<&str>,
    fav_index: i32,
    cat_index: u32,
    page: Option<u32>,
    limit: usize,
) -> Result<()> {
    let host: GalleryHost = cli.host.into();
    let clients = build_clients(cli, host).await?;
    let filter = Filter::default();
    let result: GalleryListResult = if let Some(keyword) = search {
        clients
            .api
            .fetch_search(keyword, &filter, cursor)
            .await
            .map_err(|e| anyhow!(e.user_message_zh()))?
    } else {
        match site {
            SiteArg::Front => clients
                .api
                .fetch_front_page(&filter, cursor)
                .await
                .map_err(|e| anyhow!(e.user_message_zh()))?,
            SiteArg::Popular => GalleryListResult {
                page_number: Default::default(),
                date_seek_navigation: None,
                galleries: clients
                    .api
                    .fetch_popular(&filter)
                    .await
                    .map_err(|e| anyhow!(e.user_message_zh()))?,
            },
            SiteArg::Watched => clients
                .api
                .fetch_watched(&filter, "", cursor)
                .await
                .map_err(|e| anyhow!(e.user_message_zh()))?,
            SiteArg::Favorites => {
                let favorites = clients
                    .api
                    .fetch_favorites(fav_index, "", None, cursor)
                    .await
                    .map_err(|e| anyhow!(e.user_message_zh()))?;
                GalleryListResult {
                    page_number: favorites.page_number,
                    date_seek_navigation: favorites.date_seek_navigation,
                    galleries: favorites.galleries,
                }
            }
            SiteArg::Toplists => {
                let (page_number, galleries) = clients
                    .api
                    .fetch_toplists(cat_index, page)
                    .await
                    .map_err(|e| anyhow!(e.user_message_zh()))?;
                GalleryListResult {
                    page_number,
                    date_seek_navigation: None,
                    galleries,
                }
            }
        }
    };

    if cli.json {
        println!("{}", serde_json::to_string_pretty(&result)?);
        return Ok(());
    }
    let pager = &result.page_number;
    println!(
        "{} galleries (current page {}, max {}, next cursor {})",
        result.galleries.len(),
        pager.current,
        pager.maximum,
        pager.next_cursor.as_deref().unwrap_or("-")
    );
    let shown = if limit == 0 {
        result.galleries.len()
    } else {
        limit.min(result.galleries.len())
    };
    for gallery in result.galleries.iter().take(shown) {
        println!(
            "{}\t{}\t{} pages\t{:.2}\t{}\t{}\t{}",
            gallery.gid,
            gallery.token,
            gallery.page_count,
            gallery.rating,
            gallery.category.raw(),
            gallery.title,
            gallery.uploader.as_deref().unwrap_or("-")
        );
    }
    Ok(())
}

async fn run_detail(cli: &Cli, gallery: &str) -> Result<()> {
    let default_host: GalleryHost = cli.host.into();
    let input = GalleryInput::parse(gallery, default_host)
        .ok_or_else(|| anyhow!("invalid gallery URL/ID: {gallery}"))?;
    let clients = build_clients(cli, input.host).await?;
    let response = clients
        .api
        .fetch_gallery_detail(&input.gid, &input.url)
        .await
        .map_err(|e| anyhow!(e.user_message_zh()))?;

    if cli.json {
        println!("{}", serde_json::to_string_pretty(&response)?);
        return Ok(());
    }
    let detail = &response.detail;
    println!("gid: {}", detail.gid);
    println!("title: {}", detail.title);
    if let Some(jpn) = &detail.jpn_title {
        println!("jpn title: {jpn}");
    }
    println!(
        "canonical url: {}",
        response
            .gallery_url
            .as_ref()
            .map(|u| u.as_str())
            .unwrap_or("-")
    );
    println!(
        "rating: {:.2} ({} votes)",
        detail.rating, detail.rating_count
    );
    println!("category: {}", detail.category.raw());
    println!("language: {}", detail.language.raw());
    println!("uploader: {}", detail.uploader);
    println!("pages: {}", detail.page_count);
    println!("size: {:.1} {}", detail.size_count, detail.size_type);
    println!("favorited: {}", detail.favorited_count);
    println!("posted: {}", detail.posted_date);
    println!("visibility: {:?}", detail.visibility);
    println!("tags: {}", response.state.tags.len());
    for tag in &response.state.tags {
        println!("  [{}]", tag.raw_namespace);
        for content in &tag.contents {
            println!("    {}", content.text);
        }
    }
    println!("preview urls: {}", response.state.preview_urls.len());
    if let Some(config) = &response.state.preview_config {
        println!(
            "preview config: rows={} large={} batch={}",
            config.rows,
            config.large,
            config.batch_size()
        );
    }
    println!("comments: {}", response.state.comments.len());
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn run_read(
    cli: &Cli,
    gallery: &str,
    start: u32,
    count: u32,
    all: bool,
    prefetch_ahead: u32,
    prefetch_behind: u32,
    prefetch_concurrency: usize,
    no_decode: bool,
    out: Option<&Path>,
) -> Result<()> {
    let default_host: GalleryHost = cli.host.into();
    let input = GalleryInput::parse(gallery, default_host)
        .ok_or_else(|| anyhow!("invalid gallery URL/ID: {gallery}"))?;
    let clients = build_clients(cli, input.host).await?;
    let detail = clients
        .api
        .fetch_gallery_detail(&input.gid, &input.url)
        .await
        .map_err(|e| anyhow!(e.user_message_zh()))?;
    let page_count = detail.detail.page_count;
    if page_count == 0 {
        return Err(anyhow!("gallery has zero pages"));
    }
    let canonical_url = detail
        .gallery_url
        .clone()
        .unwrap_or_else(|| input.url.clone());
    let reader_gallery = ReaderGallery {
        gid: input.gid.clone(),
        gallery_url: canonical_url,
        page_count,
        preview_config: detail.state.preview_config,
    };
    let reader_config = ReaderConfig {
        prefetch_ahead,
        prefetch_behind,
        prefetch_concurrency,
        ..ReaderConfig::default()
    };
    let reader = Reader::new(
        clients.api.clone(),
        clients.images.clone(),
        reader_gallery,
        reader_config,
    );

    let pages: Vec<u32> = if all {
        (1..=page_count).collect()
    } else {
        let end = start
            .saturating_add(count.saturating_sub(1))
            .min(page_count);
        if start == 0 || start > page_count {
            return Err(anyhow!(
                "page out of range: {start} (gallery has {page_count})"
            ));
        }
        (start..=end).collect()
    };
    if let Some(dir) = out {
        std::fs::create_dir_all(dir)
            .with_context(|| format!("create output dir {}", dir.display()))?;
    }

    let mut summaries = Vec::new();
    let mut failed_pages = 0usize;
    for page in pages {
        reader.set_viewport(page);
        let result = reader.request_page(page).await;
        let mut summary = ReadPageSummary {
            page,
            ok: false,
            width: None,
            height: None,
            animated: None,
            bytes: None,
            cache_path: None,
            saved_to: None,
            error: None,
            status: String::new(),
        };
        match result {
            Ok(image) => {
                summary.ok = true;
                summary.width = Some(image.meta.width);
                summary.height = Some(image.meta.height);
                summary.animated = Some(image.meta.animated);
                summary.bytes = Some(image.meta.byte_len);
                summary.cache_path = Some(image.path.display().to_string());
                if let Some(dir) = out {
                    let extension = extension_for_format(&image.meta.format);
                    let target = dir.join(format!("page_{:04}.{extension}", page));
                    std::fs::copy(&image.path, &target)
                        .with_context(|| format!("save {}", target.display()))?;
                    summary.saved_to = Some(target.display().to_string());
                }
                if !no_decode {
                    match reader.decode_page(page).await {
                        Ok(decoded) => {
                            summary.width = Some(decoded.width);
                            summary.height = Some(decoded.height);
                            summary.animated = Some(decoded.animated);
                        }
                        Err(error) => {
                            summary.ok = false;
                            summary.error = Some(error.user_message_zh());
                        }
                    }
                }
                summary.status = if summary.ok {
                    "ready".to_string()
                } else {
                    "decode_failed".to_string()
                };
            }
            Err(error) => {
                summary.status = reader.status(page).label_zh();
                summary.error = Some(error.user_message_zh());
            }
        }
        if !summary.ok {
            failed_pages += 1;
        }

        if cli.json {
            summaries.push(summary);
        } else {
            let location = summary
                .saved_to
                .as_deref()
                .or(summary.cache_path.as_deref())
                .unwrap_or("-");
            match (&summary.error, summary.width, summary.height) {
                (None, Some(width), Some(height)) => println!(
                    "[page {page}] 已就绪 {}x{} {} bytes -> {location}",
                    width,
                    height,
                    summary.bytes.unwrap_or(0)
                ),
                (Some(error), _, _) => println!("[page {page}] 失败：{error}"),
                _ => println!("[page {page}] {}", summary.status),
            }
        }
    }

    let reader_metrics = reader.metrics_report();
    let image_stats = reader.image_client_stats().await;
    if cli.json {
        let summary = ReadSummary {
            gid: input.gid,
            title: detail.detail.title,
            page_count,
            pages: summaries,
            reader_metrics,
            image_metrics: image_stats.metrics,
            disk_cache: image_stats.disk_cache,
            page_timings: reader.all_page_timings(),
        };
        println!("{}", serde_json::to_string_pretty(&summary)?);
    } else {
        println!(
            "metrics: resolve p50/p95 {:.1}/{:.1} ms, download p50/p95 {:.1}/{:.1} ms, page total p50 {:.1} ms",
            reader_metrics.resolve_ms_p50,
            reader_metrics.resolve_ms_p95,
            reader_metrics.download_ms_p50,
            reader_metrics.download_ms_p95,
            reader_metrics.page_total_ms_p50
        );
        println!(
            "prefetch: requests={}, duplicate suppressed={}, cancelled={}; disk hit rate={:.1}% ({} hits, {} misses)",
            reader_metrics.prefetch_requests,
            reader_metrics.duplicate_prefetch_suppressed,
            reader_metrics.prefetch_cancelled,
            image_stats.metrics.cache_hit_rate * 100.0,
            image_stats.metrics.disk_cache_hits,
            image_stats.metrics.cache_misses
        );
    }
    if failed_pages > 0 {
        return Err(anyhow!("{failed_pages} page(s) failed"));
    }
    Ok(())
}
