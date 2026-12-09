import Foundation
import Observation

// Project icons from GitHub. A project whose repository's origin is on github.com
// shows the repository owner's avatar, which is what people recognise as the repository's icon
// (GitHub repositories have no icon of their own; the social preview is a wide card, not used).
// Client-only: each device fetches and caches it itself; nothing passes between hub, source or devices.
// Only the public owner name leaves the device (`https://github.com/<owner>.png`): no repository name,
// no cookies, no credentials. Settings › Appearance › "Project icons from GitHub" (on by default).

/// The GitHub owner of a repository URL as the source reports it (credentials already removed there;
/// stripped again here). Only github.com: other hosts and GitHub Enterprise give nil.
public enum GitHubRemote {
    public static func owner(of url: String) -> String? {
        var u = url.trimmingCharacters(in: .whitespacesAndNewlines)
        var hostAndPath: Substring
        if let r = u.range(of: "://") {
            let scheme = u[..<r.lowerBound].lowercased()
            guard ["https", "http", "ssh", "git", "git+ssh"].contains(scheme) else { return nil }
            hostAndPath = u[r.upperBound...]
            // user[:password]@ before the host.
            let authorityEnd = hostAndPath.firstIndex(of: "/") ?? hostAndPath.endIndex
            if let at = hostAndPath[..<authorityEnd].lastIndex(of: "@") { hostAndPath = hostAndPath[hostAndPath.index(after: at)...] }
            guard let slash = hostAndPath.firstIndex(of: "/") else { return nil }
            let host = hostAndPath[..<slash].lowercased()
            guard host == "github.com" || host == "www.github.com" || host == "github.com:443" || host == "github.com:22" else { return nil }
            u = String(hostAndPath[hostAndPath.index(after: slash)...])
        } else {
            // scp-like: [user@]github.com:owner/repo(.git)
            guard let colon = u.firstIndex(of: ":") else { return nil }
            var host = u[..<colon]
            if let at = host.lastIndex(of: "@") { host = host[host.index(after: at)...] }
            guard host.lowercased() == "github.com" else { return nil }
            u = String(u[u.index(after: colon)...])
        }
        let parts = u.split(separator: "/", omittingEmptySubsequences: true)
        guard parts.count >= 2, let owner = parts.first.map(String.init) else { return nil }
        return isOwner(owner) ? owner : nil
    }

    /// GitHub's login rule: 1–39 letters, digits or single hyphens, not starting or ending with one.
    public static func isOwner(_ s: String) -> Bool {
        guard (1...39).contains(s.count), !s.hasPrefix("-"), !s.hasSuffix("-"), !s.contains("--") else { return false }
        return s.unicodeScalars.allSatisfy { CharacterSet.alphanumerics.contains($0) && $0.isASCII || $0 == "-" }
    }

    /// The avatar URL: only the owner name, at the size asked (pixels).
    public static func avatarURL(owner: String, size: Int) -> URL? {
        URL(string: "https://github.com/\(owner).png?size=\(size)")
    }
}

/// What one fetch of an avatar gave.
public enum IconFetch: Equatable, Sendable {
    case image(Data, etag: String?)
    case notModified
    /// The request did not complete (offline, timed out, rate limited, a server error): tried again
    /// after `retryTransientAfter`.
    case failed
    /// GitHub has no picture for that owner (404, not an image): tried again after a day.
    case unavailable
}

/// The HTTP layer (a stub in tests; no network there).
public protocol IconFetching: Sendable {
    func fetch(owner: String, etag: String?) async -> IconFetch
}

/// The avatars of GitHub owners, on disk and in memory. Never blocks: `image(owner:)` returns what is
/// cached (or nil) and refreshes in the background when due.
@MainActor @Observable public final class ProjectIconStore {
    public static let refreshAfter: TimeInterval = 7 * 24 * 3600
    public static let retryFailedAfter: TimeInterval = 24 * 3600
    /// A request that did not complete is tried again this soon (the iPhone showed no
    /// icons; a failure at the app's first launch, before its network was up, held them back a day).
    public static let retryTransientAfter: TimeInterval = 60
    public static let maxCacheBytes = 8 * 1024 * 1024

    struct Meta: Codable, Equatable {
        var etag: String?
        var fetchedAt: Date?
        var failedAt: Date?
        /// The failure was GitHub's answer (no such picture), not the network's.
        var permanent: Bool?
    }

    /// Owner → image bytes (PNG/JPEG as GitHub sends them).
    public private(set) var images: [String: Data] = [:]
    @ObservationIgnored private var metas: [String: Meta] = [:]
    @ObservationIgnored private var inFlight: Set<String> = []
    @ObservationIgnored private var scheduled: Set<String> = []
    @ObservationIgnored private let dir: URL?
    @ObservationIgnored private let fetcher: (any IconFetching)?
    @ObservationIgnored private let now: () -> Date
    @ObservationIgnored public var enabled: () -> Bool
    /// Requests made (tests).
    public private(set) var requests = 0

    public init(directory: URL?, fetcher: (any IconFetching)?, enabled: @escaping () -> Bool = { true },
                now: @escaping () -> Date = Date.init) {
        dir = directory; self.fetcher = fetcher; self.enabled = enabled; self.now = now
        if let dir { try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true) }
    }

    /// The cached image of the owner of `remoteURL` (nil: not on GitHub, off, or none yet); asks for a
    /// fetch when none is cached or the cached one is older than a week.
    public func image(forRemote remoteURL: String?) -> Data? {
        guard enabled(), let r = remoteURL, let owner = GitHubRemote.owner(of: r) else { return nil }
        return image(owner: owner)
    }

    /// Reads only (safe in a view's body); loading from disk and refreshing happen right after.
    public func image(owner: String) -> Data? {
        guard enabled() else { return nil }
        if !scheduled.contains(owner) && (metas[owner] == nil || due(owner)) {
            scheduled.insert(owner)
            Task { @MainActor in _ = await self.ensure(owner: owner); self.scheduled.remove(owner) }
        }
        return images[owner]
    }

    /// Loads the owner's cached image and fetches it when due (none, older than a week, no failure in
    /// the last day). Returns when done (tests await it).
    @discardableResult
    public func ensure(owner: String) async -> Data? {
        guard enabled() else { return nil }
        if metas[owner] == nil { loadFromDisk(owner) }
        if due(owner), let t = refresh(owner) { await t.value }
        return images[owner]
    }

    private func due(_ owner: String) -> Bool {
        let m = metas[owner]
        if let f = m?.failedAt,
           now().timeIntervalSince(f) < (m?.permanent == true ? Self.retryFailedAfter : Self.retryTransientAfter) { return false }
        guard let fetched = m?.fetchedAt, images[owner] != nil else { return true }
        return now().timeIntervalSince(fetched) >= Self.refreshAfter
    }

    private func refresh(_ owner: String) -> Task<Void, Never>? {
        guard let fetcher, !inFlight.contains(owner) else { return nil }
        inFlight.insert(owner)
        requests += 1
        let etag = images[owner] != nil ? metas[owner]?.etag : nil
        return Task { @MainActor in
            let r = await fetcher.fetch(owner: owner, etag: etag)
            self.inFlight.remove(owner)
            guard self.enabled() else { return }
            var m = self.metas[owner] ?? Meta()
            switch r {
            case .image(let data, let tag):
                self.images[owner] = data
                m = Meta(etag: tag, fetchedAt: self.now(), failedAt: nil)
                self.write(owner, data: data)
            case .notModified:
                m.fetchedAt = self.now(); m.failedAt = nil
            case .failed:
                m.failedAt = self.now(); m.permanent = false
            case .unavailable:
                m.failedAt = self.now(); m.permanent = true
            }
            self.metas[owner] = m
            self.writeMeta(owner, m)
            self.trim()
        }
    }

    // MARK: Disk

    private func file(_ owner: String, _ ext: String) -> URL? { dir?.appendingPathComponent("\(owner).\(ext)") }

    private func loadFromDisk(_ owner: String) {
        guard let mf = file(owner, "json"), let d = try? Data(contentsOf: mf),
              let m = try? JSONDecoder().decode(Meta.self, from: d) else { metas[owner] = Meta(); return }
        metas[owner] = m
        if let f = file(owner, "img"), let img = try? Data(contentsOf: f) { images[owner] = img }
    }

    private func write(_ owner: String, data: Data) {
        guard let f = file(owner, "img") else { return }
        try? data.write(to: f, options: .atomic)
    }

    private func writeMeta(_ owner: String, _ m: Meta) {
        guard let f = file(owner, "json"), let d = try? JSONEncoder().encode(m) else { return }
        try? d.write(to: f, options: .atomic)
    }

    /// Keeps the cache under its cap: the least recently fetched images go first.
    private func trim() {
        guard let dir, let all = try? FileManager.default.contentsOfDirectory(at: dir, includingPropertiesForKeys: [.fileSizeKey]) else { return }
        let imgs = all.filter { $0.pathExtension == "img" }
        var total = imgs.reduce(0) { $0 + ((try? $1.resourceValues(forKeys: [.fileSizeKey]).fileSize) ?? 0) }
        guard total > Self.maxCacheBytes else { return }
        let byAge = imgs.sorted { a, b in
            let oa = a.deletingPathExtension().lastPathComponent, ob = b.deletingPathExtension().lastPathComponent
            return (metas[oa]?.fetchedAt ?? .distantPast) < (metas[ob]?.fetchedAt ?? .distantPast)
        }
        for f in byAge where total > Self.maxCacheBytes {
            let owner = f.deletingPathExtension().lastPathComponent
            total -= (try? f.resourceValues(forKeys: [.fileSizeKey]).fileSize) ?? 0
            try? FileManager.default.removeItem(at: f)
            try? FileManager.default.removeItem(at: dir.appendingPathComponent("\(owner).json"))
            images[owner] = nil; metas[owner] = nil
        }
    }
}

extension AppModel {
    /// The origin remote of a project row (any of its workspaces that reports one).
    public func remoteURL(forProject row: SidebarRow) -> String? {
        for r in row.flattened where r.kind == .workspace {
            guard let m = r.machineId, let w = r.workspaceId else { continue }
            if let u = catalog.workspace(WorkspaceRef(machineId: m, workspaceId: w))?.remoteURL { return u }
        }
        return nil
    }

    /// The project icon's image for the row that stands for a project (nil: none, not on GitHub, off,
    /// or not fetched yet): a shared project's row (on two or more machines), and the main workspace's
    /// row under each machine, also inside a shared project; never a linked
    /// worktree (it keeps the worktree glyph).
    public func projectIcon(_ row: SidebarRow) -> Data? {
        guard let store = projectIcons, let r = projectIconRemote(row) else { return nil }
        return store.image(forRemote: r)
    }

    /// The remote whose owner's picture stands for `row` (the rule above), nil for other rows.
    public func projectIconRemote(_ row: SidebarRow) -> String? {
        switch row.kind {
        case .project:
            return remoteURL(forProject: row)
        case .workspace:
            guard !row.linkedWorktree, let m = row.machineId, let w = row.workspaceId else { return nil }
            return catalog.remoteURL(WorkspaceRef(machineId: m, workspaceId: w))
        default:
            return nil
        }
    }
}

#if !os(Linux)
/// The live HTTP layer: an ephemeral session (no cookies, no cache of its own, no credentials), a
/// generic User-Agent, `If-None-Match` with the cached ETag. Failures and rate limits are silent.
public final class GitHubAvatarFetcher: IconFetching, @unchecked Sendable {
    private let session: URLSession
    private let size: Int

    public init(size: Int = 64) {
        let c = URLSessionConfiguration.ephemeral
        c.httpCookieAcceptPolicy = .never
        c.httpShouldSetCookies = false
        c.urlCredentialStorage = nil
        c.requestCachePolicy = .reloadIgnoringLocalCacheData
        c.timeoutIntervalForRequest = 15
        c.httpAdditionalHeaders = ["User-Agent": "Yahui"]
        session = URLSession(configuration: c)
        self.size = size
    }

    public func fetch(owner: String, etag: String?) async -> IconFetch {
        guard GitHubRemote.isOwner(owner), let url = GitHubRemote.avatarURL(owner: owner, size: size) else { return .unavailable }
        var req = URLRequest(url: url)
        if let etag { req.setValue(etag, forHTTPHeaderField: "If-None-Match") }
        guard let (data, resp) = try? await session.data(for: req), let h = resp as? HTTPURLResponse else { return .failed }
        if h.statusCode == 304 { return .notModified }
        if h.statusCode == 404 || h.statusCode == 410 { return .unavailable }
        guard h.statusCode == 200 else { return .failed }   // rate limited, a server error: soon again
        guard !data.isEmpty, data.count <= 1_000_000,
              (h.value(forHTTPHeaderField: "Content-Type") ?? "").hasPrefix("image/") else { return .unavailable }
        return .image(data, etag: h.value(forHTTPHeaderField: "ETag"))
    }
}
#endif
