# iOS Xcode 工程（EhPandaRS）

这是 Rust 核心的 iOS SwiftUI 外壳：

- `ios/EhPandaRS`：SwiftUI 入口、阅读页 UI、Bridging Header 与 C 头文件。
- `ios/project.yml`：XcodeGen 工程描述；CI 会生成并回写 `ios/EhPandaRS.xcodeproj`。
- `ios/build_rust.sh`：在 macOS 上为 iOS 真机 + 模拟器构建 `ehpanda-ffi` 静态库，
  合并为 `ios/Frameworks/EhPandaCore.xcframework`。
- `crates/ehpanda-ffi`：C ABI（`ehpanda_open_gallery` / `ehpanda_request_page` /
  `ehpanda_close_gallery` / `ehpanda_free_string`），内部复用 `ehpanda-core` 与
  `ehpanda-image` 的 API、解析、流式下载、校验、缓存与预取。

## 在 macOS 上本地构建

```bash
# 需要 Xcode、Rust stable、XcodeGen、Homebrew
brew install xcodegen
bash ios/build_rust.sh
cd ios && xcodegen generate
open EhPandaRS.xcodeproj
```

真机归档（未签名）：

```bash
cd ios
xcodebuild -project EhPandaRS.xcodeproj -scheme EhPandaRS -configuration Release \
  -sdk iphoneos -archivePath build/EhPandaRS.xcarchive archive \
  CODE_SIGNING_ALLOWED=NO CODE_SIGNING_REQUIRED=NO CODE_SIGN_IDENTITY=""
```

## GitHub Actions

`.github/workflows/ios.yml` 在 `macos-14` 上：

1. `rustup target add` iOS 目标；
2. 构建真机/模拟器静态库并生成 XCFramework；
3. 安装 XcodeGen 并生成 `EhPandaRS.xcodeproj`；
4. `xcodebuild archive` 生成未签名归档；
5. 打包 `EhPandaRS-unsigned.ipa` 作为 artifact；
6. 首次成功构建后把生成的 `ios/EhPandaRS.xcodeproj` 提交回仓库（`[skip ci]`）。

## 使用说明

- 输入 `https://e-hentai.org/g/<gid>/<token>/` 或纯 gid，点“加载”。
- ExHentai 需要在第二个输入框粘贴原始 Cookie 头（不写入磁盘/日志）。
- 页面图片由 Rust 下载、校验、原子缓存后返回本地路径，Swift 用 `UIImage` 显示首帧；
  动画格式当前只显示首帧。
- 这是 MVP 壳：暂未实现登录流程 UI、收藏/下载管理、搜索列表与横屏阅读。
