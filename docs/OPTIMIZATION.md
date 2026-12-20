# 优化情况汇总

## Rust 核心 / 图片管线

| # | 优化项 | 原问题 | 实现 | 验证结果 | 状态 |
|---|---|---|---|---|---|
| 1 | 流式下载 | Swift 旧链路逐个 `AsyncBytes` 字节异步迭代，几 MB 图片产生数百万次暂停/恢复 | `bytes_stream()` 按块读 → 64 KiB `BufWriter` 写 `.part` → 64 KiB 头 + 64 B 尾探测 → SHA-256 → 原子提交；进度按块/百分比节流 | `progress_is_reported_per_chunk_not_per_byte`；冷启动首图 TTFB 14.56 ms | 完成 |
| 2 | 当前页优先，去掉批次 barrier | 非 MPV 画廊扇出整批 `/s/` 并等 `TaskGroup` 全部返回才显示 | 每页独立 job；当前页 `request_page` 立即解析自己的 `/s/`，其余页按窗口预取；`set_viewport` 立即启动当前页 | `current_page_is_not_blocked_by_slow_sibling_resolutions`（兄弟 600 ms，当前页 <300 ms）；barrier 模拟 482.87 ms vs 当前页优先 28.31 ms | 完成 |
| 3 | 预取/前台去重 | 多个 cell `onAppear` 触发重叠窗口，同一页重复请求 | 每页单一 job + 图片级 `Shared` single-flight；等待者取消时按引用计数保留共享任务 | 8 并发只发 1 次网络请求；bench 预取重复抑制 97 次、重复图片下载 0 | 完成 |
| 4 | 预取阶段不做完整解码 | 预取时构造完整 `UIImage`/动画对象校验可解码性 | 缓存准入只做轻量头/尾校验（魔数、尺寸、帧数、结束标记、长度、SHA-256）；`decode_page` 显示时才在 `spawn_blocking` 中解码 | `single_flight_*` 解码内存命中 1 次；48 页预取仅解码首图；动画元数据单测 | 完成 |
| 5 | 原子缓存与完整性 | 中断留下半截文件，可能被当作缓存命中；同页多请求写同一文件 | `.part` 临时文件 → 内容寻址不可变数据文件 → 原子元数据；读取校验长度/头尾/哈希，失败即删除并回退网络；TTL + LRU eviction | `disk_cache_roundtrip_*`、`truncated_image_*`、`disk_cache_ttl_and_lru_eviction`、`single_flight_*` | 完成 |
| 6 | 过期图片地址与重试 | 403/404、H@H `keystamp` 过期、429/5xx/超时处理混在一起 | `ImageHostExpired` 专用分类；Reader 重新解析 `/s/` **恰好一次**后重下；429/5xx/超时指数退避 + jitter + 上限；登录失效/下架/NotFound 独立分类 | `expired_image_url_re_resolves_once_and_recovers`、`rate_limit_*`、`timeouts_*`、`forbidden_and_missing_*`、`errors` 单测 | 完成 |
| 7 | 有界并发与取消 | 无限并发/重试会加剧图片主机限速；预取无法取消 | 全局 + 每主机信号量；预取信号量独立于当前页；离开视口的未 pin 预取 job 取消，当前页永不取消 | `leaving_the_viewport_cancels_prefetch_but_not_the_current_page`；48 页总量 2357.19 ms（冷）/ 2037.88 ms（暖） | 完成 |
| 8 | 错误与 UI 状态 | 登录失效/超时/下架都显示成"已下架" | `EhError` / `ImageError` / `ReaderError` 分层；`label_zh` 覆盖解析地址中/下载中/校验中/解码中/失败/登录失效/已下架 | 各错误分类测试；CLI 文本/JSON 输出；桌面 UI 状态 | 完成 |

基准来自本地合成 48 页画廊（每页 1,383,293 字节 PNG，页码 48 延迟 450 ms、其余兄弟延迟 40 ms、
第 12 页注入一次过期 URL），详表见 [PERF.md](PERF.md)。三次运行均保留在 `perf-out/run1..3/`。

## iOS / Xcode 工程

| # | 项目 | 内容 | 验证 | 状态 |
|---|---|---|---|---|
| 9 | Rust C ABI | 新增 `crates/ehpanda-ffi`：`ehpanda_open_gallery` / `ehpanda_request_page` / `ehpanda_close_gallery` / `ehpanda_version` / `ehpanda_free_string`；全局 Tokio runtime 保留预取任务，JSON 返回 | 本机 `cargo test -p ehpanda-ffi`（2 个测试）；`cargo clippy --workspace --all-targets -- -D warnings` | 完成 |
| 10 | SwiftUI 壳 | `ios/EhPandaRS`：URL/gid 输入、Cookie 输入、标题/页数/评分、上一页/下一页、UIImage 首帧显示；Bridging Header 调 C ABI | Xcode 16.4 `SwiftCompile arm64` 成功（GitHub Actions） | 完成（MVP） |
| 11 | Xcode 工程 | `ios/project.yml`（XcodeGen 2.49.1）→ 生成并回写 `ios/EhPandaRS.xcodeproj`（含 shared scheme）；`ios/build_rust.sh` 构建真机 `aarch64-apple-ios` + 模拟器 `aarch64-apple-ios-sim`/`x86_64-apple-ios` 静态库并合成 `EhPandaCore.xcframework` | Actions job `156146711424` 全部步骤 success；Xcode 工程 3 个文件已提交（`project.pbxproj`、workspace、scheme） | 完成 |
| 12 | 未签名 IPA | `xcodebuild archive` → `EhPandaRS.app` → zip 为 `EhPandaRS-unsigned.ipa` 并上传 artifact | 构建产物 3,081,163 字节；本地 `E:\DS工作区\EhPandaRS-unsigned.ipa`；artifact `17357019600` | 完成（未签名） |
| 13 | 构建告警修正 | 链接器提示 Rust 目标文件按 iOS 18.5 构建而工程部署目标 16.0；iPad 方向告警 | `ios/build_rust.sh` 设置 `IPHONEOS_DEPLOYMENT_TARGET=16.0`；iPad 增加 `UIInterfaceOrientationPortraitUpsideDown`；第二次构建日志中两类告警均消失 | 完成 |
| 14 | GitHub Actions | `.github/workflows/ios.yml`：`macos-15`（GitHub-hosted）、Rust iOS 目标、XCFramework、XcodeGen、archive、artifact、回写 xcodeproj（`[skip ci]`） | run `50604512590`：success（2026-12-20T08:56:07Z→09:02:02Z，约 5 分 55 秒） | 完成 |

### GitHub 信息

- 仓库（当前 **public**）：<https://github.com/lunklumm/ehpanda-rs>
- 成功构建 run：<https://github.com/lunklumm/ehpanda-rs/actions/runs/50604512590>
- 生成 Xcode 工程提交：`7b0c49e`（`chore(ios): regenerate Xcode project [skip ci]`）
- 修复提交：`d6f1f9a`（`fix(ios): align Rust objects and UI orientations with iOS 16 target`）
- Artifact：`EhPandaRS-unsigned-ipa`（id `17357019600`，3,068,675 字节 zip → IPA 3,081,163 字节）
- 环境：Xcode 16.4 / iPhoneOS 18.5 SDK / XcodeGen 2.49.1 / runner macOS-15 arm64

### 不在本次验证范围

- 未在真机或 iOS 模拟器上运行（Windows 本机无 Xcode；只验证了 macOS Actions 上的编译/归档/打包）。
- iOS 壳是阅读 MVP：暂无登录 UI、搜索列表、收藏/下载管理；动画格式仅显示首帧。
- IPA 未签名，需用证书/描述文件或全能签类工具签名后安装。
- 仓库当前为 public；若改回 private，需要确认账号的私有仓库 macOS runner 额度/计费。
