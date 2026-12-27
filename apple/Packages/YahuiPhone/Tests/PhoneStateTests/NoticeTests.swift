import AppState
import Foundation
import Testing
@testable import PhoneState

/// A machine whose runtime starts Claude Code; p1 shows x1, an idle shell.
/// Every `agent.launch` is refused with `refusal`; everything else is carried out.
private final class LaunchClient: ClientAPI, @unchecked Sendable {
    let refusal: SubmitOutcome
    private(set) var kinds: [String] = []
    init(refusal: SubmitOutcome) { self.refusal = refusal }

    private var catalog: CatalogSnapshot {
        var rt = RuntimeInfo(id: "r1", backend: "herdr", capabilities: ["agent.launch", "launch.answer", "launch.send"])
        rt.launchers = [LauncherInfo(agent: "claude", name: "Claude Code")]
        return CatalogSnapshot(
            machineId: "m1", runtimes: [rt],
            workspaces: [WorkspaceInfo(id: "w1", runtimeId: "r1", label: "yahui", tabIds: ["t1"])],
            tabs: [TabInfo(id: "t1", workspaceId: "w1", runtimeId: "r1", label: "shell", paneIds: ["p1"], layout: .pane("p1"))],
            panes: [PaneInfo(id: "p1", runtimeId: "r1", workspaceId: "w1", tabId: "t1", content: .terminal("x1"))],
            terminals: [TerminalInfo(id: "x1", runtimeId: "r1", label: "shell", cwd: "/Users/example/yahui", paneIds: ["p1"])])
    }

    func signals() -> AsyncStream<ClientSignal> { AsyncStream { _ in } }
    func hubs() -> [HubInfo] { [HubInfo(index: 0, gatewayId: "g1", connected: true)] }
    func machines() -> [MachineInfo] { [MachineInfo(id: "m1", label: "machine-a", reachable: true)] }
    func discoverySettled() -> Bool { true }
    func catalog(machineId: String) -> CatalogSnapshot? { machineId == "m1" ? catalog : nil }
    func watchCatalog(machineId: String) {}
    func unwatchCatalog(machineId: String) {}
    func sidebar(preferences: SidebarPreferences) -> SidebarTree {
        SidebarTree(machines: [SidebarRow(id: "m", kind: .machine, title: "machine-a", machineId: "m1", children: [
            SidebarRow(id: "w1", kind: .workspace, title: "yahui", machineId: "m1", runtimeId: "r1", workspaceId: "w1")
        ])])
    }
    func submit(machineId: String, kind: String, inputJSON: String, runtimeId: String?, timeoutMs: UInt32) async throws -> SubmitOutcome {
        kinds.append(kind)
        return kind == "agent.launch" ? refusal : SubmitOutcome(commandId: "c-\(kind)", status: .accepted)
    }
    func worktrees(machineId: String, runtimeId: String, workspaceId: String) async throws -> [WorktreeEntry] { [] }
    func command(machineId: String, commandId: String) async throws -> CommandRecordInfo { CommandRecordInfo(id: commandId, kind: "", state: .dispatching) }
    func openView(machineId: String, tabId: String, cols: UInt16, rows: UInt16, theme: TerminalThemeValue, terminals: [String: TerminalCells]) async throws -> any TerminalViewHandle {
        throw ViewInputError.other("none")
    }
    func openTerminalView(machineId: String, terminalId: String, cols: UInt16, rows: UInt16, theme: TerminalThemeValue) async throws -> any TerminalViewHandle {
        throw ViewInputError.other("none")
    }
    func shutdown() {}
}

/// The iPhone's and iPad's notice: what a failed action shows, in the Mac's words.
@MainActor @Suite struct NoticeTests {
    /// Start Agent… on p1, as the phone runs it (it draws the choice), against a refusing source.
    private func refusedLaunch(_ refusal: SubmitOutcome) async -> (AppModel, LaunchClient) {
        let c = LaunchClient(refusal: refusal)
        let m = AppModel(storage: MemoryStorage())
        m.offersAgentPick = true
        m.attach(c)
        m.flushNow()
        #expect(m.canStartAgent("m1", "p1") == .enabled)
        m.openStartAgent("m1", "p1")
        await m.submitAgentPick()
        #expect(c.kinds == ["agent.launch"])
        return (m, c)
    }

    @Test func aBusyTerminalRefusingTheLaunchShowsWhy() async {
        let (m, _) = await refusedLaunch(SubmitOutcome(commandId: "c-l", status: .rejected, errorCode: "rejected",
                                                      errorMessage: "terminal is busy", errorReason: "terminal_busy"))
        let n = PhoneNotice.current(m.commands.toasts)
        #expect(n?.level == .error)
        #expect(n?.message == "Couldn’t start Claude Code: The terminal is busy or not ready yet.")
        #expect(n.flatMap { PhoneNotice.duration($0.level) } != nil, "a failure goes by itself on the phone")
    }

    @Test func anOlderSourceWithoutAgentLaunchShowsWhy() async {
        let (m, _) = await refusedLaunch(SubmitOutcome(commandId: "c-l", status: .rejected, errorCode: "command_not_supported",
                                                      errorMessage: "unknown command kind agent.launch"))
        #expect(PhoneNotice.current(m.commands.toasts)?.message == "Couldn’t start Claude Code: Herdr doesn’t support this here.")
    }

    @Test func newestFirstThenTheOlderOnes() {
        let center = ToastCenter()
        let a = center.show(.error, "first")
        let b = center.show(.error, "second")
        #expect(PhoneNotice.current(center)?.id == b)
        center.dismiss(b)
        #expect(PhoneNotice.current(center)?.id == a)
        center.dismiss(a)
        #expect(PhoneNotice.current(center) == nil)
    }

    @Test func progressStaysUntilItsCommandSettles() {
        #expect(PhoneNotice.duration(.progress) == nil)
        #expect(PhoneNotice.duration(.error)! > PhoneNotice.duration(.info)!)
        #expect(PhoneNotice.duration(.error, voiceOver: true)! > PhoneNotice.duration(.error)!)
    }

    @Test func aToastReplacedInPlaceStartsAgain() {
        let center = ToastCenter()
        let id = center.show(.progress, "Creating tab…", key: "k")
        let before = PhoneNotice.key(PhoneNotice.current(center)!)
        center.show(.error, "Couldn’t create the tab.", key: "k")
        let after = PhoneNotice.current(center)!
        #expect(after.id == id && PhoneNotice.key(after) != before)
    }
}
