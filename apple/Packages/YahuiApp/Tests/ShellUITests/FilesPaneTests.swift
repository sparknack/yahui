#if os(macOS)
import AppKit
import AppState
import PaneLayout
import SwiftUI
import Testing
@testable import ShellUI

extension ShellWindowSuites {
/// The right sidebar's Files and Changes tabs follow the client. The Mac's window restores a
/// workspace and the open tab while its own hub is still starting; a tree made then, with no files
/// API, said the machine's Yahui was too old to show files, for good (another workspace and back
/// showed them), and Changes said the same until the client came. Each waits until a client is
/// there, then loads by itself; a new client (a reconnect) gets new ones; the upgrade line is only
/// an answer.
@Suite("Files and Changes panes", .serialized) @MainActor
struct FilesPaneTests {
    /// A client with the files and git APIs: the root lists `files` at once and the Changes list
    /// `changed` (unstaged), or both answer only the failure `code`.
    final class Client: ClientAPI, FilesAPI, GitAPI, @unchecked Sendable {
        let files: [String]
        let changed: [String]
        let code: String?
        init(files: [String] = [], changed: [String] = [], answers code: String? = nil) {
            self.files = files; self.changed = changed; self.code = code
        }

        func signals() -> AsyncStream<ClientSignal> { AsyncStream { _ in } }
        func hubs() -> [HubInfo] { [HubInfo(index: 0, gatewayId: "g", connected: true)] }
        func machines() -> [MachineInfo] { [MachineInfo(id: "A", label: "A", reachable: true, link: "online")] }
        func discoverySettled() -> Bool { true }
        func catalog(machineId: String) -> CatalogSnapshot? { nil }
        func watchCatalog(machineId: String) {}
        func unwatchCatalog(machineId: String) {}
        func sidebar(preferences: SidebarPreferences) -> SidebarTree { SidebarTree() }
        func submit(machineId: String, kind: String, inputJSON: String, runtimeId: String?, timeoutMs: UInt32) async throws -> SubmitOutcome {
            SubmitOutcome(commandId: "c", status: .accepted)
        }
        func worktrees(machineId: String, runtimeId: String, workspaceId: String) async throws -> [WorktreeEntry] { [] }
        func command(machineId: String, commandId: String) async throws -> CommandRecordInfo {
            CommandRecordInfo(id: commandId, kind: "", state: .accepted)
        }
        func openView(machineId: String, tabId: String, cols: UInt16, rows: UInt16, theme: TerminalThemeValue, terminals: [String: TerminalCells]) async throws -> any TerminalViewHandle {
            throw ViewInputError.closed(code: "unreachable")
        }
        func openTerminalView(machineId: String, terminalId: String, cols: UInt16, rows: UInt16, theme: TerminalThemeValue) async throws -> any TerminalViewHandle {
            throw ViewInputError.closed(code: "unreachable")
        }
        func shutdown() {}

        func fileTree(machineId: String, scope: FileScope) -> (any FileTreeHandle)? { Tree(scope: scope, names: files, code: code) }
        func filesResolve(machineId: String, link: String, workspaceId: String?, terminalId: String?,
                          conversationId: String?) async throws -> ResolvedFile { throw FilesError(code: "not_found") }
        func filesStat(machineId: String, scope: FileScope, path: String) async throws -> FileStat { throw FilesError(code: "not_found") }
        func filesRead(machineId: String, scope: FileScope, path: String, offset: UInt64, maxBytes: UInt64?,
                       revision: String?) async throws -> FileChunk { throw FilesError(code: "not_found") }
        func watchFile(machineId: String, scope: FileScope, path: String) -> (any FileWatchHandle)? { nil }

        func changes(machineId: String, workspaceId: String) -> (any ChangesHandle)? { Changes(paths: changed, code: code) }
        func readSide(machineId: String, workspaceId: String, side: GitSide) async throws -> SideContent { throw FilesError(code: "not_found") }
        func gitDiff(machineId: String, workspaceId: String, file: ChangedFile, mergeBase: String?) async throws -> GitPatch {
            GitPatch(patch: "")
        }
    }

    /// A root listed at once (`names`), or one whose only answer is the failure `code`.
    final class Tree: FileTreeHandle, @unchecked Sendable {
        let scope: FileScope
        let listing: FileDir?
        private let cont: AsyncStream<FileTreeEvent>.Continuation
        private var it: AsyncStream<FileTreeEvent>.Iterator
        init(scope: FileScope, names: [String], code: String?) {
            self.scope = scope
            listing = code == nil ? FileDir(path: "", entries: names.map { FileEntry(name: $0, kind: "file", size: 1) }) : nil
            let (s, c) = AsyncStream<FileTreeEvent>.makeStream()
            cont = c
            it = s.makeAsyncIterator()
            if let code { c.yield(.failed(path: "", code: code, message: "")) }
        }
        func root() -> FileRoot? { FileRoot(scope: scope, dir: "/Users/example/proj") }
        func dir(_ path: String) -> FileDir? { path.isEmpty ? listing : nil }
        func loading(_ path: String) -> Bool { false }
        func expand(_ path: String) -> FileDir? { dir(path) }
        func collapse(_ path: String) {}
        func refresh() {}
        func loadMore(_ path: String) async throws -> FileDir? { nil }
        func next() async -> FileTreeEvent? { await it.next() }
        func close() { cont.finish() }
    }

    /// Changes listed at once (`paths`, unstaged), or ones whose only answer is the failure `code`.
    final class Changes: ChangesHandle, @unchecked Sendable {
        let listing: GitStatus?
        let code: String?
        private let cont: AsyncStream<ChangesEvent>.Continuation
        private var it: AsyncStream<ChangesEvent>.Iterator
        init(paths: [String], code: String?) {
            self.code = code
            listing = code == nil
                ? GitStatus(comparison: "uncommitted", repo: GitRepoState(branch: "main"), stamp: "s1",
                            counts: GitCounts(uncommitted: UInt64(paths.count), unstaged: UInt64(paths.count)),
                            files: paths.map { ChangedFile(path: $0, section: "unstaged", status: "modified") })
                : nil
            let (s, c) = AsyncStream<ChangesEvent>.makeStream()
            cont = c
            it = s.makeAsyncIterator()
        }
        func status() -> GitStatus? { listing }
        func loading() -> Bool { false }
        func load() {
            if let code { cont.yield(.failed(code: code, message: "")) } else { cont.yield(.loaded) }
        }
        func setComparison(_ comparison: String, base: String?) { load() }
        func file(section: String, path: String) -> FileLoad? { nil }
        func open(section: String, path: String) -> FileLoad? { nil }
        func prefetch(_ count: UInt32) {}
        func patch(section: String, path: String) async throws -> GitPatch { GitPatch(patch: "") }
        func next() async -> ChangesEvent? { await it.next() }
        func close() { cont.finish() }
    }

    /// Lets the main actor run (the model's flushes and the window's updates are jobs on it).
    private func pump(_ seconds: Double = 0.3) async {
        try? await Task.sleep(for: .seconds(seconds))
    }

    private var frames: [String: CGRect] { DebugFrames.shared.frames }

    /// The main window as the Mac restores it while its own hub starts: no client, workspace w of
    /// machine A selected, the right sidebar on `tab`.
    private func host(_ tab: SidebarTab = .files) async throws -> (NSWindow, Shell) {
        let runtime = try #require(SidebarListTests.runtime, "a Ghostty runtime for the shell")
        DebugFrames.recordsAll = true
        let model = AppModel(storage: MemoryStorage())
        model.connecting()
        model.window.select(row: nil, workspace: WorkspaceRef(machineId: "A", workspaceId: "w"))
        model.window.inspectorVisible = true
        model.filePanel.sidebarTab = tab
        let shell = Shell(model: model, runtime: runtime)
        let window = NSWindow(contentRect: NSRect(x: 60, y: 60, width: 1200, height: 700),
                              styleMask: [.titled, .closable, .resizable, .miniaturizable, .fullSizeContentView], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        let host = NSHostingController(rootView: MainWindow(shell: shell))
        host.sceneBridgingOptions = [.toolbars, .title]
        host.sizingOptions = []
        window.contentViewController = host
        window.titlebarAppearsTransparent = true
        window.titleVisibility = .hidden
        window.toolbarStyle = .unified
        window.setContentSize(NSSize(width: 1200, height: 700))
        window.orderFront(nil)
        await pump(1.0)
        try #require(frames[tab == .files ? "file-tree" : "changes"] != nil, "the \(tab.rawValue) tab shows")
        return (window, shell)
    }

    @Test func theTreeLoadsWhenTheClientComesAndANewClientGetsANewOne() async throws {
        let (window, shell) = try await host()
        defer { window.close() }
        let model = shell.model
        #expect(shell.fileTree == nil, "no tree without a files API")
        #expect(frames["file-tree-loading"] != nil, "the pane waits")
        #expect(frames["file-tree-failure"] == nil, "nothing answered: no failure line")

        model.attach(Client(files: ["README.md"]))
        await pump()
        let tree = try #require(shell.fileTree, "the tree, once the client's files API is there")
        #expect(tree.rootFailure == nil)
        #expect(tree.rows.map(\.id) == ["README.md"])
        #expect(frames["file-row:README.md"] != nil, "its row drawn")
        #expect(frames["file-tree-loading"] == nil)

        // A reconnect: the client ends and a new one is attached; the old client's tree goes with it.
        model.start(invites: "", source: nil) { _ in Client(files: ["notes.md"]) }
        await pump()
        #expect(shell.fileTree?.rows.map(\.id) == ["notes.md"])
        #expect(frames["file-row:notes.md"] != nil, "the new client's tree drawn")
        #expect(frames["file-row:README.md"] == nil)
    }

    @Test func theChangesLoadWhenTheClientComesAndANewClientGetsNewOnes() async throws {
        let (window, shell) = try await host(.changes)
        defer { window.close() }
        let model = shell.model
        #expect(shell.changes == nil, "no Changes without a git API")
        #expect(frames["changes-loading"] != nil, "the pane waits")
        #expect(frames["changes-failure"] == nil, "nothing answered: no failure line")

        model.attach(Client(changed: ["a.rs"]))
        await pump()
        let c = try #require(shell.changes, "the Changes, once the client's git API is there")
        #expect(c.failure == nil)
        #expect(c.files.map(\.path) == ["a.rs"])
        #expect(frames["change-row:unstaged:a.rs"] != nil, "its row drawn")
        #expect(frames["changes-loading"] == nil)

        // A reconnect: the old client's Changes (their watches ended with it) give way to the new one's.
        model.start(invites: "", source: nil) { _ in Client(changed: ["b.rs"]) }
        await pump()
        #expect(shell.changes?.files.map(\.path) == ["b.rs"])
        #expect(frames["change-row:unstaged:b.rs"] != nil, "the new client's Changes drawn")
        #expect(frames["change-row:unstaged:a.rs"] == nil)
    }

    @Test func theUpgradeLineIsTheFarSidesAnswer() async throws {
        let (window, shell) = try await host()
        defer { window.close() }
        let model = shell.model
        #expect(frames["file-tree-failure"] == nil, "nothing answered yet")
        model.attach(Client(answers: "protocol_unavailable"))
        await pump()
        #expect(shell.fileTree?.rootFailure?.code == "protocol_unavailable")
        #expect(frames["file-tree-failure"] != nil, "the Files upgrade line")
        #expect(frames["file-tree-loading"] == nil)

        // The Changes tab (its segment does the same).
        model.filePanel.sidebarTab = .changes
        shell.syncFiles()
        await pump()
        #expect(shell.changes?.failure?.code == "protocol_unavailable")
        #expect(frames["changes-failure"] != nil, "the Changes upgrade line")
        #expect(frames["changes-loading"] == nil)
    }
}
}
#endif
