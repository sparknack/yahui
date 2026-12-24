import AppState
import Foundation
import Testing
@testable import PhoneState

/// A start before any hub answered, as the client library gives it from the state it kept (01.01 §6.5): the
/// machines listed without a route, discovery not settled, each catalog the kept one (stale), the projection's rows
/// drawn as last seen. Home lists them in their normal look; nothing may act on them; the live state replaces them
/// in place.
@MainActor @Suite struct StartCacheTests {
    final class Client: ClientAPI, @unchecked Sendable {
        var catalogs: [String: CatalogSnapshot]
        var tree: SidebarTree
        var machineList: [MachineInfo]
        var settled = false
        init(catalogs: [String: CatalogSnapshot], tree: SidebarTree, machines: [MachineInfo]) {
            self.catalogs = catalogs; self.tree = tree; self.machineList = machines
        }
        func signals() -> AsyncStream<ClientSignal> { AsyncStream { _ in } }
        func hubs() -> [HubInfo] { [HubInfo(index: 0, gatewayId: "g1", connected: settled)] }
        func machines() -> [MachineInfo] { machineList }
        func discoverySettled() -> Bool { settled }
        func catalog(machineId: String) -> CatalogSnapshot? { catalogs[machineId] }
        func watchCatalog(machineId: String) {}
        func unwatchCatalog(machineId: String) {}
        func sidebar(preferences: SidebarPreferences) -> SidebarTree { tree }
        func submit(machineId: String, kind: String, inputJSON: String, runtimeId: String?, timeoutMs: UInt32) async throws -> SubmitOutcome {
            SubmitOutcome(commandId: "c", status: .accepted)
        }
        func worktrees(machineId: String, runtimeId: String, workspaceId: String) async throws -> [WorktreeEntry] { [] }
        func command(machineId: String, commandId: String) async throws -> CommandRecordInfo { CommandRecordInfo(id: commandId, kind: "", state: .dispatching) }
        func openView(machineId: String, tabId: String, cols: UInt16, rows: UInt16, terminals: [String: TerminalCells]) async throws -> any TerminalViewHandle {
            throw ViewInputError.other("none")
        }
        func openTerminalView(machineId: String, terminalId: String, cols: UInt16, rows: UInt16) async throws -> any TerminalViewHandle {
            throw ViewInputError.other("none")
        }
        func shutdown() {}
    }

    /// studio's kept catalog: meadow with one tab whose agent finished a turn nobody has looked at (`done`).
    static func catalog(stale: Bool) -> CatalogSnapshot {
        CatalogSnapshot(
            machineId: "m1", stale: stale,
            runtimes: [RuntimeInfo(id: "r1", backend: "herdr", sessionName: "default", epoch: "e1", live: true, capabilities: [SeenMarks.kind])],
            workspaces: [WorkspaceInfo(id: "w1", runtimeId: "r1", label: "meadow", tabIds: ["t1"])],
            tabs: [TabInfo(id: "t1", workspaceId: "w1", runtimeId: "r1", label: "bench", paneIds: ["p1"])],
            panes: [PaneInfo(id: "p1", runtimeId: "r1", workspaceId: "w1", tabId: "t1", content: .terminal("x1"))],
            terminals: [TerminalInfo(id: "x1", runtimeId: "r1", agentKind: "claude", status: "done", paneIds: ["p1"])])
    }

    /// The projection: `reachable` is the row's look (a held machine's rows are drawn reachable).
    static func tree(reachable: Bool) -> SidebarTree {
        SidebarTree(machines: [SidebarRow(id: "m", kind: .machine, title: "studio", machineId: "m1", reachable: reachable, stale: !reachable, children: [
            SidebarRow(id: "w1", kind: .workspace, title: "meadow", machineId: "m1", runtimeId: "r1", workspaceId: "w1",
                       reachable: reachable, stale: !reachable,
                       status: SidebarRowStatus(state: "done", attention: false, terminalId: "x1")),
        ])])
    }

    /// The start: kept rows, the machine listed without a route.
    func start() -> (AppModel, Client) {
        let client = Client(catalogs: ["m1": Self.catalog(stale: true)], tree: Self.tree(reachable: true),
                            machines: [MachineInfo(id: "m1", label: "studio", reachable: false)])
        let m = AppModel(storage: MemoryStorage())
        m.attach(client)
        m.flushNow()
        return (m, client)
    }

    /// Before any machine answered, Home lists the kept machine, its workspace and its status, without the
    /// "offline" footer; judged unreachable later, the footer comes as before.
    @Test func homeListsTheKeptMachineInItsNormalLook() {
        let (m, client) = start()
        #expect(!m.connection.discoverySettled)
        #expect(m.catalog.catalog("m1")?.workspaces.map(\.label) == ["meadow"], "the kept catalog is in the store")
        let sections = HomeModel.sections(.machines, model: m)
        #expect(sections.map(\.title) == ["studio"])
        #expect(sections.first?.rows.map(\.id) == ["w1"])
        #expect(sections.first?.footer == nil, "not offline while its first connection is under way")
        // Discovery settled without a route: the library draws the rows unreachable, and Home says so.
        client.tree = Self.tree(reachable: false)
        client.settled = true
        m.refreshAll()
        #expect(HomeModel.sections(.machines, model: m).first?.footer == L10n.t("common.offline", "studio"))
    }

    /// The live state replaces the kept one in place: the same sections and rows, in the same order.
    @Test func liveDataReplacesTheKeptRowsInPlace() {
        let (m, client) = start()
        let kept = HomeModel.sections(.machines, model: m)
        client.catalogs = ["m1": Self.catalog(stale: false)]
        client.machineList = [MachineInfo(id: "m1", label: "studio", reachable: true)]
        client.settled = true
        m.refreshAll()
        let live = HomeModel.sections(.machines, model: m)
        #expect(live == kept)
        #expect(m.catalog.catalog("m1")?.stale == false)
    }

    /// A kept `done` terminal on screen is not marked seen before the machine is live: `terminal.seen` is not
    /// available on a held catalog, neither before a route nor with a route while the first snapshot is on its way.
    @Test func aKeptDoneTerminalIsNotMarkedSeenBeforeTheMachineIsLive() {
        let (m, client) = start()
        func toSend() -> [String] {
            let tab = m.catalog.catalog("m1")!.tabs[0]
            let scope = m.seenScope("m1", tab, alone: nil)
            let capable = m.availability(SeenMarks.kind, machineId: "m1", runtimeId: "r1").isEnabled
            return SeenMarks.toSend(panes: scope.panes, alone: nil, looking: true, capable: capable, sent: [])
        }
        #expect(toSend().isEmpty, "no route yet")
        client.machineList = [MachineInfo(id: "m1", label: "studio", reachable: true)]
        m.refreshAll()
        #expect(toSend().isEmpty, "a route, the kept catalog still in place")
        client.catalogs = ["m1": Self.catalog(stale: false)]
        m.refreshAll()
        #expect(toSend() == ["x1"], "live: looked at, so marked")
    }
}
