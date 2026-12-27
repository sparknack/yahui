#if os(iOS) && DEBUG
import AppState
import Foundation

// The demo's files and changes (PadInspectorTests: the inspector's Files and Changes): the meadow
// workspace has a small made-up tree and an uncommitted change in each section; every other
// workspace has neither (its Files and Changes say so, as before). The create forms' folder rows
// (HomeManagementTests, PadDialogsTests) list a made-up home.

extension DemoClient: FilesAPI, GitAPI {
    /// The demo workspace with files and changes.
    private func demoFiles(_ machineId: String, _ workspaceId: String?) -> Bool {
        guard let workspaceId else { return false }
        return catalog(machineId: machineId)?.workspaces.first { $0.id == workspaceId }?.label == "meadow"
    }

    func fileTree(machineId: String, scope: FileScope) -> (any FileTreeHandle)? {
        DemoTree(scope: scope, listed: demoFiles(machineId, scope.workspaceId))
    }

    /// With `YAHUI_UITEST_DEMO_FILES` (ZeroKitTouchViewerTests): a link to a file of the meadow checkout (a path in
    /// it, or under its folder, with an optional `#L12`) resolves on every machine, in the link scope, and reads
    /// there; so do the files only links reach (`DemoTree.linkFiles`). Without it no link resolves.
    static let linkFiles = ProcessInfo.processInfo.environment["YAHUI_UITEST_DEMO_FILES"] != nil

    /// The checkout's path of `path` read in `scope`: as it is in meadow's workspace; under the checkout's folder in
    /// the link scope (with `linkFiles`).
    private func demoPath(_ machineId: String, _ scope: FileScope, _ path: String) -> String? {
        if demoFiles(machineId, scope.workspaceId) { return path }
        guard Self.linkFiles, scope.workspaceId == nil, path.hasPrefix(DemoTree.dir + "/") else { return nil }
        return String(path.dropFirst(DemoTree.dir.count + 1))
    }

    func filesResolve(machineId: String, link: String, workspaceId: String?, terminalId: String?,
                      conversationId: String?) async throws -> ResolvedFile {
        var path = link, line: Int?
        if let h = path.range(of: "#L") {
            line = Int(path[h.upperBound...])
            path = String(path[..<h.lowerBound])
        }
        if path.hasPrefix(DemoTree.dir + "/") { path.removeFirst(DemoTree.dir.count + 1) }
        guard Self.linkFiles, let size = DemoTree.size(path) else { throw FilesError(code: "not_found") }
        let scope = FileScope.link(terminalId: terminalId, conversationId: conversationId), absolute = DemoTree.dir + "/" + path
        return ResolvedFile(root: FileRoot(scope: scope, dir: nil), scope: scope, path: absolute, absolute: absolute, line: line,
                            stat: FileStat(kind: "file", size: size, revision: "r1"))
    }

    func filesStat(machineId: String, scope: FileScope, path: String) async throws -> FileStat {
        guard let p = demoPath(machineId, scope, path), let size = DemoTree.size(p) else { throw FilesError(code: "not_found") }
        return FileStat(kind: "file", size: size, revision: "r1")
    }

    func filesRead(machineId: String, scope: FileScope, path: String, offset: UInt64, maxBytes: UInt64?,
                   revision: String?) async throws -> FileChunk {
        guard let p = demoPath(machineId, scope, path), let size = DemoTree.size(p) else { throw FilesError(code: "not_found") }
        let root = FileRoot(scope: scope, dir: scope.workspaceId == nil ? nil : DemoTree.dir)
        switch DemoTree.linkFiles[p] {
        case .picture?:
            let data = DemoConversation.demoImage("demo-img-after") ?? Data()
            return FileChunk(root: root, path: path, kind: "image", mime: "image/png", size: UInt64(data.count), revision: "r1",
                             offset: 0, nextOffset: UInt64(data.count), eof: true, data: data)
        case .huge?:
            return FileChunk(root: root, path: path, kind: "text", mime: "text/plain", size: size, revision: "r1", offset: 0,
                             nextOffset: 0, eof: false, text: "")
        case .slow?:
            try await Task.sleep(for: .seconds(3))
        case .failsOnce?:
            if DemoTree.failOnce(p) { throw FilesError(code: "unavailable") }
        case .sound?, .noise?, .clip?:
            return FileChunk(root: root, path: path, kind: "media", mime: DemoTree.linkFiles[p] == .clip ? "video/mp4" : "audio/wav", size: size,
                             revision: "r1", offset: 0, nextOffset: 0, eof: false)
        case nil:
            break
        }
        let text = DemoTree.texts[p] ?? ""
        let n = UInt64(text.utf8.count)
        return FileChunk(root: root, path: path, kind: "text", mime: "text/plain", size: n, revision: "r1", offset: 0, nextOffset: n,
                         eof: true, text: text)
    }

    func watchFile(machineId: String, scope: FileScope, path: String) -> (any FileWatchHandle)? { nil }

    /// The link files that exist (`linkFiles`), resolved as `filesResolve` resolves them: a picture, audio and the
    /// clip by their kind, the rest as text.
    func filesCheck(machineId: String, links: [String], workspaceId: String?, terminalId: String?,
                    conversationId: String?) async -> [CheckedPath] {
        guard Self.linkFiles else { return [] }
        return links.compactMap { link in
            var path = link
            if path.hasPrefix(DemoTree.dir + "/") { path.removeFirst(DemoTree.dir.count + 1) }
            guard let size = DemoTree.size(path) else { return nil }
            let kind = switch DemoTree.linkFiles[path] {
            case .picture?: "image"
            case .clip?: "video"
            case .sound?, .noise?: "audio"
            default: "text"
            }
            return CheckedPath(link: link, kind: kind, size: size)
        }
    }

    /// The media link files' bytes, in one piece.
    func filesStream(machineId: String, scope: FileScope, path: String, revision: String, offset: UInt64,
                     length: UInt64?) async throws -> any FileStreamHandle {
        guard let p = demoPath(machineId, scope, path), let bytes = DemoTree.mediaBytes(p) else { throw FilesError(code: "not_found") }
        let start = min(Int(offset), bytes.count), end = length.map { min(bytes.count, start + Int($0)) } ?? bytes.count
        return DemoStream(bytes.subdata(in: start..<end))
    }

    /// The folder rows of New Workspace and New Worktree (`files.list` in the link scope without an origin,
    /// one level, the path as typed): the same made-up home on every machine, `~/src` holding the meadow
    /// checkout's tree. `~/Documents` cannot be read; `~/notes` answers after a moment (the loading row).
    func filesList(machineId: String, scope: FileScope, path: String, depth: UInt32?, cursor: String?) async throws -> FileDirPage {
        var dir = path.hasPrefix(DemoTree.home + "/") ? "~" + path.dropFirst(DemoTree.home.count) : path
        if !dir.hasSuffix("/") { dir += "/" }
        if dir == "~/Documents/" { throw FilesError(code: "permission_denied") }
        if dir == "~/notes/" { try await Task.sleep(for: .seconds(2)) }
        let meadow = "~/src/meadow/"
        let entries = DemoTree.homeDirs[dir]
            ?? (dir.hasPrefix(meadow) ? DemoTree.dirs[String(dir.dropFirst(meadow.count).dropLast())] : nil)
        guard let entries else { throw FilesError(code: "not_found") }
        let absolute = DemoTree.home + dir.dropFirst()
        return FileDirPage(root: FileRoot(scope: scope, dir: nil), dirs: [FileDir(path: String(absolute.dropLast()), revision: "r1", entries: entries)])
    }

    func changes(machineId: String, workspaceId: String) -> (any ChangesHandle)? {
        DemoChanges(listed: demoFiles(machineId, workspaceId))
    }

    func readSide(machineId: String, workspaceId: String, side: GitSide) async throws -> SideContent {
        guard let text = DemoTree.texts[side.path] else { throw FilesError(code: "not_found") }
        return SideContent(text: text, size: UInt64(text.utf8.count), revision: "r1")
    }

    func gitDiff(machineId: String, workspaceId: String, file: ChangedFile, mergeBase: String?) async throws -> GitPatch {
        GitPatch(patch: "")
    }
}

/// The meadow checkout's tree: everything listed at once, nothing changes.
private final class DemoTree: FileTreeHandle, @unchecked Sendable {
    static let home = "/Users/example"
    static let dir = "/Users/example/src/meadow"
    /// The home's folders as the source lists them (folders and symlinks to folders first, then by name
    /// ignoring case); `~/src` has more than the touch forms show at first.
    static let homeDirs: [String: [FileEntry]] = [
        "~/": [FileEntry(name: ".config", kind: "dir", hidden: true), FileEntry(name: "Documents", kind: "dir"),
               FileEntry(name: "notes", kind: "symlink", targetKind: "dir"), FileEntry(name: "Prototypes", kind: "dir"),
               FileEntry(name: "src", kind: "dir"), FileEntry(name: "broken", kind: "symlink", targetKind: "missing"),
               FileEntry(name: "todo.txt", kind: "file", size: 120)],
        "~/.config/": [FileEntry(name: "git", kind: "dir")],
        "~/notes/": [FileEntry(name: "drafts", kind: "dir"), FileEntry(name: "inbox.md", kind: "file", size: 300)],
        "~/Prototypes/": [FileEntry(name: "meadow", kind: "dir"), FileEntry(name: "orchard", kind: "dir")],
        "~/src/": ["carousel", "carousel-old-ui", "fix-sync", "kingfish", "meadow", "meadow-old-ui", "sensors", "tab-bar",
                   "yahui", "yahui-old-ui"].map { FileEntry(name: $0, kind: "dir") },
    ]
    static let dirs: [String: [FileEntry]] = [
        "": [FileEntry(name: "docs", kind: "dir"), FileEntry(name: "Sources", kind: "dir"), FileEntry(name: "Tests", kind: "dir"),
             FileEntry(name: ".gitignore", kind: "file", size: 24, hidden: true), FileEntry(name: "Package.swift", kind: "file", size: 410),
             FileEntry(name: "README.md", kind: "file", size: 620)],
        "docs": [FileEntry(name: "compaction.md", kind: "file", size: 900), FileEntry(name: "design.md", kind: "file", size: 1200)],
        "Sources": [FileEntry(name: "Meadow", kind: "dir")],
        "Sources/Meadow": [FileEntry(name: "Index", kind: "dir"), FileEntry(name: "Compaction.swift", kind: "file", size: 2100),
                           FileEntry(name: "Store.swift", kind: "file", size: 1800)],
        "Sources/Meadow/Index": [FileEntry(name: "Segment.swift", kind: "file", size: 1300)],
        "Tests": [FileEntry(name: "MeadowTests", kind: "dir")],
        "Tests/MeadowTests": [FileEntry(name: "CompactionTests.swift", kind: "file", size: 950)],
    ]
    static let texts: [String: String] = [
        ".gitignore": ".build/\n*.xcodeproj\n",
        "README.md": "# Meadow\n\nA small key-value store with background compaction.\n\n## Build\n\n```sh\nswift build\n```\n",
        "Package.swift": "// swift-tools-version:6.0\nimport PackageDescription\n\nlet package = Package(name: \"Meadow\", targets: [\n    .target(name: \"Meadow\"),\n    .testTarget(name: \"MeadowTests\", dependencies: [\"Meadow\"]),\n])\n",
        "docs/compaction.md": "# Compaction\n\nSegments are merged when more than four share a level.\n",
        "docs/design.md": "# Design\n\nWrites go to a log; a background task folds the log into segments.\n",
        "Sources/Meadow/Compaction.swift": "/// Merges segments of one level.\nstruct Compaction {\n    var level: Int\n    var threshold = 4\n\n    func due(_ count: Int) -> Bool { count > threshold }\n}\n",
        "Sources/Meadow/Store.swift": "/// The store: a log and its segments.\nfinal class Store {\n    var segments: [Segment] = []\n\n    func put(_ key: String, _ value: String) {}\n}\n",
        "Sources/Meadow/Index/Segment.swift": "/// One sorted run of keys.\nstruct Segment {\n    var keys: [String]\n}\n",
        "Tests/MeadowTests/CompactionTests.swift": "import Testing\n@testable import Meadow\n\n@Test func dueAboveThreshold() {\n    #expect(Compaction(level: 0).due(5))\n}\n",
        "Sources/Meadow/Table.swift": "/// The level table: one row per level, some wider than a phone.\nenum Table {\n    static let rows = [\n"
            + (1...120).map { i in
                i % 9 == 4 ? "        Row(level: \(i), segments: \(i * 3), note: \"" + String(repeating: "merged into larger segments ", count: 4) + "\"),"
                    : "        Row(level: \(i), segments: \(i * 3)),"
            }.joined(separator: "\n") + "\n    ]\n}\n",
        "Sources/Meadow/Slow.swift": "/// Read after a while.\nstruct Slow {}\n",
        "Sources/Meadow/Flaky.swift": "/// Read on the second try.\nstruct Flaky {}\n",
    ]

    /// The files only a link reaches (`DemoClient.linkFiles`), and how they read: a picture; a file larger than the
    /// viewer takes; one that answers after three seconds; one whose first read fails (`unavailable`); a second of
    /// silence as audio; audio that is not audio at all (the player can't play it); a clip named as a video, of the
    /// same bytes of no format.
    enum LinkFile { case picture, huge, slow, failsOnce, sound, noise, clip }
    static let linkFiles: [String: LinkFile] = ["docs/layout.png": .picture, "docs/dump.log": .huge,
                                                "Sources/Meadow/Slow.swift": .slow, "Sources/Meadow/Flaky.swift": .failsOnce,
                                                "docs/silence.wav": .sound, "docs/noise.wav": .noise, "docs/clip.mp4": .clip]

    /// The bytes of a media link file: a WAV of one second of silence (8 kHz, 16-bit mono), or as many bytes of no format.
    static func mediaBytes(_ path: String) -> Data? {
        switch linkFiles[path] {
        case .sound?: return silence
        case .noise?, .clip?: return Data(repeating: 0x5A, count: silence.count)
        default: return nil
        }
    }

    private static let silence: Data = {
        let rate: UInt32 = 8000, bytes = rate * 2
        var d = Data()
        func word(_ v: UInt32) { withUnsafeBytes(of: v.littleEndian) { d.append(contentsOf: $0) } }
        func half(_ v: UInt16) { withUnsafeBytes(of: v.littleEndian) { d.append(contentsOf: $0) } }
        d.append(contentsOf: Array("RIFF".utf8)); word(36 + bytes); d.append(contentsOf: Array("WAVEfmt ".utf8))
        word(16); half(1); half(1); word(rate); word(rate * 2); half(2); half(16)
        d.append(contentsOf: Array("data".utf8)); word(bytes)
        d.append(Data(count: Int(bytes)))
        return d
    }()

    /// The size `path` states, nil for no such file.
    static func size(_ path: String) -> UInt64? {
        switch linkFiles[path] {
        case .picture?: return 4096
        case .huge?: return 64 << 20
        case .sound?, .noise?, .clip?: return mediaBytes(path).map { UInt64($0.count) }
        default: return texts[path].map { UInt64($0.utf8.count) }
        }
    }

    private static let failedLock = NSLock()
    nonisolated(unsafe) private static var failed: Set<String> = []
    /// True the first time it is asked for `path`.
    static func failOnce(_ path: String) -> Bool { failedLock.withLock { failed.insert(path).inserted } }

    private let scope: FileScope
    /// The meadow checkout; any other workspace's tree only answers `protocol_unavailable`.
    private let listed: Bool
    private let cont: AsyncStream<FileTreeEvent>.Continuation
    private var it: AsyncStream<FileTreeEvent>.Iterator

    init(scope: FileScope, listed: Bool) {
        self.scope = scope
        self.listed = listed
        let (s, c) = AsyncStream<FileTreeEvent>.makeStream()
        cont = c
        it = s.makeAsyncIterator()
        // The root is known with its first answer.
        c.yield(listed ? .loaded([""]) : .failed(path: "", code: "protocol_unavailable", message: ""))
    }

    func root() -> FileRoot? { FileRoot(scope: scope, dir: Self.dir) }
    func dir(_ path: String) -> FileDir? {
        guard listed else { return nil }
        return Self.dirs[path].map { FileDir(path: path, revision: "r1", entries: $0) }
    }
    func loading(_ path: String) -> Bool { false }
    func expand(_ path: String) -> FileDir? { dir(path) }
    func collapse(_ path: String) {}
    func refresh() {}
    func loadMore(_ path: String) async throws -> FileDir? { dir(path) }
    func next() async -> FileTreeEvent? { await it.next() }
    func close() { cont.finish() }
}

/// The meadow checkout's changes: one file in each uncommitted section, a rename, and the branch's files.
private final class DemoChanges: ChangesHandle, @unchecked Sendable {
    private static func file(_ path: String, _ section: String, _ status: String, _ add: UInt64?, _ del: UInt64?,
                             old: String? = nil) -> ChangedFile {
        ChangedFile(path: path, oldPath: old, section: section, status: status, additions: add, deletions: del,
                    old: status == "added" || status == "untracked" ? nil : GitSide(version: section == "unstaged" ? .index : .head, path: old ?? path),
                    new: status == "deleted" ? nil : GitSide(version: section == "staged" ? .index : .worktree, path: path))
    }

    private static let uncommitted = [
        file("Sources/Meadow/Compaction.swift", "staged", "modified", 12, 3),
        file("docs/compaction.md", "staged", "renamed", 2, 1, old: "docs/merging.md"),
        file("Sources/Meadow/Store.swift", "unstaged", "modified", 5, 2),
        file("README.md", "unstaged", "modified", 1, 0),
        file("Tests/MeadowTests/CompactionTests.swift", "untracked", "untracked", 6, nil),
    ]
    private static let branch = [
        file("Sources/Meadow/Compaction.swift", "branch", "modified", 40, 8),
        file("Sources/Meadow/Index/Segment.swift", "branch", "added", 4, nil),
    ]

    private static func status(_ comparison: String) -> GitStatus {
        let repo = GitRepoState(topLevel: DemoTree.dir, head: "4f2c9e1", branch: "main", upstream: "origin/main", ahead: 2, behind: 0)
        if comparison == "branch" {
            return GitStatus(root: DemoTree.dir, comparison: "branch", repo: repo, stamp: "s1",
                             base: GitBase(ref: "refs/remotes/origin/main", mergeBase: "9a81d03"),
                             counts: GitCounts(uncommitted: 5, staged: 2, unstaged: 2, untracked: 1, branch: 2), files: branch)
        }
        return GitStatus(root: DemoTree.dir, comparison: "uncommitted", repo: repo, stamp: "s1",
                         counts: GitCounts(uncommitted: 5, staged: 2, unstaged: 2, untracked: 1, branch: 2), files: uncommitted)
    }

    private let lock = NSLock()
    private var comparison = "uncommitted"
    /// The meadow checkout; any other workspace's changes only answer `protocol_unavailable`.
    private let listed: Bool
    private let cont: AsyncStream<ChangesEvent>.Continuation
    private var it: AsyncStream<ChangesEvent>.Iterator

    init(listed: Bool) {
        self.listed = listed
        let (s, c) = AsyncStream<ChangesEvent>.makeStream()
        cont = c
        it = s.makeAsyncIterator()
    }

    private var answer: ChangesEvent { listed ? .loaded : .failed(code: "protocol_unavailable", message: "") }

    func status() -> GitStatus? { listed ? lock.withLock { Self.status(comparison) } : nil }
    func loading() -> Bool { false }
    func load() { cont.yield(answer) }
    func setComparison(_ comparison: String, base: String?) {
        lock.withLock { self.comparison = comparison }
        cont.yield(answer)
    }

    func file(section: String, path: String) -> FileLoad? {
        guard listed, let f = (Self.uncommitted + Self.branch).first(where: { $0.section == section && $0.path == path }) else { return nil }
        let text = DemoTree.texts[path] ?? ""
        let old: SideState = f.old == nil ? .absent : .loaded(SideContent(text: Self.before(text), revision: "r0"))
        let new: SideState = f.new == nil ? .absent : .loaded(SideContent(text: text, revision: "r1"))
        return .loaded(FileDiff(file: f, old: old, new: new, stamp: "s1"))
    }

    /// The older side: the file without its last line.
    private static func before(_ text: String) -> String {
        var lines = text.split(separator: "\n", omittingEmptySubsequences: false)
        if lines.count > 2 { lines.remove(at: lines.count - 2) }
        return lines.joined(separator: "\n")
    }

    func open(section: String, path: String) -> FileLoad? { file(section: section, path: path) }
    func prefetch(_ count: UInt32) {}
    func patch(section: String, path: String) async throws -> GitPatch { GitPatch(patch: "") }
    func next() async -> ChangesEvent? { await it.next() }
    func close() { cont.finish() }
}
/// One media range of the demo's files: all of it at the first `next`.
final class DemoStream: FileStreamHandle, @unchecked Sendable {
    private let lock = NSLock()
    private var bytes: Data?

    init(_ bytes: Data) { self.bytes = bytes }

    func next() async throws -> Data? { lock.withLock { defer { bytes = nil }; return bytes } }
    func cancel() { lock.withLock { bytes = nil } }
}
#endif
