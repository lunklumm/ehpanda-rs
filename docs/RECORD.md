# RECORD — 基线、fixture 与可测断言

按 GitHub `erkamyaman/rust-anything` 的 **Record → Port → Check → Lift** 四步法执行。
已阅读其 README（record / diff / gate / app record / lift 的契约与已知陷阱），并遵循
"先记录原程序行为，再移植，等价检查通过后才做性能优化" 的顺序。记录阶段没有修改
`ehpanda-src`，也没有伪造 Swift 构建或运行数据。

## 1. 当前机器与 Swift 侧事实

- Windows，工作区 `E:\DS工作区`；本机没有 Xcode / Swift iOS 构建环境（记录阶段只有 Rust 1.100.1 MSVC）。
- 本地 `ehpanda-src` 是 **已应用** `ehpanda-optimization.patch` 的源码（3.1.0 (170)），
  所以本地 `ImageClient.swift` 已经使用 `urlSession.data(for:)` 而不是逐字节 `AsyncBytes`；
  旧行为来自交接书与 `ehpanda-性能优化说明.md` 的根因记录。可核对的当前源码事实：
  - `AppPackage/Sources/NetworkingFeature/Request+Image.swift:104-119`：
    `GalleryNormalImageURLsRequest` 仍用 `withThrowingTaskGroup` 扇出整批 `/s/` 并等待全部完成；Rust 版不再复刻这个 barrier。
  - `AppPackage/Sources/ImageClient/ImageClient.swift:190-213`：`ReaderImagePrefetchCoordinator`
    以缓存 key 做 in-flight 去重；Rust 版用"每页单一 job + 图片级 single-flight"实现并去掉批次阻塞。
  - `AppPackage/Sources/ImageClient/ImageClient.swift:144-155`：缓存准入的头部校验
    （`isDecodableImageData`），完整 `decodedImage` 延迟到显示；Rust 版用魔数/尺寸/帧数/结束标记/哈希实现。
  - `AppPackage/Sources/ReadingFeature/ReadingReducer+ImageFetch.swift`：逐页回写状态、
    窗口预取与 403/过期重解析语义的行为来源。
- 没有可提交的 Swift 运行时基线数字；本报告的 Swift 基线是**源码级/交接书级**，
  所有毫秒数字都来自 Rust 在本地合成服务器上的实测（`docs/PERF.md`）。

## 2. 已录制的 fixture（逐字节拷贝，未改动）

拷贝自 `AppPackage/Sources/TestingSupport/Resources/Parser/`，详见
`tests/fixtures/README.md`。HTML 覆盖：详情页、MPV keys、普通图片页、5 种列表显示模式、
热门/排行榜、IP 封禁与登录/错误页。

期望值来源（Swift 测试）：

| 断言 | Swift 测试 |
|---|---|
| 详情标题/评分/标签/预览 40 张/配置 normal(4)/评论 10 条 | `GalleryDetailParserTests` |
| 评分变体（无平均标签、用户评分 2.5、颜色 tint） | `GalleryDetailParserTests` |
| 图片页 URL、原图 URL、skip-server id | `GalleryImageURLParserTests` |
| MPV key/194 个 key/194 个尺寸/首个 2048×3072 | `GalleryMPVKeysParserTests` |
| 5 种列表模式各 100 条、Toplists 50 条、uploader 规则 | `ListParserTests` / `ListParserTestType` |
| 分页游标、日期跳转、收藏排序 | `ListParserTests` / `GalleryRequestBaselineTests` |
| IP 封禁 59 分 48 秒、登录墙、NotFound、Gallery Not Available 不硬映射 | `DownloadPageErrorParserTests` / `BanIntervalParserTests` |

## 3. 写成可测断言的基线

这些是 Check 阶段必须成立的断言（测试位置见 `docs/CHECK.md`）：

1. 同一 HTML fixture 的解析结果与 Swift 期望一致（详情、列表、图片页、MPV）。
2. 当前页 `/s/` 解析/下载完成即可显示，不被同批 600 ms 的兄弟 `/s/` 阻塞。
3. 同一页面的预取与前台请求重叠时，`/s/` 与图片各只发一次网络请求。
4. 离开视口的预取 job 被取消；当前页（pinned）永不被视口切换取消。
5. 过期图片地址（403/404）重新解析 `/s/` 恰好一次，成功计入恢复；不进入死循环。
6. 同一图片并发调用只下载一次；磁盘缓存命中不再发图片请求；暖缓存跨客户端进程复用。
7. 截断/HTML/空/损坏缓存不会进入或留在缓存；读取损坏文件会删除并回退下载。
8. 错误分类可区分：超时、登录失效、下架、限流、过期地址、解码失败、截断、解析失败。
9. 进度回调按流式块/百分比节流，不按单字节；校验/提交是独立阶段。
10. 48 页画廊冷启动与暖缓存报告包含交接书要求的全部指标（见 `docs/PERF.md`）。

## 4. 48 页画廊基准 fixture

没有用真实站点的实时请求作为基线（本机无登录 Cookie，也避免对站点造成压力）。
`ehpanda-bench` 启动本地合成服务器：

- 48 页；缩略图页返回 48 个 `/s/abc/<n>` 链接；页面配置 `gt100`/normal rows=4（batch=40，
  因此 48 页跨两个 batch；服务器对 `?p=0/1` 都返回同一批缩略图链接）。
- `/s/abc/1` 立即返回；`/s/abc/2..47` 延迟 40 ms；`/s/abc/48` 延迟 450 ms（最慢拖尾）。
- 第 12 页第一次 `/s/` 返回过期图片 URL（`/h/expired-12.png` → 403），第二次返回正常 URL。
- 图片是 480×720 确定性噪声 PNG；每页一次网络下载（冷启动共 48 次正常 + 1 次过期）。
- 额外跑一个 `legacy_barrier_simulation`：在同一服务器上复刻 Swift 的
  "扇出整批 `/s/` 并等待全部完成" 调度（Rust 模拟，不是 Swift 运行时测量）。

## 5. 目标平台与开放项的处理

交接书列出的开放项按"默认建议"处理并在交付中明示：

- 平台：Windows CLI + 跨平台核心；桌面 UI 作为 `--features desktop`（egui/eframe）可选入口，
  不承诺纯 Rust iOS App。
- 登录/收藏/下载/搜索/标签/历史/设置：本次完整实现列表/搜索/详情/阅读、收藏列表、
  Cookie 导入、登录 API、收藏/取消收藏 API；下载管理器、历史与设置持久化、标签编辑、评论发帖不在本次验收路径。
- 旧 iOS 本地数据导入：不做（未确认需求）。
- 不修改 `ehpanda-src`、不覆盖 `ehpanda-optimization.patch`、不把 HTML/空响应写入图片缓存。
