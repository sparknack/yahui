import Foundation
import Observation

// The folders under a path field (New Workspace › Folder, New Worktree › Options › Folder): the next
// level of the typed directory on the form's machine, read with `files.list` in the link scope
// without an origin (docs/01-overview/01.04-files.md "Path inputs").

/// What a path field's text lists: the directory up to and including the text's last `/` (`~` alone
/// is `~/`; the machine's source expands `~` with its own home) and the start of a name after it.
public struct PathQuery: Equatable, Sendable {
    public let dir: String
    public let prefix: String

    /// nil: the text is not a path on the machine (only `~`, `~/…` and `/…` are).
    public init?(_ text: String) {
        if text == "~" { dir = "~/"; prefix = ""; return }
        guard text.hasPrefix("~/") || text.hasPrefix("/"), let slash = text.lastIndex(of: "/") else { return nil }
        dir = String(text[...slash])
        prefix = String(text[text.index(after: slash)...])
    }
}

/// The folder rows of one path field. The form's text and machine come in through `update` (the
/// open form's every change: `DialogStore` calls it); the platform draws `status`, `rows` and the
/// checkbox, and the Mac keeps `open` and `highlighted` here.
///
/// One request is in flight per machine; a newer directory waits and replaces an older waiting one.
/// Listings are kept per directory (at most `memoLimit`) and shown at once when their directory
/// comes back, then read again; an answer for another directory never changes what is shown.
@MainActor @Observable public final class PathSuggestions {
    public struct Row: Equatable, Sendable, Identifiable {
        public let name: String
        /// A dot name (drawn dimmed, as in the Files pane).
        public let hidden: Bool
        public var id: String { name }
        public init(name: String, hidden: Bool) { self.name = name; self.hidden = hidden }
    }

    public enum Status: Equatable, Sendable {
        /// Nothing to show: no path, an answer that shows no list (`not_found`, `no_route`,
        /// `forbidden`, …), or a directory not listed yet for less than the loading delay.
        case idle
        /// A directory not listed before, waited for longer than the loading delay.
        case loading
        case ready
        /// The directory cannot be read: `permission_denied` (one note row).
        case failed(String)
    }

    /// Paging stops once this many directories are listed.
    static let dirLimit = 2000
    /// The directories whose listings are kept.
    static let memoLimit = 32

    public private(set) var machineId: String
    public private(set) var query: PathQuery?
    public private(set) var status: Status = .idle
    public private(set) var rows: [Row] = []
    /// Show hidden folders: off whenever a form opens.
    public var showHidden = false { didSet { if showHidden != oldValue { show() } } }
    /// The checkbox is offered: it would change the rows (hidden matches, a prefix that does not
    /// start with `.`), or it is on.
    public private(set) var offersShowHidden = false
    /// The Mac's highlighted row (its name): kept while that name is a row of the same directory.
    public var highlighted: String?
    /// The Mac's list is open (the view opens and closes it); closing it drops the highlight. Touch
    /// ignores it.
    public var open = false { didSet { if !open, highlighted != nil { highlighted = nil } } }

    private enum Known: Equatable {
        case entries([FileEntry])
        case failed(String)
    }

    private let api: (any FilesAPI)?
    private let loadingDelay: Duration
    @ObservationIgnored private var text: String?
    @ObservationIgnored private var memo: [String: Known] = [:]
    /// The kept directories, the least recently answered first.
    @ObservationIgnored private var memoOrder: [String] = []
    /// The directory being listed on each machine.
    @ObservationIgnored private var inFlight: [String: String] = [:]
    /// The current machine's directory to list once its request in flight has answered.
    @ObservationIgnored private var waiting: String?
    @ObservationIgnored private var loadingTask: Task<Void, Never>?

    /// `api` nil (a client without files): nothing is listed and nothing waits.
    public init(api: (any FilesAPI)?, machineId: String, loadingDelay: Duration = .milliseconds(300)) {
        self.api = api
        self.machineId = machineId
        self.loadingDelay = loadingDelay
    }

    /// The field's text or the form's machine changed (each edit, a crumb, a Recent folder, a chosen
    /// row, a machine switch). Another machine starts with nothing kept.
    public func update(text: String, machineId: String) {
        guard text != self.text || machineId != self.machineId else { return }
        self.text = text
        let q = PathQuery(text)
        let switched = machineId != self.machineId
        let moved = switched || q?.dir != query?.dir
        if switched {
            self.machineId = machineId
            memo = [:]
            memoOrder = []
            waiting = nil
        }
        if q != query { query = q }
        if moved {
            if highlighted != nil { highlighted = nil }
            loadingTask?.cancel()
            loadingTask = nil
            if let q {
                if memo[q.dir] == nil {
                    if status != .idle { status = .idle }
                    waitForLoading(q.dir)
                }
                list(q.dir)
            } else {
                waiting = nil
            }
        }
        show()
    }

    /// The field's text after choosing `row`: its directory, the name and a `/` (the next level).
    public func text(choosing row: Row) -> String { (query?.dir ?? "") + row.name + "/" }

    /// Tab: a single row is chosen; else the rows' common start when it is longer than the typed
    /// prefix; else nil (nothing to complete).
    public func completion() -> String? {
        guard let q = query, let first = rows.first else { return nil }
        if rows.count == 1 { return text(choosing: first) }
        var common = Array(first.name)
        for r in rows.dropFirst() {
            let other = Array(r.name)
            var n = 0
            while n < min(common.count, other.count), common[n].lowercased() == other[n].lowercased() { n += 1 }
            common.removeSubrange(n...)
        }
        return common.count > q.prefix.count ? q.dir + String(common) : nil
    }

    /// ↓ (`delta` 1) and ↑ (-1): from no highlight to the first or the last row, then within the rows.
    public func moveHighlight(_ delta: Int) {
        guard !rows.isEmpty else { highlighted = nil; return }
        let i = rows.firstIndex { $0.name == highlighted } ?? (delta > 0 ? -1 : rows.count)
        highlighted = rows[min(rows.count - 1, max(0, i + delta))].name
    }

    /// A folder row: a directory or a symlink to one whose name starts with `prefix`, ignoring case.
    static func matches(_ e: FileEntry, _ prefix: String) -> Bool {
        e.isDirectory && (prefix.isEmpty || e.name.range(of: prefix, options: [.anchored, .caseInsensitive]) != nil)
    }

    /// Rows, status and the checkbox from what is known of the current directory.
    private func show() {
        var out: [Row] = [], hiddenMatch = false, s = status
        let dot = query?.prefix.hasPrefix(".") ?? false
        if let q = query {
            switch memo[q.dir] {
            case .entries(let entries)?:
                s = .ready
                for e in entries where Self.matches(e, q.prefix) {
                    if e.hidden && !showHidden && !dot { hiddenMatch = true } else { out.append(Row(name: e.name, hidden: e.hidden)) }
                }
            case .failed(let code)?:
                s = code == "permission_denied" ? .failed(code) : .idle
            case nil:
                if s != .loading { s = .idle }
            }
        } else {
            s = .idle
        }
        if status != s { status = s }
        if rows != out { rows = out }
        let offers = query != nil && (showHidden || (hiddenMatch && !dot))
        if offersShowHidden != offers { offersShowHidden = offers }
        if let h = highlighted, !out.contains(where: { $0.name == h }) { highlighted = nil }
    }

    /// `.loading` once the delay has passed with `dir` still current and still not listed.
    private func waitForLoading(_ dir: String) {
        guard api != nil else { return }
        let delay = loadingDelay
        loadingTask = Task { [weak self] in
            try? await Task.sleep(for: delay)
            guard !Task.isCancelled, let self, self.query?.dir == dir, self.memo[dir] == nil else { return }
            self.status = .loading
        }
    }

    /// Lists `dir` on the current machine now, or once its request in flight has answered.
    private func list(_ dir: String) {
        guard api != nil else { return }
        if inFlight[machineId] == dir { waiting = nil; return }
        waiting = dir
        send()
    }

    private func send() {
        guard let api, let dir = waiting, inFlight[machineId] == nil else { return }
        waiting = nil
        let m = machineId
        inFlight[m] = dir
        Task { [weak self] in
            var entries: [FileEntry] = [], cursor: String?, known: Known?
            do {
                while true {
                    let page = try await api.filesList(machineId: m, scope: .link(terminalId: nil, conversationId: nil), path: dir,
                                                       depth: 1, cursor: cursor)
                    let d = page.dirs.first
                    entries += d?.entries ?? []
                    // Directories sort first: a page that ends with a file ends the directories.
                    guard let next = d?.nextCursor, d?.entries.last?.isDirectory == true,
                          entries.lazy.filter(\.isDirectory).count < Self.dirLimit else {
                        known = .entries(entries)
                        break
                    }
                    // Left before its last page: nothing is kept.
                    guard self?.wants(m, dir) == true else { break }
                    cursor = next
                }
            } catch {
                known = .failed((error as? FilesError)?.code ?? "failed")
            }
            self?.answered(m, dir, known)
        }
    }

    private func wants(_ m: String, _ dir: String) -> Bool { m == machineId && query?.dir == dir }

    private func answered(_ m: String, _ dir: String, _ known: Known?) {
        inFlight[m] = nil
        if let known, m == machineId {
            remember(dir, known)
            if query?.dir == dir { show() }
        }
        send()
    }

    private func remember(_ dir: String, _ known: Known) {
        memo[dir] = known
        memoOrder.removeAll { $0 == dir }
        memoOrder.append(dir)
        if memoOrder.count > Self.memoLimit, let old = memoOrder.firstIndex(where: { $0 != query?.dir }) {
            memo[memoOrder.remove(at: old)] = nil
        }
    }
}
