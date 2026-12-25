import AppState
import Foundation
import Testing
@testable import PhoneState

/// Unplaced terminals on Home (iPhone, and Home in the iPad's sidebar): the Mac sidebar's grouping and order, from
/// the same derived list (`CatalogStore`): a machine's own in each runtime's Unplaced group at the end of its
/// section, a workspace's under it; live ones only, a sub-agent right after the terminal that started it. A row's
/// menu offers what its runtime allows.
@MainActor @Suite struct UnplacedTests {
    static let caps = ["terminal.unplace", "tab.create:existing", "pane.split:existing", "terminal.end"]

    func model(capabilities: [String] = caps) -> AppModel {
        let c = CatalogSnapshot(
            machineId: "m1", runtimes: [RuntimeInfo(id: "r1", backend: "herdr-core", sessionName: "main", capabilities: capabilities)],
            workspaces: [WorkspaceInfo(id: "w1", runtimeId: "r1", label: "meadow"), WorkspaceInfo(id: "w2", runtimeId: "r1", label: "carousel")],
            terminals: [TerminalInfo(id: "t1", runtimeId: "r1", label: "alpha"),
                        TerminalInfo(id: "t2", runtimeId: "r1", label: "gamma"),
                        TerminalInfo(id: "t5", runtimeId: "r1", label: "delta", live: false),
                        TerminalInfo(id: "t3", runtimeId: "r1", label: "beta", workspaceId: "w1"),
                        // Sorts before its parent by name; listed right after it.
                        TerminalInfo(id: "t4", runtimeId: "r1", label: "aaa-sub", parentTerminalId: "t1")])
        let tree = SidebarTree(machines: [SidebarRow(id: "m", kind: .machine, title: "machine-a", machineId: "m1", children: [
            SidebarRow(id: "w1", kind: .workspace, title: "meadow", machineId: "m1", runtimeId: "r1", workspaceId: "w1"),
            SidebarRow(id: "w2", kind: .workspace, title: "carousel", machineId: "m1", runtimeId: "r1", workspaceId: "w2"),
        ])])
        let m = AppModel(storage: MemoryStorage())
        m.attach(StaticClient(catalogs: ["m1": c], tree: tree, machines: [MachineInfo(id: "m1", label: "machine-a", reachable: true)]))
        m.flushNow()
        return m
    }

    @Test func theMachinesOwnAreItsSectionsLastGroupLiveOnly() throws {
        let m = model()
        let s = try #require(HomeModel.sections(.machines, model: m).first)
        let group = try #require(s.rows.last)
        #expect(group.id == SidebarItem.unplacedId(s.id))
        #expect(group.title == L10n.t("sidebar.unplaced") && group.expandsInPlace)
        #expect(group.children.map(\.id) == ["terminal:m1:t1", "terminal:m1:t4", "terminal:m1:t2"], "t5 has finished: not listed")
        #expect(group.children[0].kind == .terminal(machineId: "m1", terminalId: "t1"))
        #expect(!group.children[0].expandsInPlace)
    }

    /// A terminal whose label names a workspace: that workspace's row opens a list, itself first (its own line kept),
    /// its Unplaced group last; a workspace without any stays a row that opens its panes.
    @Test func aWorkspacesOwnAreUnderIt() throws {
        let m = model()
        let rows = try #require(HomeModel.sections(.machines, model: m).first).rows
        let w1 = try #require(rows.first { $0.id == "w1" })
        #expect(w1.kind == .group)
        #expect(w1.children.map(\.id) == ["w1#self", SidebarItem.unplacedId("w1")])
        #expect(w1.children[1].children.map(\.id) == ["terminal:m1:t3"])
        #expect(w1.subtitle == w1.children[0].subtitle)
        #expect(rows.first { $0.id == "w2" }?.kind == .workspace(WorkspaceRef(machineId: "m1", workspaceId: "w2")))
    }

    /// A runtime that cannot unplace lists none (the derived list's rule).
    @Test func noneWhereTheRuntimeCannotUnplace() throws {
        let m = model(capabilities: [])
        let rows = try #require(HomeModel.sections(.machines, model: m).first).rows
        #expect(rows.map(\.id) == ["w1", "w2"])
    }

    @Test func theMenus() throws {
        let m = model()
        let group = try #require(HomeModel.sections(.machines, model: m).first?.rows.last)
        #expect(HomeActions.menu(for: group, sidebar: nil, agentPane: nil) == .empty)
        #expect(HomeActions.menu(for: group.children[0], sidebar: nil, agentPane: nil) == .terminal(machineId: "m1", terminalId: "t1"))
        #expect(HomeActions.terminalItems == [.openInNewTab, .openBeside, .openBelow, .end])
        // What each item says now: a live one of a workspace goes into a new tab there; the others are offered (enabled
        // or greyed by what the window shows).
        #expect(m.canOpenInNewTab(terminalId: "t3", machineId: "m1") == .enabled)
        #expect(!m.canOpenInNewTab(terminalId: "t1", machineId: "m1").isHidden)
        #expect(!m.canPlace(terminalId: "t1", machineId: "m1").isHidden)
        #expect(m.canEndTerminal("m1", "t1") == .enabled)
        #expect(m.canOpenInNewTab(terminalId: "t5", machineId: "m1") == .hidden, "a finished one is not placed")
        #expect(m.canEndTerminal("m1", "t5") == .hidden)
    }

    /// A live row's tap peeks it; a finished one has nothing to peek.
    @Test func aLiveRowPeeks() {
        let m = model()
        #expect(m.canPeek(terminalId: "t1", machineId: "m1"))
        #expect(!m.canPeek(terminalId: "t5", machineId: "m1"))
        m.showPeek(terminalId: "t1", machineId: "m1")
        #expect(m.peekedTerminal?.id == "t1")
        m.closePeek()
        #expect(m.peek == nil)
    }
}
