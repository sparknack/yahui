import Foundation
import Testing
@testable import AppState

// The folder list under a path field (`PathSuggestions`) against a far side that answers
// `files.list` from a table, and its life with New Workspace and New Worktree.

private func folder(_ name: String) -> FileEntry { FileEntry(name: name, kind: "dir", hidden: name.hasPrefix(".")) }
private func link(_ name: String, to target: String) -> FileEntry {
    FileEntry(name: name, kind: "symlink", targetKind: target, hidden: name.hasPrefix("."))
}
private func file(_ name: String) -> FileEntry { FileEntry(name: name, kind: "file", size: 1, hidden: name.hasPrefix(".")) }

/// Lets every pending task run, and a little time pass.
@MainActor private func quiet() async {
    for _ in 0..<20 { await Task.yield() }
    try? await Task.sleep(for: .milliseconds(30))
    for _ in 0..<20 { await Task.yield() }
}

/// A far side that answers `files.list` from a table (by machine, path and cursor; anything else is
/// `not_found`), and holds the answers of a held machine and path until they are released.
final class FakeListFiles: FilesAPI, @unchecked Sendable {
    struct Call: Equatable {
        var machineId: String
        var scope: FileScope
        var path: String
        var depth: UInt32?
        var cursor: String?
    }

    private let lock = NSLock()
    private var recorded: [Call] = []
    private var answered = 0
    private var table: [String: Result<FileDir, FilesError>] = [:]
    private var held: Set<String> = []
    private var waiters: [String: [CheckedContinuation<Void, Never>]] = [:]

    var calls: [Call] { lock.withLock { recorded } }
    var paths: [String] { calls.map(\.path) }
    /// Requests answered so far.
    var done: Int { lock.withLock { answered } }

    private static func key(_ m: String, _ path: String, _ cursor: String? = nil) -> String { "\(m)|\(path)|\(cursor ?? "")" }

    func answer(_ path: String, machine: String = "m1", cursor: String? = nil, _ entries: [FileEntry], next: String? = nil) {
        lock.withLock { table[Self.key(machine, path, cursor)] = .success(FileDir(path: path, entries: entries, nextCursor: next)) }
    }

    func fail(_ path: String, machine: String = "m1", _ code: String) {
        lock.withLock { table[Self.key(machine, path)] = .failure(FilesError(code: code)) }
    }

    func hold(_ path: String, machine: String = "m1") { _ = lock.withLock { held.insert(Self.key(machine, path)) } }

    func release(_ path: String, machine: String = "m1") {
        let k = Self.key(machine, path)
        let ws = lock.withLock { () -> [CheckedContinuation<Void, Never>] in
            held.remove(k)
            return waiters.removeValue(forKey: k) ?? []
        }
        ws.forEach { $0.resume() }
    }

    func filesList(machineId: String, scope: FileScope, path: String, depth: UInt32?, cursor: String?) async throws -> FileDirPage {
        let k = Self.key(machineId, path)
        lock.withLock { recorded.append(Call(machineId: machineId, scope: scope, path: path, depth: depth, cursor: cursor)) }
        await withCheckedContinuation { (c: CheckedContinuation<Void, Never>) in
            let now = lock.withLock { () -> Bool in
                guard held.contains(k) else { return true }
                waiters[k, default: []].append(c)
                return false
            }
            if now { c.resume() }
        }
        let r = lock.withLock { () -> Result<FileDir, FilesError> in
            answered += 1
            return table[Self.key(machineId, path, cursor)] ?? .failure(FilesError(code: "not_found"))
        }
        return FileDirPage(root: FileRoot(scope: scope, dir: nil), dirs: [try r.get()])
    }

    func fileTree(machineId: String, scope: FileScope) -> (any FileTreeHandle)? { nil }
    func filesResolve(machineId: String, link: String, workspaceId: String?, terminalId: String?,
                      conversationId: String?) async throws -> ResolvedFile { throw FilesError(code: "not_found") }
    func filesStat(machineId: String, scope: FileScope, path: String) async throws -> FileStat { throw FilesError(code: "not_found") }
    func filesRead(machineId: String, scope: FileScope, path: String, offset: UInt64, maxBytes: UInt64?,
                   revision: String?) async throws -> FileChunk { throw FilesError(code: "not_found") }
    func watchFile(machineId: String, scope: FileScope, path: String) -> (any FileWatchHandle)? { nil }
}

@Suite struct PathQueryTests {
    @Test func theDirectoryAndThePrefix() {
        func q(_ t: String) -> [String]? { PathQuery(t).map { [$0.dir, $0.prefix] } }
        #expect(q("~") == ["~/", ""])
        #expect(q("~/Pro") == ["~/", "Pro"])
        #expect(q("/") == ["/", ""])
        #expect(q("/usr/lo") == ["/usr/", "lo"])
        #expect(q("~/a/") == ["~/a/", ""])
        #expect(q("rel") == nil)
        #expect(q("") == nil)
        #expect(q("~x") == nil)
    }
}

@Suite @MainActor
struct PathSuggestionsTests {
    typealias Row = PathSuggestions.Row

    /// A list on machine m1 whose loading row does not show unless a test asks for it.
    func model(_ files: FakeListFiles?, delay: Duration = .seconds(30)) -> PathSuggestions {
        PathSuggestions(api: files, machineId: "m1", loadingDelay: delay)
    }

    /// `~/` in the source's order: directories (symlinks to them included) first.
    static let home: [FileEntry] = [
        folder(".cache"), folder(".config"), folder("api"), link("site", to: "dir"), folder("Yahui"),
        file(".zshrc"), link("gone", to: "missing"), link("notes.md", to: "file"), file("README.md"),
        FileEntry(name: "sock", kind: "other"),
    ]

    @Test func foldersOnlyInTheSourcesOrder() async {
        let f = FakeListFiles()
        f.answer("~/", Self.home)
        let s = model(f)
        s.update(text: "~/", machineId: "m1")
        await settle { s.status == .ready }
        #expect(s.rows.map(\.name) == ["api", "site", "Yahui"],
                "a symlink to a folder is a row; files, symlinks to files, broken symlinks and others are not")
        #expect(s.offersShowHidden, "it would add .cache and .config")
        s.update(text: "~/y", machineId: "m1")
        #expect(s.rows.map(\.name) == ["Yahui"], "the prefix ignores case")
        #expect(!s.offersShowHidden, "no hidden folder starts with y")
        s.update(text: "~/", machineId: "m1")
        s.showHidden = true
        #expect(s.rows == [Row(name: ".cache", hidden: true), Row(name: ".config", hidden: true), Row(name: "api", hidden: false),
                           Row(name: "site", hidden: false), Row(name: "Yahui", hidden: false)])
        s.update(text: "~/y", machineId: "m1")
        #expect(s.offersShowHidden, "on: offered without a hidden match, to turn it off")
        s.showHidden = false
        s.update(text: "~/.c", machineId: "m1")
        #expect(s.rows.map(\.name) == [".cache", ".config"], "a prefix with a dot lists hidden folders with the box off")
        #expect(!s.offersShowHidden, "the box would change nothing")
        s.update(text: "rel", machineId: "m1")
        #expect(s.query == nil && s.rows.isEmpty && s.status == .idle && !s.offersShowHidden, "not a path: no list")
        #expect(f.calls.count == 1)
    }

    @Test func choosingAndCompleting() async {
        let f = FakeListFiles()
        f.answer("~/", [folder(".profile.d"), folder("api"), folder("Programs"), folder("Prototypes")])
        f.answer("/srv/", [folder("module-a"), folder("module-b")])
        let s = model(f)
        s.update(text: "~/pr", machineId: "m1")
        await settle { s.status == .ready }
        #expect(s.rows.map(\.name) == ["Programs", "Prototypes"])
        #expect(s.completion() == "~/Pro", "the rows' common start, longer than the typed pr")
        s.update(text: "~/pro", machineId: "m1")
        #expect(s.completion() == nil, "Pro is no longer than pro: nothing to complete")
        #expect(s.text(choosing: s.rows[1]) == "~/Prototypes/", "the directory as typed, the name, a slash")
        s.update(text: "~/prot", machineId: "m1")
        #expect(s.completion() == "~/Prototypes/", "a single row is chosen")
        s.update(text: "~/x", machineId: "m1")
        #expect(s.completion() == nil)
        s.update(text: "/srv/", machineId: "m1")
        await settle { s.status == .ready }
        #expect(s.completion() == "/srv/module-")
    }

    @Test func theHighlightStaysOnItsRow() async {
        let f = FakeListFiles()
        f.answer("~/", [folder("api"), folder("apps"), folder("site")])
        f.answer("~/api/", [folder("api")])
        let s = model(f)
        s.update(text: "~/api/", machineId: "m1")
        await settle { s.status == .ready }
        s.update(text: "~/", machineId: "m1")
        await settle { s.rows.count == 3 }
        s.open = true
        s.moveHighlight(1)
        #expect(s.highlighted == "api", "↓ from none: the first row")
        s.moveHighlight(1)
        s.moveHighlight(1)
        s.moveHighlight(1)
        #expect(s.highlighted == "site", "it stops at the last row")
        s.moveHighlight(-1)
        #expect(s.highlighted == "apps")
        s.update(text: "~/ap", machineId: "m1")
        #expect(s.highlighted == "apps", "still a row")
        s.update(text: "~/api", machineId: "m1")
        #expect(s.highlighted == nil, "no longer a row")
        s.moveHighlight(-1)
        #expect(s.highlighted == "api", "↑ from none: the last row")
        s.update(text: "~/api/", machineId: "m1")
        #expect(s.status == .ready && s.rows.map(\.name) == ["api"])
        #expect(s.highlighted == nil, "another directory: its row of the same name is not the one highlighted")
        s.moveHighlight(1)
        s.open = false
        #expect(s.highlighted == nil, "closing the list drops the highlight")
    }

    @Test func typingWithinADirectorySendsOneRequest() async {
        let f = FakeListFiles()
        f.answer("~/", [folder("api"), folder("apps"), folder("site")])
        let s = model(f)
        for t in ["~/", "~/a", "~/ap", "~/app", "~/ap"] { s.update(text: t, machineId: "m1") }
        await settle { s.status == .ready }
        await quiet()
        #expect(f.calls.count == 1)
        #expect(s.rows.map(\.name) == ["api", "apps"])
    }

    @Test func aDirectoryIsListedOneLevelDeepWithoutAnOrigin() async {
        let f = FakeListFiles()
        f.answer("~/Prototypes/", [folder("yahui")])
        let s = model(f)
        s.update(text: "~/Prototypes/ya", machineId: "m1")
        await settle { s.status == .ready }
        #expect(f.calls == [FakeListFiles.Call(machineId: "m1", scope: .link(terminalId: nil, conversationId: nil),
                                               path: "~/Prototypes/", depth: 1, cursor: nil)])
        #expect(s.rows.map(\.name) == ["yahui"])
    }

    @Test func aNewerDirectoryReplacesTheWaitingOne() async {
        let f = FakeListFiles()
        f.answer("~/a/", [folder("in-a")])
        f.answer("~/b/", [folder("in-b")])
        f.answer("~/c/", [folder("in-c")])
        f.hold("~/a/")
        let s = model(f)
        s.update(text: "~/a/", machineId: "m1")
        await settle { f.calls.count == 1 }
        s.update(text: "~/b/", machineId: "m1")
        s.update(text: "~/c/", machineId: "m1")
        await quiet()
        #expect(f.paths == ["~/a/"], "one request in flight")
        f.release("~/a/")
        await settle { s.status == .ready }
        #expect(f.paths == ["~/a/", "~/c/"], "the first and the last")
        #expect(s.rows.map(\.name) == ["in-c"])
    }

    @Test func aDirectorySeenBeforeShowsAtOnceAndIsReadAgain() async {
        let f = FakeListFiles()
        f.answer("~/a/", [folder("x")])
        f.answer("~/b/", [folder("y")])
        let s = model(f, delay: .milliseconds(1))
        s.update(text: "~/a/", machineId: "m1")
        await settle { s.rows.map(\.name) == ["x"] }
        s.update(text: "~/b/", machineId: "m1")
        await settle { s.rows.map(\.name) == ["y"] }
        f.answer("~/a/", [folder("x"), folder("z")])
        f.hold("~/a/")
        s.update(text: "~/a/", machineId: "m1")
        #expect(s.status == .ready && s.rows.map(\.name) == ["x"], "kept: shown at once")
        await settle { f.calls.count == 3 }
        await quiet()
        #expect(s.status == .ready, "no loading row while a directory seen before is read again")
        f.release("~/a/")
        await settle { s.rows.count == 2 }
        #expect(s.rows.map(\.name) == ["x", "z"])
    }

    @Test func anAnswerForAnotherDirectoryChangesNothingShown() async {
        let f = FakeListFiles()
        f.answer("~/a/", [folder("x")])
        f.answer("~/b/", [folder("y")])
        f.hold("~/a/")
        f.hold("~/b/")
        let s = model(f)
        s.update(text: "~/a/", machineId: "m1")
        await settle { f.calls.count == 1 }
        s.update(text: "~/b/", machineId: "m1")
        f.release("~/a/")
        await settle { f.calls.count == 2 }
        #expect(s.query?.dir == "~/b/" && s.rows.isEmpty && s.status == .idle, "~/a/'s answer is not shown for ~/b/")
        f.release("~/b/")
        await settle { s.status == .ready }
        #expect(s.rows.map(\.name) == ["y"])
        s.update(text: "~/a/", machineId: "m1")
        #expect(s.rows.map(\.name) == ["x"], "the late answer was kept for its own directory")
    }

    @Test func anotherMachineListsThere() async {
        let f = FakeListFiles()
        f.answer("~/", machine: "m1", [folder("on-m1")])
        f.answer("~/", machine: "m2", [folder("on-m2")])
        f.hold("~/", machine: "m1")
        let s = model(f)
        s.update(text: "~/", machineId: "m1")
        await settle { f.calls.count == 1 }
        s.update(text: "~/", machineId: "m2")
        #expect(s.machineId == "m2")
        await settle { s.status == .ready }
        #expect(s.rows.map(\.name) == ["on-m2"])
        #expect(f.calls.map(\.machineId) == ["m1", "m2"], "m1's request in flight does not hold m2's")
        f.release("~/", machine: "m1")
        await quiet()
        #expect(s.rows.map(\.name) == ["on-m2"], "m1's late answer is not shown for m2")
        s.update(text: "~/", machineId: "m1")
        #expect(s.status == .idle && s.rows.isEmpty, "a machine switch keeps nothing")
        await settle { s.status == .ready }
        #expect(s.rows.map(\.name) == ["on-m1"])
    }

    @Test func pagesAreReadWhileTheyEndWithAFolder() async {
        let f = FakeListFiles()
        f.answer("/src/", [folder("a"), folder("b")], next: "d:b")
        f.answer("/src/", cursor: "d:b", [folder("c"), file("x.txt")], next: "f:x.txt")
        f.answer("/src/", cursor: "f:x.txt", [file("y.txt")])
        let s = model(f)
        s.update(text: "/src/", machineId: "m1")
        await settle { s.status == .ready }
        #expect(s.rows.map(\.name) == ["a", "b", "c"])
        #expect(f.calls.map(\.cursor) == [nil, "d:b"], "a page that ends with a file ends the folders")
    }

    @Test func pagingStopsAt2000Folders() async {
        let f = FakeListFiles()
        var cursor: String?
        for p in 0..<5 {
            let names = (0..<500).map { "d\(10000 + p * 500 + $0)" }
            f.answer("/big/", cursor: cursor, names.map(folder), next: "d:" + names[499])
            cursor = "d:" + names[499]
        }
        let s = model(f)
        s.update(text: "/big/", machineId: "m1")
        await settle { s.status == .ready }
        #expect(f.calls.count == 4)
        #expect(s.rows.count == 2000)
    }

    @Test func onlyPermissionDeniedShowsAReason() async {
        let f = FakeListFiles()
        let codes = ["permission_denied", "not_found", "no_route", "forbidden", "protocol_unavailable"]
        for c in codes { f.fail("/\(c)/", c) }
        let s = model(f, delay: .milliseconds(1))
        for (i, c) in codes.enumerated() {
            s.update(text: "/\(c)/", machineId: "m1")
            await settle { f.done == i + 1 }
            await quiet()
            let want: PathSuggestions.Status = c == "permission_denied" ? .failed(c) : .idle
            #expect(s.status == want, "\(c)")
            #expect(s.rows.isEmpty && !s.offersShowHidden, "\(c)")
        }
    }

    @Test func loadingShowsOnlyAfterTheDelay() async {
        let f = FakeListFiles()
        f.answer("~/a/", [folder("x")])
        f.hold("~/a/")
        let s = model(f, delay: .milliseconds(50))
        s.update(text: "~/a/", machineId: "m1")
        #expect(s.status == .idle, "not before the delay")
        await settle { s.status == .loading }
        #expect(s.status == .loading)
        f.release("~/a/")
        await settle { s.status == .ready }
        #expect(s.rows.map(\.name) == ["x"])
        // An answer within the delay: the delay passing later does not show loading.
        let g = FakeListFiles()
        g.answer("~/b/", [folder("y")])
        let t = model(g, delay: .milliseconds(100))
        t.update(text: "~/b/", machineId: "m1")
        await settle { t.status == .ready }
        try? await Task.sleep(for: .milliseconds(150))
        #expect(t.status == .ready)
    }

    @Test func thirtyTwoDirectoriesAreKept() async {
        let f = FakeListFiles()
        for i in 0...32 { f.answer("/d\(i)/", [folder("x\(i)")]) }
        let s = model(f)
        for i in 0...32 {
            s.update(text: "/d\(i)/", machineId: "m1")
            await settle { s.rows.first?.name == "x\(i)" }
        }
        s.update(text: "/d1/", machineId: "m1")
        #expect(s.status == .ready, "kept")
        s.update(text: "/d0/", machineId: "m1")
        #expect(s.status == .idle && s.rows.isEmpty, "the 33rd directory let the first go")
    }

    @Test func withoutAFilesAPINothingWaits() async {
        let s = model(nil, delay: .milliseconds(1))
        s.update(text: "~/", machineId: "m1")
        await quiet()
        #expect(s.query == PathQuery("~/") && s.status == .idle && s.rows.isEmpty)
    }
}

@Suite("Folder list of the forms") @MainActor
struct FormPathSuggestionsTests {
    @Test func newWorkspaceListsItsFolderOnItsMachine() async {
        let c = managedClient()
        c.submitResult = { _ in SubmitOutcome(commandId: "c", status: .accepted, resultJSON: #"{"workspace_id":"w9","tab_id":"t9","pane_id":"p9"}"#) }
        let m = await startedModel(c)
        let f = FakeListFiles()
        f.answer("~/", [folder("notes"), folder("src")])
        f.answer("~/", machine: "m2", [folder("srv")])
        m.filesOverride = f
        #expect(m.pathSuggestions == nil)
        m.openNewWorkspace(machineId: "m1")
        let s = m.pathSuggestions
        #expect(s?.machineId == "m1" && s?.query == PathQuery("~/"))
        await settle { s?.status == .ready }
        #expect(s?.rows.map(\.name) == ["notes", "src"], "the prefilled folder's level, before any edit")
        #expect(s?.open == false && s?.showHidden == false)
        m.dialogs.newWorkspace?.editFolder("~/s")
        #expect(s?.rows.map(\.name) == ["src"], "an edit of the folder narrows the rows")
        m.dialogs.newWorkspace?.chooseFolder("~")
        #expect(s?.rows.count == 2, "a crumb")
        m.dialogs.newWorkspace?.switchMachine("m2", runtimeId: "r2")
        await settle { s?.rows.map(\.name) == ["srv"] }
        #expect(f.calls.map(\.machineId) == ["m1", "m2"], "a machine switch lists on that machine")
        #expect(m.pathSuggestions === s)
        m.dialogs.newWorkspace?.switchMachine("m1", runtimeId: "r1")
        m.dialogs.newWorkspace?.editFolder("~/tmp-x")
        await m.submitNewWorkspace()
        #expect(m.dialogs.newWorkspace == nil)
        #expect(m.pathSuggestions == nil, "gone with the sheet")
    }

    @Test func eachFormHasItsOwnListAndItGoesWithTheForm() async {
        let c = managedClient()
        let m = await startedModel(c)
        m.filesOverride = FakeListFiles()
        m.openNewWorkspace(machineId: "m1")
        let first = m.pathSuggestions
        #expect(first != nil)
        m.cancelNewWorkspace()
        #expect(m.pathSuggestions == nil, "cancelled")
        m.openNewWorktree(w1)
        let s = m.pathSuggestions
        #expect(s != nil && s !== first, "every form starts with a list of its own")
        #expect(s?.machineId == "m1" && s?.query == nil, "an empty folder (the default location) lists nothing")
        m.dialogs.newWorktree?.folder = "~/"
        #expect(s?.query == PathQuery("~/"), "New Worktree's folder is followed")
        m.openNewWorkspace(machineId: "m1")
        #expect(m.pathSuggestions != nil && m.pathSuggestions !== s, "superseded: New Worktree's list went with it")
        m.openOpenWorktree(w1)
        #expect(m.pathSuggestions == nil, "another sheet: no list")
        m.newWorktreeFromOpenList()
        #expect(m.pathSuggestions?.machineId == "m1", "New Worktree from the open list has its list")
        m.cancelNewWorktree()
        #expect(m.pathSuggestions == nil)
    }
}
