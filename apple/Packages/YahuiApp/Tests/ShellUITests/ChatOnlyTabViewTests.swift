#if os(macOS)
import AppKit
import AppState
import DesignSystem
import Foundation
import Testing
@testable import ShellUI

/// A tab whose panes all show their chat has no terminal view in the window: the shell opens none
/// and sends no size or focus, so the tab's terminal on another device keeps its own size. One pane
/// switched to its terminal opens the tab's view at the grid's size; switched back, the view closes
/// (not hidden: a hidden view keeps the tab's size in the runtime).
@Suite("A chat-only tab's terminal view", .serialized) @MainActor
struct ChatOnlyTabViewTests {
    /// A view that sends nothing and records what it is sent.
    final class RecordingView: TerminalViewHandle, @unchecked Sendable {
        let lock = NSLock()
        private var waiter: CheckedContinuation<[ViewEventValue]?, Never>?
        private var ended = false
        private var sent: [String] = []

        var inputs: [String] { lock.withLock { sent } }
        var closed: Bool { lock.withLock { ended } }

        func describe() -> ViewDescription { ViewDescription(viewId: "v1", mode: .rendered, visibility: true) }
        func nextEvents() async -> [ViewEventValue]? {
            await withCheckedContinuation { c in
                lock.lock()
                if ended { lock.unlock(); c.resume(returning: nil); return }
                waiter = c
                lock.unlock()
            }
        }
        func close() async {
            let w = lock.withLock { () -> CheckedContinuation<[ViewEventValue]?, Never>? in
                ended = true
                let w = waiter
                waiter = nil
                return w
            }
            w?.resume(returning: nil)
        }
        private func record(_ s: String) -> UInt64 {
            lock.withLock {
                sent.append(s)
                return UInt64(sent.count)
            }
        }
        func enqueueKey(terminalId: String, key: SemanticKey) throws(ViewInputError) -> UInt64 { record("key") }
        func enqueueText(terminalId: String, text: String) throws(ViewInputError) -> UInt64 { record("text") }
        func enqueuePaste(terminalId: String, text: String) throws(ViewInputError) -> UInt64 { record("paste") }
        func enqueueBytes(terminalId: String, data: Data) throws(ViewInputError) -> UInt64 { record("bytes") }
        func enqueueAutomatic(terminalId: String, data: Data) throws(ViewInputError) -> UInt64 { record("automatic") }
        func enqueueMouse(terminalId: String, mouse: SemanticMouse) throws(ViewInputError) -> UInt64 { record("mouse") }
        func enqueueFocus(_ focused: Bool, terminalId: String?) throws(ViewInputError) -> UInt64 { record("focus \(focused)") }
        func enqueueResize(cols: UInt16, rows: UInt16, terminals: [String: TerminalCells]) throws(ViewInputError) -> UInt64 { record("resize \(cols)x\(rows)") }
        func enqueueVisibility(_ visible: Bool) throws(ViewInputError) -> UInt64 { record("visibility \(visible)") }
        func setTheme(_ theme: TerminalThemeValue) async throws(ViewInputError) { _ = record("theme \(theme.appearance)") }
    }

    /// Machine A: workspace w1, its tab t1 split into p1 and p2, both agents bound to a conversation.
    final class Stub: ClientAPI, @unchecked Sendable {
        let lock = NSLock()
        private var opened: [String] = []
        private var made: [RecordingView] = []
        private var continuation: AsyncStream<ClientSignal>.Continuation?

        var opens: [String] { lock.withLock { opened } }
        var views: [RecordingView] { lock.withLock { made } }

        func signals() -> AsyncStream<ClientSignal> { AsyncStream { c in lock.withLock { continuation = c } } }
        func hubs() -> [HubInfo] { [HubInfo(index: 0, gatewayId: "g", connected: true)] }
        func machines() -> [MachineInfo] { [MachineInfo(id: "A", label: "Mac A", reachable: true, link: "online")] }
        func discoverySettled() -> Bool { true }
        func catalog(machineId: String) -> CatalogSnapshot? {
            guard machineId == "A" else { return nil }
            let rt = RuntimeInfo(id: "r1", backend: "herdr", live: true, capabilities: ["pane.split", "pane.close"])
            var x1 = TerminalInfo(id: "x1", runtimeId: "r1", label: "codex", agentKind: "codex", paneIds: ["p1"])
            x1.chatBinding = .bound(conversationId: "c1", token: "test", agentKind: "codex", agentName: nil)
            var x2 = TerminalInfo(id: "x2", runtimeId: "r1", label: "claude", agentKind: "claude", paneIds: ["p2"])
            x2.chatBinding = .bound(conversationId: "c2", token: "test", agentKind: "claude", agentName: nil)
            return CatalogSnapshot(
                machineId: "A", runtimes: [rt],
                workspaces: [WorkspaceInfo(id: "w1", runtimeId: "r1", label: "one", order: 0, tabIds: ["t1"], activeTabId: "t1")],
                tabs: [TabInfo(id: "t1", workspaceId: "w1", runtimeId: "r1", label: "1", order: 0, paneIds: ["p1", "p2"],
                               layout: .split(.horizontal, ratio: 0.5, first: .pane("p1"), second: .pane("p2")))],
                panes: [PaneInfo(id: "p1", runtimeId: "r1", workspaceId: "w1", tabId: "t1", content: .terminal("x1")),
                        PaneInfo(id: "p2", runtimeId: "r1", workspaceId: "w1", tabId: "t1", content: .terminal("x2"))],
                terminals: [x1, x2])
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
            lock.withLock {
                let v = RecordingView()
                opened.append(tabId)
                made.append(v)
                return v
            }
        }
        func openTerminalView(machineId: String, terminalId: String, cols: UInt16, rows: UInt16, theme: TerminalThemeValue) async throws -> any TerminalViewHandle {
            throw ViewInputError.closed(code: "unreachable")
        }
        func shutdown() {}
    }

    /// Lets the main actor run (the model's flushes and the size gate's reports are tasks on it).
    private func pump(_ seconds: Double = 0.05) async {
        try? await Task.sleep(for: .seconds(seconds))
    }

    private func waitFor(_ cond: () -> Bool, sourceLocation: SourceLocation = #_sourceLocation) async {
        let deadline = ContinuousClock.now + .seconds(20)
        while ContinuousClock.now < deadline {
            if cond() { return }
            await pump(0.01)
        }
        if !cond() { Issue.record("timed out waiting for the condition", sourceLocation: sourceLocation) }
    }

    @Test func aChatOnlyTabOpensNoViewUntilAPaneShowsItsTerminal() async throws {
        _ = NSApplication.shared
        let runtime = try #require(ShellWindowSuites.SidebarListTests.runtime, "a Ghostty runtime for the shell")
        let stub = Stub()
        let model = AppModel(storage: MemoryStorage())
        model.attach(stub)
        for _ in 0..<100 where model.catalog.catalog("A") == nil { await pump() }
        try #require(model.catalog.catalog("A") != nil, "the catalog arrived")
        model.select(rowId: "workspace:w1")
        model.focusArea = .panes
        try #require(model.displayedTab?.id == "t1")
        let shell = Shell(model: model, runtime: runtime)
        // The grid's size, as the grid reports it.
        shell.paneArea = CGSize(width: 1000, height: 700)
        // The window's terminal theme, as the window gives it: views open with it.
        shell.applyTheme(Theme.system(for: .light))

        #expect(!shell.displayKey.terminal)
        shell.syncDisplay()
        shell.sizeShown("t1")
        await pump(0.3)
        #expect(stub.opens.isEmpty, "no view of a tab drawn without a terminal")
        #expect(shell.sessions.current(for: shell) == nil, "the grid has no session to size or focus")

        // p2 shows its terminal: the key the window follows changes, and the tab's view opens.
        let chatOnly = shell.displayKey
        model.togglePaneMode("A", "p2")
        #expect(shell.displayKey != chatOnly && shell.displayKey.terminal)
        shell.syncDisplay()
        await waitFor { shell.pool.current?.phase == .open }
        #expect(stub.opens == ["t1"])
        let view = try #require(stub.views.first)

        // Back to its chat: the view closes, and is not hidden.
        model.togglePaneMode("A", "p2")
        #expect(!shell.displayKey.terminal)
        shell.syncDisplay()
        await waitFor { view.closed }
        #expect(!view.inputs.contains("visibility false"), "closed, not hidden")
        #expect(shell.pool.current == nil && shell.pool.hidden.isEmpty)
        #expect(stub.opens == ["t1"])
    }
}
#endif
