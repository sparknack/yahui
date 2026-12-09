import Foundation
import Observation

// Read-only Git changes (docs/01-overview/01.05-changes.md): the values the
// Changes tab (Mac, iPad) and sheet (iPhone) draw, the seam to the client
// library (`GitAPI`; YahuiBridge maps YahuiKit's `changes`, `git_read_side`,
// `git_diff`), and the per-workspace model over the client's `Changes` cache.
// Nothing here writes to a repository.

/// Which version of a file a side is (`files.read`'s `version`).
public enum GitVersion: Hashable, Codable, Sendable {
    case worktree, index, head
    case mergeBase(String?)
    case commit(String)

    /// Words for the diff's header line.
    public var label: String {
        switch self {
        case .worktree: return "Working tree"
        case .index: return "Index"
        case .head: return "HEAD"
        case .mergeBase(let b): return b.map { "Merge base of \($0)" } ?? "Merge base"
        case .commit(let c): return String(c.prefix(7))
        }
    }
}

/// One side of a changed file: read it with `GitAPI.readSide`.
public struct GitSide: Hashable, Codable, Sendable {
    public var version: GitVersion
    public var path: String
    public init(version: GitVersion, path: String) { self.version = version; self.path = path }
}

public struct ChangedFile: Hashable, Sendable, Identifiable {
    public var path: String
    public var oldPath: String?
    /// `conflicted`, `staged`, `unstaged`, `untracked`, `branch`.
    public var section: String
    /// `added`, `modified`, `deleted`, `renamed`, `copied`, `type_changed`, `unmerged`, `untracked`.
    public var status: String
    public var additions: UInt64?
    public var deletions: UInt64?
    public var binary: Bool
    public var submodule: Bool
    public var size: UInt64?
    public var old: GitSide?
    public var new: GitSide?

    public var id: String { section + "\u{0}" + path }
    public var name: String { (path as NSString).lastPathComponent }
    /// The parent folder (`""` at the root).
    public var dir: String { (path as NSString).deletingLastPathComponent }

    /// The status chip's letter.
    public var letter: String {
        switch status {
        case "added": return "A"
        case "deleted": return "D"
        case "renamed": return "R"
        case "copied": return "C"
        case "unmerged": return "U"
        case "untracked": return "?"
        case "type_changed": return "T"
        default: return "M"
        }
    }

    public init(path: String, oldPath: String? = nil, section: String, status: String, additions: UInt64? = nil, deletions: UInt64? = nil,
                binary: Bool = false, submodule: Bool = false, size: UInt64? = nil, old: GitSide? = nil, new: GitSide? = nil) {
        self.path = path; self.oldPath = oldPath; self.section = section; self.status = status; self.additions = additions
        self.deletions = deletions; self.binary = binary; self.submodule = submodule; self.size = size; self.old = old; self.new = new
    }
}

public struct GitRepoState: Hashable, Sendable {
    public var topLevel: String
    public var prefix: String
    public var head: String?
    public var branch: String?
    public var detached: Bool
    public var unborn: Bool
    public var upstream: String?
    public var ahead: UInt64?
    public var behind: UInt64?
    /// `merge`, `rebase`, `am`, `cherry_pick`, `revert`, `bisect`.
    public var operation: String?
    public init(topLevel: String = "", prefix: String = "", head: String? = nil, branch: String? = nil, detached: Bool = false, unborn: Bool = false,
                upstream: String? = nil, ahead: UInt64? = nil, behind: UInt64? = nil, operation: String? = nil) {
        self.topLevel = topLevel; self.prefix = prefix; self.head = head; self.branch = branch; self.detached = detached; self.unborn = unborn
        self.upstream = upstream; self.ahead = ahead; self.behind = behind; self.operation = operation
    }
}

public struct GitBase: Hashable, Sendable {
    public var requested: String?
    public var ref: String?
    public var mergeBase: String?
    /// `unborn`, `no_base`, `base_not_found`, `no_merge_base`.
    public var unavailable: String?
    public init(requested: String? = nil, ref: String? = nil, mergeBase: String? = nil, unavailable: String? = nil) {
        self.requested = requested; self.ref = ref; self.mergeBase = mergeBase; self.unavailable = unavailable
    }
}

public struct GitCounts: Hashable, Sendable {
    public var uncommitted: UInt64
    public var conflicted: UInt64
    public var staged: UInt64
    public var unstaged: UInt64
    public var untracked: UInt64
    public var branch: UInt64?
    public init(uncommitted: UInt64 = 0, conflicted: UInt64 = 0, staged: UInt64 = 0, unstaged: UInt64 = 0, untracked: UInt64 = 0, branch: UInt64? = nil) {
        self.uncommitted = uncommitted; self.conflicted = conflicted; self.staged = staged; self.unstaged = unstaged
        self.untracked = untracked; self.branch = branch
    }
}

public struct GitStatus: Hashable, Sendable {
    public var root: String?
    /// `uncommitted` or `branch`.
    public var comparison: String
    public var repo: GitRepoState
    public var stamp: String
    public var base: GitBase
    public var counts: GitCounts
    public var files: [ChangedFile]
    public var total: UInt64
    public var truncated: Bool
    public init(root: String? = nil, comparison: String, repo: GitRepoState = GitRepoState(), stamp: String = "", base: GitBase = GitBase(),
                counts: GitCounts = GitCounts(), files: [ChangedFile] = [], total: UInt64? = nil, truncated: Bool = false) {
        self.root = root; self.comparison = comparison; self.repo = repo; self.stamp = stamp; self.base = base; self.counts = counts
        self.files = files; self.total = total ?? UInt64(files.count); self.truncated = truncated
    }

    public func file(section: String, path: String) -> ChangedFile? { files.first { $0.section == section && $0.path == path } }
}

/// A whole side: text, or an image's bytes.
public struct SideContent: Hashable, Sendable {
    public var image: Bool
    public var text: String?
    public var data: Data?
    public var mime: String?
    public var size: UInt64
    public var revision: String
    public var commit: String?
    public init(image: Bool = false, text: String? = nil, data: Data? = nil, mime: String? = nil, size: UInt64 = 0, revision: String = "", commit: String? = nil) {
        self.image = image; self.text = text; self.data = data; self.mime = mime; self.size = size; self.revision = revision; self.commit = commit
    }
}

public enum SideState: Hashable, Sendable {
    case absent
    case loaded(SideContent)
    /// `binary`, `too_large`, `not_found`, `not_regular_file`, …
    case unavailable(code: String, message: String)

    public var revision: String? { if case .loaded(let c) = self { return c.revision }; return nil }
}

public struct FileDiff: Hashable, Sendable {
    public var file: ChangedFile
    public var old: SideState
    public var new: SideState
    public var stamp: String
    public init(file: ChangedFile, old: SideState, new: SideState, stamp: String = "") {
        self.file = file; self.old = old; self.new = new; self.stamp = stamp
    }
}

public enum FileLoad: Hashable, Sendable {
    case loading
    case loaded(FileDiff)
    case failed(code: String, message: String)
}

public enum ChangesEvent: Hashable, Sendable {
    case loaded
    case failed(code: String, message: String)
    case fileLoaded(section: String, path: String)
    case fileFailed(section: String, path: String, code: String, message: String)
    case reset
    case lagged
}

public struct GitPatch: Hashable, Sendable {
    public var patch: String
    public var size: UInt64
    public var truncated: Bool
    public var binary: Bool
    public init(patch: String, size: UInt64 = 0, truncated: Bool = false, binary: Bool = false) {
        self.patch = patch; self.size = size; self.truncated = truncated; self.binary = binary
    }
}

/// One workspace's changes (yahui-client `Changes`): the status with its
/// watch, both sides of opened files (a few kept, re-read on changes).
public protocol ChangesHandle: AnyObject, Sendable {
    func status() -> GitStatus?
    func loading() -> Bool
    func load()
    func setComparison(_ comparison: String, base: String?)
    func file(section: String, path: String) -> FileLoad?
    func open(section: String, path: String) -> FileLoad?
    func prefetch(_ count: UInt32)
    func patch(section: String, path: String) async throws -> GitPatch
    func next() async -> ChangesEvent?
    func close()
}

/// The git seam (the live client conforms): `AppModel.gitAPI`.
public protocol GitAPI: AnyObject, Sendable {
    func changes(machineId: String, workspaceId: String) -> (any ChangesHandle)?
    /// One side of a file, whole (a diff tab of the comparison not shown in the list).
    func readSide(machineId: String, workspaceId: String, side: GitSide) async throws -> SideContent
    func gitDiff(machineId: String, workspaceId: String, file: ChangedFile, mergeBase: String?) async throws -> GitPatch
}

/// A diff tab's file: which section of which comparison, and its two sides
/// (to read them when the list shows the other comparison).
public struct DiffRef: Hashable, Codable, Sendable {
    public var section: String
    public var status: String
    public var oldPath: String?
    public var old: GitSide?
    public var new: GitSide?
    public init(section: String, status: String, oldPath: String? = nil, old: GitSide? = nil, new: GitSide? = nil) {
        self.section = section; self.status = status; self.oldPath = oldPath; self.old = old; self.new = new
    }
    public init(_ f: ChangedFile) { self.init(section: f.section, status: f.status, oldPath: f.oldPath, old: f.old, new: f.new) }

    public var comparison: String { section == "branch" ? "branch" : "uncommitted" }
}

/// The Changes list of one workspace: the status (a watch keeps it current),
/// the comparison shown, the files opened in the viewer.
@MainActor @Observable public final class ChangesModel {
    public let machineId: String
    public let workspaceId: String
    public private(set) var status: GitStatus?
    /// Why the status could not be had (`not_a_repository`, `git_unavailable`,
    /// `root_gone`, `no_route`, `protocol_unavailable`, …).
    public private(set) var failure: FilesError?
    public private(set) var comparison: String
    /// The status's first answer for this comparison (or its failure); the time to first paint from `started`.
    public private(set) var firstPaint: Date?
    public private(set) var started = Date()
    /// The list's selected row (a file's `id`).
    public var selection: String?
    /// Bumped on every new status (views that follow the list).
    public private(set) var serial = 0

    @ObservationIgnored nonisolated(unsafe) private let handle: (any ChangesHandle)?
    @ObservationIgnored nonisolated(unsafe) private var task: Task<Void, Never>?
    @ObservationIgnored private var listeners: [UUID: (ChangesEvent) -> Void] = [:]
    @ObservationIgnored private var prefetched: String?
    /// Waiting for the comparison's first answer (`answered()`).
    @ObservationIgnored private var waiting: [CheckedContinuation<Void, Never>] = []

    public init(api: (any GitAPI)?, machineId: String, workspaceId: String, comparison: String = "uncommitted") {
        self.machineId = machineId
        self.workspaceId = workspaceId
        self.comparison = comparison
        handle = api?.changes(machineId: machineId, workspaceId: workspaceId)
        guard let handle else {
            failure = FilesError(code: "protocol_unavailable")
            firstPaint = Date()
            return
        }
        if comparison != "uncommitted" { handle.setComparison(comparison, base: nil) }
        handle.load()
        if let s = handle.status(), s.comparison == comparison { status = s; firstPaint = Date() }
        task = Task { [weak self] in
            while let e = await handle.next() {
                guard let self else { return }
                self.apply(e)
            }
        }
    }

    deinit {
        task?.cancel()
        handle?.close()
    }

    public func close() {
        task?.cancel()
        handle?.close()
        wake()
    }

    /// Returns once the comparison shown has its status or why it has none (at once when it has);
    /// or when the model is closed.
    public func answered() async {
        guard loading, handle != nil else { return }
        await withCheckedContinuation { waiting.append($0) }
    }

    private func wake() {
        let w = waiting
        waiting = []
        for k in w { k.resume() }
    }

    /// The changed file at `path` (relative to the workspace) in the comparison shown; a file in
    /// several sections: its conflict first, then its unstaged change (what the working tree shows).
    public func listed(_ path: String) -> ChangedFile? {
        let order = ["conflicted", "unstaged", "staged", "untracked", "branch"]
        return files.filter { $0.path == path }.min { (order.firstIndex(of: $0.section) ?? 9) < (order.firstIndex(of: $1.section) ?? 9) }
    }

    /// Waiting for the status of the comparison shown.
    public var loading: Bool { failure == nil && status?.comparison != comparison }

    /// Fatal for the list (the status is dropped): the folder is not a
    /// repository (any more), git is missing, the folder is gone, …
    static let fatal: Set<String> = ["not_a_repository", "git_unavailable", "root_gone", "protocol_unavailable", "forbidden", "invalid_params"]

    func apply(_ e: ChangesEvent) {
        switch e {
        case .loaded, .lagged, .reset:
            if let s = handle?.status() {
                status = s
                failure = nil
                if s.comparison == comparison {
                    if firstPaint == nil { firstPaint = Date() }
                    if prefetched != s.comparison + s.stamp {
                        prefetched = s.comparison + s.stamp
                        // The first files of the list: opening and stepping through them is instant.
                        handle?.prefetch(5)
                    }
                }
                serial += 1
            }
        case .failed(let code, let message):
            failure = FilesError(code: code, message: message)
            if Self.fatal.contains(code) { status = nil }
            if firstPaint == nil { firstPaint = Date() }
            serial += 1
        case .fileLoaded, .fileFailed:
            break
        }
        if !loading { wake() }
        for l in listeners.values { l(e) }
    }

    /// Uncommitted | Branch.
    public func setComparison(_ c: String) {
        guard c != comparison else { return }
        comparison = c
        started = Date()
        firstPaint = status?.comparison == c ? Date() : nil
        handle?.setComparison(c, base: nil)
    }

    /// ⌘R in the list (the watch keeps it current otherwise).
    public func reload() { handle?.load() }

    public func addListener(_ f: @escaping (ChangesEvent) -> Void) -> UUID {
        let id = UUID()
        listeners[id] = f
        return id
    }

    public func removeListener(_ id: UUID) { listeners[id] = nil }

    /// The status's files of the comparison shown (none while another is loading).
    public var files: [ChangedFile] { status?.comparison == comparison ? status?.files ?? [] : [] }

    /// The list's sections in order (Conflicted only when present).
    public var sections: [(section: String, files: [ChangedFile])] {
        guard let s = status, s.comparison == comparison else { return [] }
        if comparison == "branch" { return [("branch", s.files)] }
        var out: [(String, [ChangedFile])] = []
        for sec in ["conflicted", "staged", "unstaged", "untracked"] {
            let f = s.files.filter { $0.section == sec }
            if !f.isEmpty { out.append((sec, f)) }
        }
        return out
    }

    public func file(section: String, path: String) -> ChangedFile? { status?.file(section: section, path: path) }

    public func open(_ f: ChangedFile) -> FileLoad? { handle?.open(section: f.section, path: f.path) }
    public func fileLoad(_ f: ChangedFile) -> FileLoad? { handle?.file(section: f.section, path: f.path) }

    /// The neighbours of an opened file in list order (stepping through the list is instant).
    public func prefetchNeighbours(of f: ChangedFile, order: [ChangedFile]) {
        guard let i = order.firstIndex(where: { $0.id == f.id }) else { return }
        for j in [i + 1, i - 1] where order.indices.contains(j) {
            let n = order[j]
            if !n.binary && !n.submodule, handle?.file(section: n.section, path: n.path) == nil { _ = handle?.open(section: n.section, path: n.path) }
        }
    }

    public func patch(_ f: ChangedFile) async throws -> GitPatch {
        guard let handle else { throw FilesError(code: "protocol_unavailable") }
        return try await handle.patch(section: f.section, path: f.path)
    }
}

extension AppModel {
    /// The client's git API (nil: a client without it, e.g. a test fake).
    public var gitAPI: (any GitAPI)? { gitOverride ?? client as? any GitAPI }

    /// The Changes model of a workspace: kept for the few workspaces last
    /// shown (their watches stop when they fall out).
    public func changesModel(machineId: String, workspaceId: String) -> ChangesModel? {
        let key = machineId + "/" + workspaceId
        if let c = changesModels[key] {
            changesOrder.removeAll { $0 == key }; changesOrder.append(key)
            return c
        }
        guard let api = gitAPI else { return nil }
        let c = ChangesModel(api: api, machineId: machineId, workspaceId: workspaceId,
                             comparison: filePanel.comparison(machineId: machineId, workspaceId: workspaceId))
        changesModels[key] = c
        changesOrder.append(key)
        while changesOrder.count > 4 {
            let k = changesOrder.removeFirst()
            changesModels[k]?.close()
            changesModels[k] = nil
        }
        return c
    }

    /// A changed file opened in the viewer (the Changes list, a chat link's Show Changes).
    public func openChange(machineId: String, workspaceId: String, file: ChangedFile, pinned: Bool) {
        filePanel.open(FileRef(machineId: machineId, scope: .workspace(workspaceId), path: file.path, diff: DiffRef(file)), preview: !pinned)
    }

    /// The chat's Open in Diff (a file a turn changed) and a local link's Show Changes: the file's diff
    /// in the viewer when its workspace's Changes list it (waiting for the list's first answer, as a
    /// workspace whose Changes were not shown yet has none); else (outside the workspace, committed
    /// since, ignored, not a repository) the file itself, as its link opens.
    public func showChanges(machineId: String, link: String, workspaceId: String?, terminalId: String?,
                            conversationId: String?, line: Int?) async {
        if let api = filesAPI,
           let r = try? await api.filesResolve(machineId: machineId, link: link, workspaceId: workspaceId,
                                               terminalId: terminalId, conversationId: conversationId),
           let ws = r.scope.workspaceId, let c = changesModel(machineId: machineId, workspaceId: ws) {
            await c.answered()
            if let file = c.listed(r.path) {
                openChange(machineId: machineId, workspaceId: ws, file: file, pinned: true)
                return
            }
        }
        await openFileLink(machineId: machineId, link: link, workspaceId: workspaceId, terminalId: terminalId,
                           conversationId: conversationId, line: line)
    }
}
