import SwiftUI
import UIKit

private struct OpenResponse: Decodable {
    let ok: Bool
    let gid: String?
    let title: String?
    let jpTitle: String?
    let pageCount: UInt32?
    let rating: Float?
    let uploader: String?
    let category: String?
    let galleryUrl: String?
    let error: String?
}

private struct PageResponse: Decodable {
    let ok: Bool
    let page: UInt32
    let width: UInt32?
    let height: UInt32?
    let byteLen: UInt64?
    let path: String?
    let animated: Bool?
    let error: String?
}

private func decodeJSON<T: Decodable>(_ type: T.Type, pointer: UnsafeMutablePointer<CChar>?) -> T? {
    guard let pointer else { return nil }
    defer { ehpanda_free_string(pointer) }
    let text = String(cString: pointer)
    let decoder = JSONDecoder()
    decoder.keyDecodingStrategy = .convertFromSnakeCase
    return try? decoder.decode(type, from: Data(text.utf8))
}

private func callOpenGallery(cookie: String, input: String) -> OpenResponse? {
    let pointer = cookie.withCString { cookiePointer in
        input.withCString { inputPointer in
            ehpanda_open_gallery(cookiePointer, inputPointer)
        }
    }
    return decodeJSON(OpenResponse.self, pointer: pointer)
}

private func callRequestPage(_ page: UInt32) -> PageResponse? {
    decodeJSON(PageResponse.self, pointer: ehpanda_request_page(page))
}

struct ContentView: View {
    @State private var galleryInput = ""
    @State private var cookieInput = ""
    @State private var title = ""
    @State private var subtitle = ""
    @State private var pageCount: UInt32 = 0
    @State private var currentPage: UInt32 = 0
    @State private var image: UIImage?
    @State private var isLoading = false
    @State private var statusText = "输入画廊 URL 或 gid"
    @State private var errorText: String?

    var body: some View {
        NavigationStack {
            VStack(spacing: 10) {
                VStack(spacing: 8) {
                    TextField(
                        "https://e-hentai.org/g/<gid>/<token>/",
                        text: $galleryInput
                    )
                    .textInputAutocapitalization(.never)
                    .autocorrectionDisabled()
                    .textFieldStyle(.roundedBorder)

                    SecureField("可选：Cookie 头（ExHentai 登录态）", text: $cookieInput)
                        .textInputAutocapitalization(.never)
                        .autocorrectionDisabled()
                        .textFieldStyle(.roundedBorder)

                    HStack {
                        Button("加载") {
                            openGallery()
                        }
                        .disabled(
                            galleryInput.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
                                || isLoading
                        )
                        Spacer()
                        if pageCount > 0 {
                            Button("上一页") {
                                if currentPage > 1 {
                                    loadPage(currentPage - 1)
                                }
                            }
                            .disabled(currentPage <= 1 || isLoading)

                            Text("\(currentPage) / \(pageCount)")
                                .monospacedDigit()

                            Button("下一页") {
                                if currentPage < pageCount {
                                    loadPage(currentPage + 1)
                                }
                            }
                            .disabled(currentPage >= pageCount || isLoading)
                        }
                    }
                }
                .padding(.horizontal)

                if !title.isEmpty {
                    VStack(spacing: 2) {
                        Text(title)
                            .font(.headline)
                            .lineLimit(2)
                            .multilineTextAlignment(.center)
                        if !subtitle.isEmpty {
                            Text(subtitle)
                                .font(.caption)
                                .foregroundStyle(.secondary)
                        }
                    }
                    .padding(.horizontal)
                }

                if let errorText {
                    Text(errorText)
                        .font(.caption)
                        .foregroundStyle(.red)
                        .padding(.horizontal)
                }

                Divider()

                ZStack {
                    if let image {
                        ScrollView {
                            Image(uiImage: image)
                                .resizable()
                                .scaledToFit()
                                .frame(maxWidth: .infinity)
                        }
                    } else if isLoading {
                        ProgressView(statusText)
                    } else {
                        Text(statusText)
                            .foregroundStyle(.secondary)
                            .padding()
                    }
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            }
            .padding(.top, 8)
            .navigationTitle("EhPanda RS")
            .navigationBarTitleDisplayMode(.inline)
        }
    }

    private func openGallery() {
        let input = galleryInput.trimmingCharacters(in: .whitespacesAndNewlines)
        let cookie = cookieInput.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !input.isEmpty, !isLoading else { return }
        isLoading = true
        errorText = nil
        image = nil
        pageCount = 0
        currentPage = 0
        statusText = "加载详情…"

        Task {
            let response = await Task.detached(priority: .userInitiated) {
                callOpenGallery(cookie: cookie, input: input)
            }.value
            isLoading = false
            guard let response else {
                errorText = "无法解析 Rust 响应"
                return
            }
            guard response.ok else {
                errorText = response.error ?? "加载失败"
                return
            }
            title = response.title ?? ""
            var parts: [String] = []
            if let count = response.pageCount {
                parts.append("\(count) 页")
            }
            if let rating = response.rating {
                parts.append(String(format: "★ %.2f", rating))
            }
            if let uploader = response.uploader, !uploader.isEmpty {
                parts.append(uploader)
            }
            if let category = response.category {
                parts.append(category)
            }
            subtitle = parts.joined(separator: " · ")
            pageCount = response.pageCount ?? 0
            if pageCount > 0 {
                loadPage(1)
            } else {
                statusText = "该画廊没有页面"
            }
        }
    }

    private func loadPage(_ page: UInt32) {
        guard page >= 1, page <= pageCount, !isLoading else { return }
        isLoading = true
        errorText = nil
        statusText = "第 \(page) 页加载中…"
        let requestedPage = page

        Task {
            let response = await Task.detached(priority: .userInitiated) {
                callRequestPage(requestedPage)
            }.value
            isLoading = false
            guard let response else {
                errorText = "无法解析 Rust 响应"
                return
            }
            guard response.ok else {
                errorText = response.error ?? "页面加载失败"
                return
            }
            guard let path = response.path, let loaded = UIImage(contentsOfFile: path) else {
                errorText = "无法读取图片文件：\(response.path ?? "-")"
                return
            }
            image = loaded
            currentPage = response.page
            let width = response.width ?? 0
            let height = response.height ?? 0
            let animationSuffix = (response.animated ?? false) ? " · 动画（首帧）" : ""
            statusText = "第 \(response.page) 页 · \(width)×\(height)\(animationSuffix)"
        }
    }
}
