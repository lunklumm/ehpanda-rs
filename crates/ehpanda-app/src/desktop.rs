//! Minimal egui/eframe reader window.
//!
//! The UI thread only renders and forwards commands; network, validation,
//! caching and decoding all run inside the shared `Reader` on a Tokio runtime.

use eframe::egui;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use ehpanda_core::client::ClientConfig;
use ehpanda_core::cookies::CookieStore;
use ehpanda_core::{EhClient, GalleryHost, GalleryInput};
use ehpanda_image::cache::CacheConfig;
use ehpanda_image::download::{ImageClient, ImageClientConfig};
use ehpanda_image::reader::{Reader, ReaderConfig, ReaderGallery};
use tokio::sync::mpsc;

use crate::{cookie_store_from_env, default_cache_root};

struct LoadedGallery {
    reader: Arc<Reader>,
    title: String,
    page_count: u32,
    textures: HashMap<u32, egui::TextureHandle>,
    sizes: HashMap<u32, [u32; 2]>,
}

struct LoadedInfo {
    reader: Arc<Reader>,
    title: String,
    page_count: u32,
}

enum UiEvent {
    Loaded {
        generation: u64,
        result: Result<LoadedInfo, String>,
    },
    PageDecoded {
        generation: u64,
        page: u32,
        width: u32,
        height: u32,
        rgba: Vec<u8>,
        animated: bool,
    },
    PageFailed {
        generation: u64,
        page: u32,
        message: String,
    },
}

struct EhpandaApp {
    runtime: tokio::runtime::Runtime,
    cookies: CookieStore,
    cache_root: PathBuf,
    base_override: Option<url::Url>,
    input: String,
    message: String,
    generation: u64,
    loaded: Option<LoadedGallery>,
    current_page: u32,
    loading_page: Option<u32>,
    last_animated: bool,
    tx: mpsc::UnboundedSender<UiEvent>,
    rx: mpsc::UnboundedReceiver<UiEvent>,
}

impl EhpandaApp {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        cc.egui_ctx.set_visuals(egui::Visuals::dark());
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("tokio runtime");
        let (tx, rx) = mpsc::unbounded_channel();
        Self {
            runtime,
            cookies: cookie_store_from_env(),
            cache_root: default_cache_root(),
            base_override: std::env::var("EHPANDA_BASE_URL")
                .ok()
                .and_then(|value| url::Url::parse(&value).ok()),
            input: std::env::var("EHPANDA_GALLERY").unwrap_or_default(),
            message: "输入画廊 URL 或 gid，然后点“加载”".to_string(),
            generation: 0,
            loaded: None,
            current_page: 0,
            loading_page: None,
            last_animated: false,
            tx,
            rx,
        }
    }

    fn core_config(&self) -> ClientConfig {
        ClientConfig {
            base_url_override: self.base_override.clone(),
            ..ClientConfig::default()
        }
    }

    fn image_config(&self) -> ImageClientConfig {
        ImageClientConfig {
            base_url_override: self.base_override.clone(),
            cache: CacheConfig {
                root: self.cache_root.clone(),
                ..CacheConfig::default()
            },
            ..ImageClientConfig::default()
        }
    }

    fn load_gallery(&mut self) {
        let text = self.input.trim().to_string();
        let Some(input) = GalleryInput::parse(&text, GalleryHost::Ehentai) else {
            self.message = "无法解析画廊 URL 或 gid".to_string();
            return;
        };
        self.generation += 1;
        let generation = self.generation;
        self.loaded = None;
        self.current_page = 0;
        self.loading_page = None;
        self.message = "加载详情…".to_string();
        let cookies = self.cookies.clone();
        let core_config = self.core_config();
        let image_config = self.image_config();
        let tx = self.tx.clone();
        self.runtime.spawn(async move {
            let result = load_in_background(input, core_config, image_config, cookies).await;
            let _ = tx.send(UiEvent::Loaded { generation, result });
        });
    }

    fn show_page(&mut self, page: u32) {
        let Some(loaded) = self.loaded.as_mut() else {
            return;
        };
        if page == 0 || page > loaded.page_count {
            return;
        }
        loaded.reader.set_viewport(page);
        self.current_page = page;
        if loaded.textures.contains_key(&page) {
            self.loading_page = None;
            self.message = format!("第 {page} 页（已解码）");
            return;
        }
        self.loading_page = Some(page);
        self.message = format!("第 {page} 页加载中…");
        let reader = loaded.reader.clone();
        let generation = self.generation;
        let tx = self.tx.clone();
        self.runtime.spawn(async move {
            match reader.decode_page(page).await {
                Ok(decoded) => {
                    let _ = tx.send(UiEvent::PageDecoded {
                        generation,
                        page,
                        width: decoded.width,
                        height: decoded.height,
                        rgba: decoded.rgba.clone(),
                        animated: decoded.animated,
                    });
                }
                Err(error) => {
                    let _ = tx.send(UiEvent::PageFailed {
                        generation,
                        page,
                        message: error.user_message_zh(),
                    });
                }
            }
        });
    }

    fn handle_events(&mut self, ctx: &egui::Context) {
        while let Ok(event) = self.rx.try_recv() {
            match event {
                UiEvent::Loaded { generation, result } => {
                    if generation != self.generation {
                        continue;
                    }
                    match result {
                        Ok(info) => {
                            self.message =
                                format!("已加载：{}（{} 页）", info.title, info.page_count);
                            self.loaded = Some(LoadedGallery {
                                reader: info.reader,
                                title: info.title,
                                page_count: info.page_count,
                                textures: HashMap::new(),
                                sizes: HashMap::new(),
                            });
                            if info.page_count > 0 {
                                self.show_page(1);
                            }
                        }
                        Err(message) => {
                            self.message = format!("加载失败：{message}");
                        }
                    }
                }
                UiEvent::PageDecoded {
                    generation,
                    page,
                    width,
                    height,
                    rgba,
                    animated,
                } => {
                    if generation != self.generation {
                        continue;
                    }
                    let Some(loaded) = self.loaded.as_mut() else {
                        continue;
                    };
                    let image = egui::ColorImage::from_rgba_unmultiplied(
                        [width as usize, height as usize],
                        &rgba,
                    );
                    let texture = ctx.load_texture(
                        format!("g{generation}-p{page}"),
                        image,
                        egui::TextureOptions::LINEAR,
                    );
                    loaded.textures.insert(page, texture);
                    loaded.sizes.insert(page, [width, height]);
                    if self.loading_page == Some(page) {
                        self.loading_page = None;
                    }
                    self.last_animated = animated;
                    self.message = format!(
                        "第 {page} 页已显示：{width}×{height}{}",
                        if animated {
                            "（动画格式，首帧）"
                        } else {
                            ""
                        }
                    );
                }
                UiEvent::PageFailed {
                    generation,
                    page,
                    message,
                } => {
                    if generation != self.generation {
                        continue;
                    }
                    if self.loading_page == Some(page) {
                        self.loading_page = None;
                    }
                    let label = self
                        .loaded
                        .as_ref()
                        .map(|loaded| loaded.reader.status(page).label_zh())
                        .unwrap_or_default();
                    self.message = format!("第 {page} 页失败：{message}（{label}）");
                }
            }
        }
    }
}

async fn load_in_background(
    input: GalleryInput,
    core_config: ClientConfig,
    image_config: ImageClientConfig,
    cookies: CookieStore,
) -> Result<LoadedInfo, String> {
    let api = EhClient::with_cookies(input.host, core_config, cookies.clone())
        .map_err(|error| error.user_message_zh())?;
    let detail = api
        .fetch_gallery_detail(&input.gid, &input.url)
        .await
        .map_err(|error| error.user_message_zh())?;
    let canonical = detail
        .gallery_url
        .clone()
        .unwrap_or_else(|| input.url.clone());
    let images =
        ImageClient::new(image_config, cookies).map_err(|error| error.user_message_zh())?;
    let gallery = ReaderGallery::from_detail(input.gid, canonical, &detail);
    let reader = Reader::new(api, images, gallery, ReaderConfig::default());
    Ok(LoadedInfo {
        reader,
        title: detail.detail.title,
        page_count: detail.detail.page_count,
    })
}

impl eframe::App for EhpandaApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.handle_events(ctx);

        egui::TopBottomPanel::top("toolbar").show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label("画廊 URL / gid:");
                let response = ui.add(
                    egui::TextEdit::singleline(&mut self.input)
                        .hint_text("https://e-hentai.org/g/<gid>/<token>/")
                        .desired_width(420.0),
                );
                if ui.button("加载").clicked()
                    || (response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)))
                {
                    self.load_gallery();
                }
                if let Some(page_count) = self.loaded.as_ref().map(|loaded| loaded.page_count) {
                    let previous_clicked = ui.button("上一页").clicked();
                    let next_clicked = ui.button("下一页").clicked();
                    if previous_clicked && self.current_page > 1 {
                        self.show_page(self.current_page - 1);
                    }
                    if next_clicked && self.current_page < page_count {
                        self.show_page(self.current_page + 1);
                    }
                    ui.label(format!("{} / {}", self.current_page, page_count));
                }
            });
            ui.horizontal(|ui| {
                if let Some(loaded) = &self.loaded {
                    ui.label(&loaded.title);
                    ui.separator();
                    let text = ctx.input(|i| i.time);
                    if self.loading_page.is_some() {
                        ui.spinner();
                    }
                    let _ = text;
                } else {
                    ui.label("未加载");
                }
            });
            ui.label(&self.message);
        });

        egui::CentralPanel::default().show(ctx, |ui| {
            let Some(loaded) = &self.loaded else {
                ui.centered_and_justified(|ui| {
                    ui.label("输入画廊地址开始阅读");
                });
                return;
            };
            let page = self.current_page;
            if let Some(texture) = loaded.textures.get(&page) {
                let size = texture.size_vec2();
                let available = ui.available_width();
                let scale = if size.x > 0.0 {
                    (available / size.x).min(1.0)
                } else {
                    1.0
                };
                let display_size = size * scale;
                egui::ScrollArea::vertical().show(ui, |ui| {
                    ui.add(egui::Image::new((texture.id(), display_size)));
                });
            } else {
                let label = loaded.reader.status(page).label_zh();
                let label = if loaded.reader.is_decoding(page) {
                    "解码中".to_string()
                } else {
                    label
                };
                ui.with_layout(egui::Layout::top_down(egui::Align::Center), |ui| {
                    ui.add_space(40.0);
                    ui.spinner();
                    ui.label(label);
                });
            }
        });

        // Keep repainting while a page is in flight so status/pull events show up.
        if self.loading_page.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
    }
}

pub fn run() {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([1100.0, 900.0]),
        ..Default::default()
    };
    let result = eframe::run_native(
        "EhPanda RS",
        options,
        Box::new(|cc| Ok(Box::new(EhpandaApp::new(cc)))),
    );
    if let Err(error) = result {
        eprintln!("desktop error: {error}");
    }
}
