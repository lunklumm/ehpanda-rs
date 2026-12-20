# EhPanda Rust — 48-page benchmark

Generated from a local synthetic server on this machine. Live E-Hentai was not contacted.

| 指标 | 冷启动（空缓存） | 暖缓存（磁盘命中） |
|---|---|---|
| 首图 TTFB（首块到达，ms） | 14.56 | n/a (disk hit) |
| 首图 ready（含解析+下载+校验，ms） | 25.12 | 7.62 |
| 首图解压耗时（ms） | 3.20 | 2.13 |
| 首图显示总时间（ms） | 28.31 | 9.75 |
| 当前页 /s/ 解析耗时（ms） | 0.30 | 0.47 |
| 单页下载 p50 / p95（ms） | 26.14 / 44.89 | 9.42 / 13.12 |
| 页面总耗时 p50 / p95（ms） | 78.96 / 107.84 | 63.98 / 83.33 |
| 48 页总完成时间（ms） | 2357.19 | 2037.88 |
| 预取请求 / 重复抑制数 | 47 / 97 | 47 / 97 |
| 图片网络请求数（含 1 次过期 URL 重试） | 49 | 0 |
| 重复图片下载数 | 0 | 0 |
| 磁盘缓存命中 / 未命中 | 0 / 49 | 48 / 0 |
| 缓存命中率 | 0.0% | 100.0% |
| 失败页 / 恢复成功 | 0 / 1 | 0 / 0 |
| 进程峰值工作集（MiB） | 19.7 (whole process) | |

## Legacy batch-barrier simulation

- 全部 48 个 `/s/` 请求完成（ms）：456.76
- 等待整批后才显示首图（ms）：482.87
- 当前页优先首图显示（冷启动，ms）：28.31
- 说明：Rust simulation of the Swift TaskGroup batch barrier against the same local server; the real Swift runtime was not built on this Windows machine

## Environment

- OS/arch: `windows/x86_64`
- Processor: `Intel64 Family 6 Model 183 Stepping 1, GenuineIntel`
- Pages: 48, sibling `/s/` delay 40 ms, straggler page 48 delay 450 ms
- Image bytes: 1383293
