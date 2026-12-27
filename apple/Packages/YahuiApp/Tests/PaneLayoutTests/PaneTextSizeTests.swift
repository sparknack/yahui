import AppState
import Foundation
import Testing
@testable import PaneLayout

/// View › Increase, Decrease and Reset Text Size through the command registry (`AppModel.entry`): what the
/// iPad's menu bar and its key monitor run (the Mac's after its own rule for a sheet over the window). They act
/// on the displayed tab's focused pane: a chat changes the chat text size, a terminal the terminals' font size.
@Suite("Pane text size") @MainActor
struct PaneTextSizeTests {
    /// Machine A: workspace w1 with tab t1, its one pane p1 on terminal x1, bound to a conversation.
    final class Stub: ClientAPI, @unchecked Sendable {
        func signals() -> AsyncStream<ClientSignal> { AsyncStream { _ in } }
        func hubs() -> [HubInfo] { [HubInfo(index: 0, gatewayId: "g", connected: true)] }
        func machines() -> [MachineInfo] { [MachineInfo(id: "A", label: "Mac A", reachable: true, link: "online")] }
        func discoverySettled() -> Bool { true }
        func catalog(machineId: String) -> CatalogSnapshot? {
            guard machineId == "A" else { return nil }
            var x1 = TerminalInfo(id: "x1", runtimeId: "r1", label: "codex", paneIds: ["p1"])
            x1.chatBinding = .bound(conversationId: "c1", token: "test", agentKind: "codex", agentName: nil)
            return CatalogSnapshot(
                machineId: "A", runtimes: [RuntimeInfo(id: "r1", backend: "herdr", live: true, capabilities: [])],
                workspaces: [WorkspaceInfo(id: "w1", runtimeId: "r1", label: "one", order: 0, tabIds: ["t1"], activeTabId: "t1")],
                tabs: [TabInfo(id: "t1", workspaceId: "w1", runtimeId: "r1", label: "1", order: 0, paneIds: ["p1"], layout: .pane("p1"))],
                panes: [PaneInfo(id: "p1", runtimeId: "r1", workspaceId: "w1", tabId: "t1", content: .terminal("x1"))],
                terminals: [x1])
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
            throw ViewInputError.closed(code: "unreachable")
        }
        func openTerminalView(machineId: String, terminalId: String, cols: UInt16, rows: UInt16, theme: TerminalThemeValue) async throws -> any TerminalViewHandle {
            throw ViewInputError.closed(code: "unreachable")
        }
        func shutdown() {}
    }

    static let commands: [ShortcutCommand] = [.increasePaneTextSize, .decreasePaneTextSize, .resetPaneTextSize]

    /// A model showing w1 (its pane p1 focused); `terminalFontSize`: this device's default terminal size.
    private func model(terminalFontSize: Double? = nil) async throws -> AppModel {
        let m = AppModel(storage: MemoryStorage(), terminalFontSize: terminalFontSize)
        m.attach(Stub())
        for _ in 0..<100 where m.catalog.catalog("A") == nil { try? await Task.sleep(for: .milliseconds(20)) }
        try #require(m.catalog.catalog("A") != nil, "the catalog arrived")
        m.select(rowId: "workspace:w1")
        try #require(m.focusedPaneId == "p1")
        return m
    }

    /// The command as the menu bar and the key monitor run it: offered, then run.
    private func run(_ m: AppModel, _ c: ShortcutCommand, times: Int = 1) {
        for _ in 0..<times {
            let e = m.entry(c, on: m.currentMenuTarget)
            #expect(e.availability == .enabled, "\(c) offered")
            e.run()
        }
    }

    @Test func aChatPaneChangesTheChatTextSize() async throws {
        let m = try await model()
        try #require(m.paneMode("A", "p1") == .chat)
        run(m, .increasePaneTextSize)
        #expect(m.preferences.chatZoomPercent == 110)
        #expect(m.terminalSettings.value.fontSize == 13, "the terminals' size stays")
        run(m, .decreasePaneTextSize, times: 2)
        #expect(m.preferences.chatZoomPercent == 90)
        run(m, .resetPaneTextSize)
        #expect(m.preferences.chatZoomPercent == 100)
        run(m, .increasePaneTextSize, times: 20)
        #expect(m.preferences.chatZoomPercent == AppPreferences.chatZoomRange.upperBound)
        run(m, .decreasePaneTextSize, times: 20)
        #expect(m.preferences.chatZoomPercent == AppPreferences.chatZoomRange.lowerBound)
        #expect(m.terminalSettings.value.fontSize == 13)
    }

    /// The same pane showing its terminal: the font size, 1 pt a step within the Mac's range.
    @Test func aTerminalPaneChangesTheFontSize() async throws {
        let m = try await model()
        m.showTerminal("A", "p1")
        try #require(m.paneMode("A", "p1") == .terminal)
        run(m, .increasePaneTextSize)
        #expect(m.terminalSettings.value.fontSize == 14)
        #expect(m.preferences.chatZoomPercent == 100, "the chat text size stays")
        run(m, .decreasePaneTextSize, times: 2)
        #expect(m.terminalSettings.value.fontSize == 12)
        run(m, .increasePaneTextSize, times: 20)
        #expect(m.terminalSettings.value.fontSize == TerminalPreferences.sizes.upperBound)
        run(m, .decreasePaneTextSize, times: 20)
        #expect(m.terminalSettings.value.fontSize == TerminalPreferences.sizes.lowerBound)
        run(m, .resetPaneTextSize)
        #expect(m.terminalSettings.value.fontSize == 13)
        #expect(m.preferences.chatZoomPercent == 100)
    }

    /// Reset goes back to this device's own default (the iPhone's, for a Duo laid flat), not the Mac's.
    @Test func resetIsThisDevicesDefault() async throws {
        let m = try await model(terminalFontSize: TerminalPreferences.phoneDefaultSize)
        m.showTerminal("A", "p1")
        try #require(m.terminalSettings.value.fontSize == TerminalPreferences.phoneDefaultSize)
        run(m, .increasePaneTextSize, times: 3)
        #expect(m.terminalSettings.value.fontSize == TerminalPreferences.phoneDefaultSize + 3)
        run(m, .resetPaneTextSize)
        #expect(m.terminalSettings.value.fontSize == TerminalPreferences.phoneDefaultSize)
    }

    /// No tab shown: offered disabled with the reason, and nothing changes.
    @Test func withoutAFocusedPaneNothingChanges() async throws {
        let m = try await model()
        m.select(rowId: nil)
        try #require(m.focusedPaneId == nil)
        for c in Self.commands {
            let e = m.entry(c, on: m.currentMenuTarget)
            #expect(e.availability == .disabled(L10n.t("availability.noPane")), "\(c)")
            e.run()
        }
        #expect(m.preferences.chatZoomPercent == 100)
        #expect(m.terminalSettings.value.fontSize == 13)
    }
}
