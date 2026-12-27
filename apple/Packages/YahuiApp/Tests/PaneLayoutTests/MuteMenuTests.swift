import AppState
import Foundation
import Testing
@testable import PaneLayout

/// Mute Pane and Mute Tab through the command registry (`AppModel.entry`, `currentTitle`): what the context menus,
/// the menu bar and the keyboard run. Each sets the flag as the catalog does not have it when it runs, and its title
/// names what it does to the own flag.
@Suite("Mute menu items") @MainActor
struct MuteMenuTests {
    /// Machine A: workspace w1, tab t1 with p1 (claude on x1) and p2 (a shell on x2), tab t2 with p3 (a browser).
    /// `edit` changes the catalog the next read returns.
    final class Stub: ClientAPI, @unchecked Sendable {
        let lock = NSLock()
        private var snapshot = CatalogSnapshot(
            machineId: "A", runtimes: [RuntimeInfo(id: "r1", backend: "herdr", live: true, capabilities: ["terminal.mute", "tab.mute"])],
            workspaces: [WorkspaceInfo(id: "w1", runtimeId: "r1", label: "one", order: 0, tabIds: ["t1", "t2"], activeTabId: "t1")],
            tabs: [TabInfo(id: "t1", workspaceId: "w1", runtimeId: "r1", label: "1", order: 0, paneIds: ["p1", "p2"],
                           layout: .split(.horizontal, ratio: 0.5, first: .pane("p1"), second: .pane("p2"))),
                   TabInfo(id: "t2", workspaceId: "w1", runtimeId: "r1", label: "2", order: 1, paneIds: ["p3"], layout: .pane("p3"))],
            panes: [PaneInfo(id: "p1", runtimeId: "r1", workspaceId: "w1", tabId: "t1", content: .terminal("x1")),
                    PaneInfo(id: "p2", runtimeId: "r1", workspaceId: "w1", tabId: "t1", content: .terminal("x2")),
                    PaneInfo(id: "p3", runtimeId: "r1", workspaceId: "w1", tabId: "t2", content: .other("browser"))],
            terminals: [TerminalInfo(id: "x1", runtimeId: "r1", label: "claude", agentKind: "claude", status: "blocked", paneIds: ["p1"]),
                        TerminalInfo(id: "x2", runtimeId: "r1", label: "shell", paneIds: ["p2"])])
        private var submitted: [(kind: String, input: String)] = []

        var submits: [(kind: String, input: String)] { lock.withLock { submitted } }

        func edit(_ change: (inout CatalogSnapshot) -> Void) {
            lock.withLock {
                change(&snapshot)
                snapshot.revision = String((Int(snapshot.revision) ?? 0) + 1)
            }
        }

        func signals() -> AsyncStream<ClientSignal> { AsyncStream { _ in } }
        func hubs() -> [HubInfo] { [HubInfo(index: 0, gatewayId: "g", connected: true)] }
        func machines() -> [MachineInfo] { [MachineInfo(id: "A", label: "Mac A", reachable: true, link: "online")] }
        func discoverySettled() -> Bool { true }
        func catalog(machineId: String) -> CatalogSnapshot? { machineId == "A" ? lock.withLock { snapshot } : nil }
        func watchCatalog(machineId: String) {}
        func unwatchCatalog(machineId: String) {}
        func sidebar(preferences: SidebarPreferences) -> SidebarTree {
            SidebarTree(machines: [SidebarRow(id: "machine:A", kind: .machine, title: "Mac A", machineId: "A", children: [
                SidebarRow(id: "workspace:w1", kind: .workspace, title: "one", machineId: "A", runtimeId: "r1", workspaceId: "w1")
            ])])
        }
        func submit(machineId: String, kind: String, inputJSON: String, runtimeId: String?, timeoutMs: UInt32) async throws -> SubmitOutcome {
            lock.withLock { submitted.append((kind, inputJSON)) }
            return SubmitOutcome(commandId: "c", status: .accepted)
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
    }

    static let pane = MenuTarget(machineId: "A", workspaceId: "w1", tabId: "t1", paneId: "p1")
    static let tab = MenuTarget(machineId: "A", workspaceId: "w1", tabId: "t1")

    private func model() async throws -> (AppModel, Stub) {
        let stub = Stub()
        let m = AppModel(storage: MemoryStorage())
        m.attach(stub)
        for _ in 0..<100 where m.catalog.catalog("A") == nil { try? await Task.sleep(for: .milliseconds(20)) }
        try #require(m.catalog.catalog("A") != nil, "the catalog arrived")
        return (m, stub)
    }

    /// The catalog changed by `edit`, read again.
    private func change(_ m: AppModel, _ stub: Stub, _ edit: (inout CatalogSnapshot) -> Void) {
        stub.edit(edit)
        m.refreshAll()
    }

    /// Runs the command as a menu item does and waits for its submit and its end (until then its target waits and the
    /// item is disabled); its kind and input.
    private func run(_ m: AppModel, _ stub: Stub, _ c: ShortcutCommand, on t: MenuTarget) async throws -> (kind: String, input: String) {
        let before = stub.submits.count
        #expect(m.perform(c, on: t), "\(c) offered")
        for _ in 0..<300 where stub.submits.count == before || !m.commands.tracked.isEmpty {
            try? await Task.sleep(for: .milliseconds(10))
        }
        return try #require(stub.submits.count > before ? stub.submits.last : nil, "\(c) submitted nothing")
    }

    /// Mute Pane mutes the pane's terminal; once the catalog says so the item is Unmute Pane and unmutes it.
    @Test func mutePaneTogglesTheTerminalsOwnFlag() async throws {
        let (m, stub) = try await model()
        #expect(m.entry(.toggleMutePane, on: Self.pane).availability == .enabled)
        #expect(m.currentTitle(.toggleMutePane, on: Self.pane) == nil, "the registry's Mute Pane")
        var sent = try await run(m, stub, .toggleMutePane, on: Self.pane)
        #expect(sent.kind == "terminal.mute" && sent.input == #"{"muted":true,"terminal_id":"x1"}"#)
        change(m, stub) {
            $0.terminals[0].muted = true
            $0.terminals[0].alertsMuted = true
        }
        #expect(m.currentTitle(.toggleMutePane, on: Self.pane)?.title == "Unmute Pane")
        #expect(m.currentTitle(.toggleMutePane, on: Self.pane)?.symbol == "bell")
        sent = try await run(m, stub, .toggleMutePane, on: Self.pane)
        #expect(sent.kind == "terminal.mute" && sent.input == #"{"muted":false,"terminal_id":"x1"}"#)
    }

    /// With only its tab muted, a pane's item is Mute Pane and sets its own flag (it stays muted after Unmute Tab);
    /// the tab's item is Unmute Tab.
    @Test func aPaneMutedByItsTabOnlyIsMutedOnItsOwn() async throws {
        let (m, stub) = try await model()
        #expect(m.currentTitle(.toggleMuteTab, on: Self.tab) == nil, "the registry's Mute Tab")
        var sent = try await run(m, stub, .toggleMuteTab, on: Self.tab)
        #expect(sent.kind == "tab.mute" && sent.input == #"{"muted":true,"tab_id":"t1"}"#)
        change(m, stub) {
            $0.tabs[0].muted = true
            $0.terminals[0].alertsMuted = true
            $0.terminals[1].alertsMuted = true
        }
        #expect(m.currentTitle(.toggleMuteTab, on: Self.tab)?.title == "Unmute Tab")
        #expect(m.currentTitle(.toggleMuteTab, on: Self.tab)?.symbol == "bell")
        #expect(m.currentTitle(.toggleMutePane, on: Self.pane) == nil, "Mute Pane: the pane's own flag is off")
        sent = try await run(m, stub, .toggleMutePane, on: Self.pane)
        #expect(sent.input == #"{"muted":true,"terminal_id":"x1"}"#)
        sent = try await run(m, stub, .toggleMuteTab, on: Self.tab)
        #expect(sent.kind == "tab.mute" && sent.input == #"{"muted":false,"tab_id":"t1"}"#)
    }

    /// Hidden for a pane without a terminal and where the runtime lacks the capability: nothing runs.
    @Test func hiddenWithoutATerminalOrTheCapability() async throws {
        let (m, stub) = try await model()
        let browser = MenuTarget(machineId: "A", workspaceId: "w1", tabId: "t2", paneId: "p3")
        #expect(m.entry(.toggleMutePane, on: browser).availability == .hidden)
        change(m, stub) { $0.runtimes[0].capabilities = [] }
        #expect(m.entry(.toggleMutePane, on: Self.pane).availability == .hidden)
        #expect(m.entry(.toggleMuteTab, on: Self.tab).availability == .hidden)
        #expect(!m.perform(.toggleMuteTab, on: Self.tab) && !m.perform(.toggleMutePane, on: Self.pane))
        #expect(stub.submits.isEmpty)
    }
}
