//
//  DubRelease.swift
//  Dub
//
//  The newest release as GitHub describes it, and the question to GitHub.
//
//  https://docs.github.com/en/rest/releases/releases#get-the-latest-release
//

import Foundation

struct DubRelease: Equatable {
    struct Download: Equatable {
        let url: URL
        /// GitHub's own sum over the file, in hex. It catches a broken
        /// download; whether the app is ours is `AppSeal`'s to say.
        let sha256: String?
    }

    let version: DubVersion
    let notes: String
    let page: URL
    /// Missing while a release is up and its files are not.
    let download: Download?

    /// What every release calls its one zip (`make dist`). The name carries no
    /// version, so the download button and this ask for the same file.
    private static let file = "Dub-macOS-universal.zip"

    init?(github data: Data) {
        guard let answer = try? JSONDecoder().decode(Answer.self, from: data),
              let version = DubVersion(answer.tagName), let page = Self.secure(answer.htmlUrl)
        else { return nil }
        self.version = version
        self.page = page
        notes = answer.body ?? ""
        let file = answer.assets.first { $0.name == Self.file }
        download = file.flatMap { file in
            Self.secure(file.browserDownloadUrl).map { url in
                Download(url: url, sha256: file.digest.flatMap(Self.sha256))
            }
        }
    }

    /// Says which program asks and nothing more. Left to itself the system
    /// adds the Mac's version and languages.
    static func question(to address: URL) -> URLRequest {
        var request = URLRequest(url: address, cachePolicy: .reloadIgnoringLocalCacheData, timeoutInterval: 20)
        request.setValue("application/vnd.github+json", forHTTPHeaderField: "Accept")
        request.setValue("Dub", forHTTPHeaderField: "User-Agent")
        request.setValue("en", forHTTPHeaderField: "Accept-Language")
        return request
    }

    private static func sha256(_ digest: String) -> String? {
        let parts = digest.split(separator: ":")
        return parts.count == 2 && parts[0] == "sha256" ? parts[1].lowercased() : nil
    }

    private static func secure(_ text: String) -> URL? {
        guard let url = URL(string: text) else { return nil }
        #if DEBUG
        if url.host == "127.0.0.1" { return url }
        #endif
        return url.scheme == "https" ? url : nil
    }

    private struct Answer: Decodable {
        struct File: Decodable {
            let name: String
            let browserDownloadUrl: String
            let digest: String?

            enum CodingKeys: String, CodingKey {
                case name, digest
                case browserDownloadUrl = "browser_download_url"
            }
        }

        let tagName: String
        let htmlUrl: String
        let body: String?
        let assets: [File]

        enum CodingKeys: String, CodingKey {
            case body, assets
            case tagName = "tag_name"
            case htmlUrl = "html_url"
        }
    }
}

/// Where Dub asks.
enum UpdateSource {
    /// A Debug build is its developer's: it asks when told to, and by
    /// itself only the address a trial gives it.
    static let trial: URL? = {
        #if DEBUG
        return ProcessInfo.processInfo.environment["DUB_UPDATES_FROM"].flatMap(URL.init(string:))
        #else
        return nil
        #endif
    }()

    static let ofThisBuild = trial ?? URL(string: "https://api.github.com/repos/kLOsk/dub/releases/latest")

    static let asksByItself: Bool = {
        #if DEBUG
        return trial != nil
        #else
        return true
        #endif
    }()
}
