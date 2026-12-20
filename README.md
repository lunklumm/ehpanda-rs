# EhPanda RS

EhPanda 的 Rust 重写（跨平台核心 + Windows CLI；桌面 UI 为可选 feature）。
本仓库由 **Record → Port → Check → Lift** 四步法驱动，原 Swift 仓库 `ehpanda-src`
只作为行为与接口参考，未做任何修改。

> 默认落地方案：Windows 桌面/CLI 客户端 + 跨平台可复用核心。当前交付以 CLI 为主入口，
> `ehpanda-desktop`（`egui/eframe`）以 `--features desktop` 打开；iOS 侧通过
> `crates/ehpanda-ffi`（C ABI）+ `ios/EhPandaRS`（SwiftUI）接入，Xcode 工程已生成并回写。

## 工作区结构

```text
ehpanda-rs/
├─ crates/
│  ├─ ehpanda-core        API 客户端、模型、HTML 解析、URL 构造、Cookie、错误
│  ├─ ehpanda-image       流式下载、头部校验、原子缓存、/s/ 解析、去重、预取调度、延迟解码
│  ├─ ehpanda-ffi         iOS C ABI（open/request_page/close/version/free）
│  └─ ehpanda-app         CLI（ehpanda-cli）、基准程序（ehpanda-bench）、可选桌面 UI
├─ ios/                   SwiftUI 壳、Bridging Header、XcodeGen 配置与生成并回写的 Xcode 工程
├─ .github/workflows      ios.yml：GitHub Actions macOS 构建 Xcode 工程与未签名 IPA
├─ tests/fixtures/        Record 阶段保存的 HTML fixture（来自 Swift 测试资源，原样拷贝）
├─ docs/
│  ├─ RECORD.md           基线记录、fixture 清单、断言清单
│  ├─ CHECK.md            行为等价与验收检查矩阵
│  └─ PERF.md             48 页画廊冷/暖缓存基准报告（实测）
├─ perf-out/              bench 程序写出的 JSON / Markdown
└─ scripts/               辅助脚本
```

## 构建与检查

环境：Rust stable（实测 1.100.1，MSVC 工具链）+ Visual Studio Build Tools。

```powershell
cd E:\DS工作区\ehpanda-rs
cargo build --release
cargo test
cargo clippy --all-targets -- -D warnings
cargo fmt --check
```

可选桌面 UI（依赖 `eframe`，首次编译较慢）：

```powershell
cargo build --release -p ehpanda-app --features desktop --bin ehpanda-desktop
.\target\release\ehpanda-desktop.exe
```

桌面窗口顶部输入画廊 URL 或 gid，点“加载”后按当前页解码显示、左右翻页。
Cookie 来自 `EHPANDA_COOKIE_FILE` / `EHPANDA_COOKIE`，初始画廊可用 `EHPANDA_GALLERY`，
调试时可用 `EHPANDA_BASE_URL` 指向本地 fixture 服务器。

## CLI 用法

`ehpanda-cli` 支持画廊 URL 或纯数字 gid；`--host exhentai` 和 Cookie 用于需要登录态的内容。

```powershell
# 列表：首屏 / 搜索 / 收藏 / 排行榜
ehpanda-cli list
ehpanda-cli list --search "f_search 关键词"
ehpanda-cli list --site favorites --fav-index 0 --cursor "1024-1792022400"
ehpanda-cli list --site toplists --cat-index 1 --page 2

# 详情
ehpanda-cli detail "https://e-hentai.org/g/GID/TOKEN/"

# 阅读：按当前页优先解析，预取邻近页；默认解码首帧并打印状态
ehpanda-cli read "https://e-hentai.org/g/GID/TOKEN/" --start 1 --count 3 --out .\pages
ehpanda-cli read 1234567 --host exhentai --cookie-file .\cookies.txt --all --json
```

Cookie 只从文件/环境变量读取，不写入日志：

```powershell
ehpanda-cli --cookie-file .\cookies.txt detail "https://exhentai.org/g/GID/TOKEN/"
$env:EHPANDA_COOKIE = "ipb_member_id=...; ipb_pass_hash=...; igneous=..."
```

其他常用参数：

- `--cache-dir <DIR>`：缓存根目录，默认 `%LOCALAPPDATA%\EhPandaRS\cache`。
- `--json`：列表/详情/阅读输出 JSON（阅读摘要含逐页计时、缓存命中率、预取指标）。
- `--http-attempts N`：可重试错误的 HTTP 尝试次数（默认 4）。
- `--prefetch-ahead/--prefetch-behind/--prefetch-concurrency`：阅读器预取窗口与有界并发。

## 核心设计对照交接书

| 交接书问题 | Rust 实现 |
|---|---|
| 逐字节异步迭代 | `ImageClient::stream_to_temp` 用 `bytes_stream()` 按块写 `BufWriter` + `.part` 文件；进度按块/百分比节流 |
| 整批 `/s/` 阻塞首图 | `Reader` 每页独立 job；当前页 `request_page` 立即解析自己的 `/s/`，不等待同批其他页 |
| 预取重复下载 | 每页单一 job（`ReaderInner::jobs`）+ 图片级 `Shared` single-flight 去重（`ImageClient::single_flight`） |
| 预取阶段完整解码 | 缓存准入只做头/尾轻量校验（魔数、Content-Type、尺寸、帧数、结束标记、长度）；解码延迟到 `decode_page` |
| URL 过期 | 403/404/410 → `ImageHostExpired`；Reader 重新解析 `/s/` **一次** 后重下，仍失败则分类报错 |
| 错误混淆 | `EhError` / `ImageError` / `ReaderError` 区分登录失效、下架、限速、超时、解析、解码、截断等；UI 文案见 `label_zh` / `user_message_zh` |
| 缓存损坏 | `.part` 临时文件 → 不可变数据文件 → 原子元数据；读取校验长度/头/尾/哈希，失败即删除并回退下载 |
| 限速/超时/5xx | 指数退避 + jitter、`Retry-After`、最大次数；403/404 不重试只触发一次 URL 刷新 |
| 无限并发 | 全局/每主机信号量（`ImageClientConfig`）+ 预取并发信号量（`ReaderConfig`），当前页不受预取信号量限制 |

错误标签（阅读器 `PageStatus::label_zh`）：等待中 / 获取页面列表 / 解析地址中 / 下载中 / 校验中 / 解码中（独立 `decoding` 标志）/ 失败（登录失效、已下架、超时等具体原因）。

## 作为库使用

```rust
let api = EhClient::new(GalleryHost::Ehentai, ClientConfig::default())?;
let images = ImageClient::new(ImageClientConfig::default(), api.cookies())?;
let detail = api.fetch_gallery_detail(&gid, &gallery_url).await?;
let reader = Reader::new(
    api.clone(),
    images,
    ReaderGallery::from_detail(&gid, canonical_url, &detail),
    ReaderConfig::default(),
);
reader.set_viewport(1);
let page = reader.request_page(1).await?;          // 下载 + 校验 + 原子缓存
let decoded = reader.decode_page(1).await?;        // 延迟解码（spawn_blocking）
```

## iOS / Xcode 工程

- 仓库：<https://github.com/lunklumm/ehpanda-rs>（当前 public）
- 工程：`ios/EhPandaRS.xcodeproj`（由 `ios/project.yml` 经 XcodeGen 生成并回写，含 shared scheme）
- 构建：`.github/workflows/ios.yml` 在 `macos-15` 上为真机/模拟器编译 Rust 静态库、
  生成 XCFramework、`xcodebuild archive` 并上传 `EhPandaRS-unsigned.ipa`。
- 最近成功 run：<https://github.com/lunklumm/ehpanda-rs/actions/runs/50604512590>（Xcode 16.4 / iOS 18.5 SDK）
- 本地未签名 IPA：`E:\DS工作区\EhPandaRS-unsigned.ipa`（3,081,163 字节）
- 详细优化汇总见 [docs/OPTIMIZATION.md](docs/OPTIMIZATION.md)；iOS 使用说明见 [ios/README.md](ios/README.md)。
- 仅验证了 macOS 上的编译/归档/打包；未在真机/模拟器运行，IPA 未签名。

## 范围与未完成项（如实说明）

- 已实现：列表（首屏/搜索/热门/关注/收藏/排行榜）、详情（含标签/预览/评论）、普通图片页与 MPV 图片页的阅读链路、登录 API、Cookie 导入、收藏/取消收藏 API。
- 未实现：完整下载管理器、历史/设置 UI、标签编辑、评论发帖、iOS/UniFFI 外壳、下载清单持久化。
- 当前 CLI 只使用 Cookie 文件/环境变量提供登录态，未提供交互式登录命令；`EhClient::login` 已按 Swift 的论坛登录流程移植并有单次尝试/错误分类逻辑。
- 本机没有 Swift/Xcode 工具链，Swift 侧只做源码与现有 fixture/补丁记录，未伪造 iOS 构建或运行数据。
- `tests/fixtures` 是 Swift `TestingSupport` 资源的逐字节拷贝，详见 `tests/fixtures/README.md`。
