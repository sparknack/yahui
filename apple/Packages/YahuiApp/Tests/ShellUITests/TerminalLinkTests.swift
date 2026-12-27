#if os(macOS)
import AppKit
import AppState
import Foundation
import TerminalSession
import Testing
@testable import ShellUI

/// A terminal's link, as its session hands it to the pool's opener: opened by the link rules on the
/// terminal's machine, for the workspace of its pane and the terminal; or its address copied, a
/// relative path joined with the terminal's folder.
@Suite("A terminal's links", .serialized) @MainActor
struct TerminalLinkTests {
    /// Machine A: workspace w1, its tab t1 with pane p1 showing terminal x1 in /Users/example/proj.
    final class Stub: ClientAPI, @unchecked Sendable {
        func signals() -> AsyncStream<ClientSignal> { AsyncStream { _ in } }
        func hubs() -> [HubInfo] { [HubInfo(index: 0, gatewayId: "g", connected: true)] }
        func machines() -> [MachineInfo] { [MachineInfo(id: "A", label: "Mac A", reachable: true, link: "online")] }
        func discoverySettled() -> Bool { true }
        func catalog(machineId: String) -> CatalogSnapshot? {
            guard machineId == "A" else { return nil }
            let rt = RuntimeInfo(id: "r1", backend: "herdr", live: true, capabilities: [])
            return CatalogSnapshot(
                machineId: "A", runtimes: [rt],
                workspaces: [WorkspaceInfo(id: "w1", runtimeId: "r1", label: "one", order: 0, tabIds: ["t1"], activeTabId: "t1")],
                tabs: [TabInfo(id: "t1", workspaceId: "w1", runtimeId: "r1", label: "1", order: 0, paneIds: ["p1"], layout: .pane("p1"))],
                panes: [PaneInfo(id: "p1", runtimeId: "r1", workspaceId: "w1", tabId: "t1", content: .terminal("x1"))],
                terminals: [TerminalInfo(id: "x1", runtimeId: "r1", label: "zsh", cwd: "/Users/example/proj", paneIds: ["p1"])])
        }
        func watchCatalog(machineId: String) {}
        func unwatchCatalog(machineId: String) {}
        func sidebar(preferences: SidebarPreferences) -> SidebarTree {
            SidebarTree(machines: [SidebarRow(id: "machine:A", kind: .machine, title: "Mac A", machineId: "A", children: [
                SidebarRow(id: "workspace:w1", kind: .workspace, title: "one", machineId: "A", runtimeId: "r1", workspaceId: "w1")
            ])])
        }
        func submit(machineId: String, kind: String, inputJSON: String, runtimeId: String?, timeoutMs: UInt32) async throws -> SubmitOutcome {
            SubmitOutcome(commandId: "c", status: .accepted)
        }
        func worktrees(machineId: String, runtimeId: String, workspaceId: String) async throws -> [WorktreeEntry] { [] }
        func command(machineId: String, commandId: String) async throws -> CommandRecordInfo {
            CommandRecordInfo(id: commandId, kind: "", state: .accepted)
        }
        func openView(machineId: String, tabId: String, cols: UInt16, rows: UInt16, theme: TerminalThemeValue, terminals: [String: TerminalCells]) async throws -> any TerminalViewHandle {
            throw ViewInputError.closed(code: "not_found")
        }
        func openTerminalView(machineId: String, terminalId: String, cols: UInt16, rows: UInt16, theme: TerminalThemeValue) async throws -> any TerminalViewHandle {
            throw ViewInputError.closed(code: "not_found")
        }
        func shutdown() {}
    }

    /// Records each resolve (machine, link, workspace, terminal); none resolves.
    final class Files: FilesAPI, @unchecked Sendable {
        let lock = NSLock()
        private var asked: [String] = []
        var resolves: [String] { lock.withLock { asked } }

        func fileTree(machineId: String, scope: FileScope) -> (any FileTreeHandle)? { nil }
        func filesResolve(machineId: String, link: String, workspaceId: String?, terminalId: String?,
                          conversationId: String?) async throws -> ResolvedFile {
            lock.withLock { asked.append([machineId, link, workspaceId ?? "-", terminalId ?? "-"].joined(separator: " ")) }
            throw FilesError(code: "not_found")
        }
        func filesStat(machineId: String, scope: FileScope, path: String) async throws -> FileStat { throw FilesError(code: "not_found") }
        func filesRead(machineId: String, scope: FileScope, path: String, offset: UInt64, maxBytes: UInt64?,
                       revision: String?) async throws -> FileChunk { throw FilesError(code: "not_found") }
        func watchFile(machineId: String, scope: FileScope, path: String) -> (any FileWatchHandle)? { nil }
    }

    @MainActor final class Opened { var urls: [URL] = [] }

    private func waitFor(_ cond: () -> Bool, sourceLocation: SourceLocation = #_sourceLocation) async {
        let deadline = ContinuousClock.now + .seconds(20)
        while ContinuousClock.now < deadline {
            if cond() { return }
            try? await Task.sleep(for: .milliseconds(10))
        }
        if !cond() { Issue.record("timed out waiting for the condition", sourceLocation: sourceLocation) }
    }

    @Test func aLinkOpensOrIsCopiedForItsTerminal() async throws {
        let model = AppModel(storage: MemoryStorage())
        model.attach(Stub())
        await waitFor { model.catalog.catalog("A") != nil }
        let files = Files()
        model.filesOverride = files
        let opened = Opened()
        model.openExternal = { opened.urls.append($0) }
        let pasteboard = "local.yahui.test.terminal-links.\(ProcessInfo.processInfo.processIdentifier)"
        defer { NSPasteboard(name: NSPasteboard.Name(pasteboard)).releaseGlobally() }
        await YahuiPasteboard.$scoped.withValue(pasteboard) {
            let board = NSPasteboard(name: NSPasteboard.Name(pasteboard))

            // Open: a web link outside Yahui; a path resolved on A for p1's workspace and the terminal.
            Shell.terminalLink("https://example.com/a?b=1", .open, machineId: "A", terminalId: "x1", model: model)
            await waitFor { opened.urls.count == 1 }
            #expect(opened.urls.map(\.absoluteString) == ["https://example.com/a?b=1"])
            Shell.terminalLink("./src/a.rs:3", .open, machineId: "A", terminalId: "x1", model: model)
            await waitFor { files.resolves.count == 1 }
            #expect(files.resolves == ["A ./src/a.rs:3 w1 x1"])

            // Copy: a relative path in the terminal's folder; a web link as it is.
            Shell.terminalLink("./src/a.rs:3", .copy, machineId: "A", terminalId: "x1", model: model)
            #expect(board.string(forType: .string) == "/Users/example/proj/src/a.rs:3")
            Shell.terminalLink("https://example.com/a?b=1", .copy, machineId: "A", terminalId: "x1", model: model)
            #expect(board.string(forType: .string) == "https://example.com/a?b=1")

            // The menu is the view's: nothing opens, nothing is copied.
            Shell.terminalLink("https://example.com/c", .menu(CGPoint(x: 10, y: 10)), machineId: "A", terminalId: "x1", model: model)
            try? await Task.sleep(for: .milliseconds(100))
            #expect(opened.urls.count == 1 && files.resolves.count == 1)
            #expect(board.string(forType: .string) == "https://example.com/a?b=1")
        }
    }
}
#endif
