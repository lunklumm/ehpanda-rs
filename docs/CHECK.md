# CHECK — 行为等价与验收检查矩阵

所有检查由 `cargo test` 自动运行；本文件把交接书验收项映射到具体测试与实现位置，
并记录最终运行结果（结果以最后一次 `cargo test` / `clippy` / `fmt` 输出为准）。

## 行为等价（Record → Port）

| 交接书要求 | 测试 | 说明 |
|---|---|---|
| 同一 HTML fixture 解析结果等价 | `crates/ehpanda-core/tests/parity.rs`（15 个测试） | 详情/评分变体/图片页/MPV/列表 7 份/分页/日期跳转/收藏排序/错误页 |
| 图片 URL 解析、错误分类、下架判定一致 | `parity.rs::normal_image_page_*`、`response_error_fixtures`、`list_error_banner_*` | `Gallery Not Available` 不硬映射，登录墙/NotFound/封禁/限速分类 |
| 当前页解析后不被其他页阻塞 | `crates/ehpanda-image/tests/reader_pipeline.rs::current_page_is_not_blocked_by_slow_sibling_resolutions` | 兄弟 `/s/` 延迟 600 ms；当前页 <300 ms 内 Ready |
| 同一图片并发请求只发一次 | `pipeline.rs::single_flight_*`、`reader_pipeline.rs::overlapping_prefetch_*` | 8 并发 / 4 前台 + 预取重叠，各 1 次网络请求 |
| 失败重试、过期 URL 重解析、缓存命中与损坏拒绝 | `pipeline.rs`（10 个）、`validate_cache.rs`（7 个）、`reader_pipeline.rs::expired_image_url_*`、`failures_are_classified_*` | 5xx/429/超时/截断重试；403/404 → 刷新一次；哈希/长度/尾标记校验 |
| 动画 GIF/WebP/APNG 校验与解码路径 | `validate_cache.rs::apng_gif_webp_animation_*`、`decode_first_frame_*` | 头部探测帧数/动画标志；GIF/PNG/JPEG 首帧真实解码；AVIF 仅探测 |
| 下载完整性与原子缓存 | `pipeline.rs::truncated_image_*`、`validate_cache.rs::disk_cache_roundtrip_*` | `.part` 清理、截断不入缓存、损坏文件删除 |
| 当前页不被预取取消 | `reader_pipeline.rs::leaving_the_viewport_cancels_prefetch_but_not_the_current_page` | 预取 job 状态 `Cancelled`、指标 `prefetch_cancelled>=1`，当前页 Ready |
| 有界并发/有限重试 | `pipeline.rs::timeouts_*`、`rate_limit_*`、`server_errors_retry_*` | 固定 attempts、信号量、退避 |

## 实现层检查

- 下载：`ImageClient::stream_to_temp`（`bytes_stream` + `BufWriter` + 64 KiB head/64 B tail 探测 +
  SHA-256 + `.part` → 不可变数据文件 → 原子元数据）。
- 去重：`ReaderInner::jobs`（每页一个 job）+ `ImageClient::single_flight`（`Weak<Shared<BoxFuture>>`，
  调用方取消时只在最后一个等待者离开后才真正取消传输）。
- 预取：`Reader::set_viewport` 距离/方向排序窗口；`prefetch_sem` 限制预取并发；
  `cancel_prefetch_outside` 只取消未 pin 的预取 job。
- 缓存：`DiskCache`（TTL + LRU 清理 + 读取哈希/尺寸/格式校验）、`MemoryDecodeCache`（按 RGBA 字节计费的 LRU）。
- 解码：`spawn_blocking` 内 `image` crate 首帧解码；解码失败会移除缓存并写回 `Failed`。
- 错误：`ehpanda_core::EhError`、`ehpanda_image::ImageError`、`ehpanda_image::ReaderError`；
  `user_message_zh` 区分登录失效/已下架/超时/限速/过期地址/解码/截断。

## 验收标准对照

| 验收项 | 状态 | 证据 |
|---|---|---|
| 新建 `ehpanda-rs`，不覆盖 `ehpanda-src` | 完成 | 工作区独立；Swift 仓库只读引用 |
| `cargo build --release` | 见最终运行记录 | `ehpanda-cli`、`ehpanda-bench`（默认 features）；desktop 可选 |
| `cargo test` | 见最终运行记录 | core + image 测试全部通过 |
| 可运行 Windows CLI | 完成 | `ehpanda-cli list/detail/read`；`cargo run -p ehpanda-app --bin ehpanda-cli -- --help` |
| 输入 URL/ID 取列表、详情、阅读页 | 完成 | CLI `list` / `detail` / `read`；core/image 客户端 |
| 当前页不等待整个 batch 的 `/s/` | 完成 | `current_page_is_not_blocked_*` |
| 同一页/图不会重复下载 | 完成 | `single_flight_*`、`overlapping_prefetch_*` |
| 429/5xx/超时/过期地址有限重试与分类 | 完成 | `pipeline.rs` 重试/限流/超时用例，`expired_image_url_*` |
| 不完整下载不进入缓存 | 完成 | `truncated_image_*`、`disk_cache_roundtrip_*` |
| 内存与磁盘缓存可命中 | 完成 | `single_flight`（解码内存命中）、`new_client_hits_persisted_disk_cache`、`cold_then_warm_cache_*` |
| 40+ 页画廊冷/暖性能报告 | 完成 | `docs/PERF.md`（`perf-out/bench.json` 实测 48 页） |

## 最终命令与实测结果（本机，最终一轮）

- `cargo test --workspace`：**48 个测试全部通过**。
  - `ehpanda-core`：19（3 个单元测试 + 1 个客户端/录制 HTML 集成测试 + 15 个 fixture 等价测试）。
  - `ehpanda-image`：27（4 个单元测试 + 10 个下载管线测试 + 6 个 Reader/调度测试 + 7 个校验/缓存测试）。
  - `ehpanda-ffi`：2 个测试（错误 JSON 与未加载会话错误）。
  - `ehpanda-app`：0 个测试（CLI/bench 入口由 smoke test 与 bench 覆盖）。
- `cargo clippy --workspace --all-targets -- -D warnings`：通过。
- `cargo clippy -p ehpanda-app --features desktop --all-targets -- -D warnings`：通过。
- `cargo fmt --all -- --check`：通过。
- `cargo build --release`：通过（`ehpanda-cli.exe`、`ehpanda-bench.exe`）。
- `cargo build --release -p ehpanda-app --features desktop --bin ehpanda-desktop`：通过。
- `ehpanda-bench --out-dir perf-out`：运行三轮，均成功；报告见 `docs/PERF.md`、
  `perf-out/bench.json`、`perf-out/bench.md`（最终二进制 run3），三轮原始输出在
  `perf-out/run1/`、`run2/`、`run3/`。
- CLI smoke test（本地 `scripts/smoke_server.py`，不访问真实站点）：
  - `list --limit 3`：输出 100 条列表 + 前 3 行，exit 0。
  - `detail https://e-hentai.org/g/2725078/baseline/`：标题 `[Artist] mks`、156 页、40 预览、1 标签，exit 0。
  - `read https://e-hentai.org/g/3103480/token/ --start 1 --count 2 --out ...`：
    两页均"已就绪 1x1 70 bytes"，保存 `page_0001.png` / `page_0002.png`，exit 0；
    `--json` 摘要包含逐页计时、缓存命中与预取指标。
