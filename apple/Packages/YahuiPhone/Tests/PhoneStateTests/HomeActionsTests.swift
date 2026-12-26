import AppState
import Foundation
import Testing
@testable import PhoneState

/// Home rows' long-press menus and left swipes: which a row offers, from the sources' capabilities.
@MainActor @Suite struct HomeActionsTests {
    let ref = WorkspaceRef(machineId: "m1", workspaceId: "w1")

    private func row(_ id: String, _ kind: HomeRow.Kind) -> HomeRow {
        HomeRow(id: id, kind: kind, title: id, icon: "folder", attention: false, disabled: false, children: [])
    }

    @Test func aWorkspaceRowHasTheWorkspaceMenu() {
        #expect(HomeActions.menu(for: row("m1/w1", .workspace(ref)), sidebar: nil, agentPane: nil) == .workspace(ref))
        // Its own line under its worktrees stands for the same sidebar row.
        let own = row("m1/w1#self", .workspace(ref))
        #expect(HomeActions.sidebarRowId(own) == "m1/w1")
        #expect(HomeActions.menu(for: own, sidebar: nil, agentPane: nil) == .workspace(ref))
    }

    /// A workspace with linked worktrees opens in place, but its menu is still the workspace's.
    @Test func aGroupRowFollowsItsSidebarRow() {
        let group = row("m1/w1", .group)
        let ws = SidebarRow(id: "m1/w1", kind: .workspace, title: "w1", machineId: "m1", workspaceId: "w1")
        #expect(HomeActions.menu(for: group, sidebar: ws, agentPane: nil) == .workspace(ref))
        let project = SidebarRow(id: "p", kind: .project, title: "p")
        #expect(HomeActions.menu(for: row("p", .group), sidebar: project, agentPane: nil) == .newWorkspace(machineId: nil))
        let machine = SidebarRow(id: "p/m1", kind: .machine, title: "machine-a", machineId: "m1")
        #expect(HomeActions.menu(for: row("p/m1", .group), sidebar: machine, agentPane: nil) == .newWorkspace(machineId: "m1"))
        #expect(HomeActions.menu(for: row("gone", .group), sidebar: nil, agentPane: nil) == .empty)
    }

    @Test func aNeedsYouRowHasItsAgentsPane() {
        let needs = row("needs/agent-1", .workspace(ref))
        #expect(HomeActions.sidebarRowId(needs) == "agent-1")
        #expect(HomeActions.menu(for: needs, sidebar: nil, agentPane: "p1") == .agent(rowId: "agent-1", machineId: "m1", paneId: "p1"))
        // Its pane gone: nothing to act on.
        #expect(HomeActions.menu(for: needs, sidebar: nil, agentPane: nil) == .empty)
    }

    /// More lists what runs now, in the menu's order; a hidden or disabled command is left out.
    @Test func moreListsTheCommandsThatRunNow() {
        let more = HomeActions.more { c in
            switch c {
            case .removeWorktree: .hidden
            case .moveWorkspaceUp: .disabled("Already first")
            default: .enabled
            }
        }
        #expect(more == [.newTab, .newWorkspace, .renameWorkspace, .moveWorkspaceDown, .newWorktree, .openWorktree, .copyPath])
        #expect(!HomeActions.moreCommands.contains(.closeWorkspace))
    }

    /// On iPhone a left swipe holds the destructive actions alone: Close Workspace…, and on a linked
    /// worktree Remove Worktree… beside it; each only while it runs now (the menu says why not).
    @Test func onlyWorkspaceRowsSwipe() {
        let ws = HomeRowMenu.workspace(ref)
        #expect(HomeActions.swipes(ws, close: .enabled, remove: .hidden, sidebar: false) == [.close], "a workspace: Close, no More")
        #expect(HomeActions.swipes(ws, close: .enabled, remove: .enabled, sidebar: false) == [.close, .remove],
                "a linked worktree: Remove beside Close")
        #expect(HomeActions.swipes(ws, close: .disabled("Offline"), remove: .disabled("Offline"), sidebar: false) == [],
                "its machine offline: nothing to swipe")
        #expect(HomeActions.swipes(ws, close: .hidden, remove: .enabled, sidebar: false) == [.remove])
        // The iPad's sidebar: Close, then More; More lists Remove Worktree….
        #expect(HomeActions.swipes(ws, close: .enabled, remove: .enabled, sidebar: true) == [.close, .more])
        #expect(HomeActions.swipes(ws, close: .disabled("Busy"), remove: .hidden, sidebar: true) == [.more])
        #expect(HomeActions.swipes(ws, close: .hidden, remove: .hidden, sidebar: true) == [.more])
        for other in [HomeRowMenu.newWorkspace(machineId: "m1"), .agent(rowId: "a", machineId: "m1", paneId: "p"), .empty] {
            for sidebar in [false, true] {
                #expect(HomeActions.swipes(other, close: .enabled, remove: .enabled, sidebar: sidebar) == [], "\(other)")
            }
        }
    }

    /// New Workspace… ("+") in the navigation bar of the iPhone's All list only: Recent lists only some workspaces,
    /// Needs you agents, Groups a group's members.
    @Test func newWorkspaceIsOnAllOnly() {
        #expect(HomeTab.allCases.filter { HomeActions.offersNewWorkspace(on: $0) } == [.all])
    }

    // MARK: - A workspace made from Home opens

    private let alpha = WorkspaceRef(machineId: "m1", workspaceId: "w1")
    private let made = WorkspaceRef(machineId: "m1", workspaceId: "w9")

    private func model(_ c: ManagingClient) -> AppModel {
        let m = AppModel(storage: MemoryStorage())
        m.attach(c)
        m.flushNow()
        return m
    }

    /// New Workspace's result is opened: the window asks for it (`openRequest`), the iPhone's stack ends
    /// with it, and it stays there while the catalog does not list it yet (its new panes show).
    @Test func aWorkspaceMadeFromHomeIsOpened() async {
        let c = ManagingClient()
        let m = model(c)
        #expect(m.window.openRequest == nil)
        m.openNewWorkspace(machineId: "m1")
        m.dialogs.newWorkspace?.editFolder("~/scratch")
        await m.submitNewWorkspace()
        #expect(m.dialogs.newWorkspace == nil, "done: the sheet closed")
        #expect(m.window.openRequest?.workspace == made)
        let nav = PhoneNavigation(storage: MemoryStorage())
        nav.followWindow(made, sidebarTab: .all)
        #expect(nav.path(for: .all) == [.workspace(made)])
        #expect(m.catalog.catalog("m1")?.workspace("w9") == nil, "not in the catalog yet")
        let known = HomeModel.knownWorkspaces(model: m, open: [made, WorkspaceRef(machineId: "m1", workspaceId: "gone")])
        #expect(known == [alpha, WorkspaceRef(machineId: "m1", workspaceId: "w2"), made])
        nav.prune(knownWorkspaces: known, knownRows: [], current: true)
        #expect(nav.path(for: .all) == [.workspace(made)], "the screen stays")
    }

    /// A selection that moves for another reason (the shown workspace closed) opens nothing: the
    /// iPhone stays on the list the close was asked from.
    @Test func aSelectionMovedByACloseOpensNothing() {
        let c = ManagingClient()
        let m = model(c)
        m.select(workspace: alpha)
        c.snapshot.workspaces.removeAll { $0.id == "w1" }
        c.snapshot.revision = "2"
        m.refreshAll()
        #expect(m.window.selectedWorkspace != alpha, "the selection fell back")
        #expect(m.window.openRequest == nil)
    }

    /// A machine's New Workspace…: disabled with the reason while it is offline, absent where no
    /// runtime creates workspaces.
    @Test func aMachinesNewWorkspaceFollowsTheMachine() {
        let c = ManagingClient()
        let m = model(c)
        #expect(m.canNewWorkspace(on: "m1") == .enabled)
        #expect(m.canNewWorkspace(on: "m2") == .hidden, "a machine with no catalog")
        c.reachable = false
        m.refreshAll()
        #expect(m.canNewWorkspace(on: "m1").reason != nil, "offline: shown disabled")
        c.snapshot.runtimes[0].capabilities = []
        c.snapshot.revision = "3"
        m.refreshAll()
        #expect(m.canNewWorkspace(on: "m1") == .hidden)
    }
}

/// One machine whose runtime creates and closes workspaces; `workspace.create` answers the ids it made
/// (`w9`), which the catalog does not list yet.
private final class ManagingClient: ClientAPI, @unchecked Sendable {
    var snapshot = CatalogSnapshot(
        machineId: "m1", runtimes: [RuntimeInfo(id: "r1", backend: "herdr", capabilities: ["workspace.create", "workspace.close"])],
        workspaces: [WorkspaceInfo(id: "w1", runtimeId: "r1", label: "alpha", order: 0, tabIds: ["t1"]),
                     WorkspaceInfo(id: "w2", runtimeId: "r1", label: "beta", order: 1, tabIds: ["t2"])],
        tabs: [TabInfo(id: "t1", workspaceId: "w1", runtimeId: "r1", label: "1", paneIds: ["p1"]),
               TabInfo(id: "t2", workspaceId: "w2", runtimeId: "r1", label: "1", paneIds: ["p2"])],
        panes: [PaneInfo(id: "p1", runtimeId: "r1", workspaceId: "w1", tabId: "t1", content: .terminal("x1")),
                PaneInfo(id: "p2", runtimeId: "r1", workspaceId: "w2", tabId: "t2", content: .terminal("x2"))],
        terminals: [TerminalInfo(id: "x1", runtimeId: "r1", paneIds: ["p1"]), TerminalInfo(id: "x2", runtimeId: "r1", paneIds: ["p2"])],
        home: "/Users/example")
    var reachable = true

    func signals() -> AsyncStream<ClientSignal> { AsyncStream { _ in } }
    func hubs() -> [HubInfo] { [HubInfo(index: 0, gatewayId: "g1", connected: true)] }
    func machines() -> [MachineInfo] { [MachineInfo(id: "m1", label: "machine-a", reachable: reachable)] }
    func discoverySettled() -> Bool { true }
    func catalog(machineId: String) -> CatalogSnapshot? { machineId == "m1" ? snapshot : nil }
    func watchCatalog(machineId: String) {}
    func unwatchCatalog(machineId: String) {}
    func sidebar(preferences: SidebarPreferences) -> SidebarTree { SidebarTree() }
    func submit(machineId: String, kind: String, inputJSON: String, runtimeId: String?, timeoutMs: UInt32) async throws -> SubmitOutcome {
        SubmitOutcome(commandId: "c", status: .accepted,
                      resultJSON: kind == "workspace.create" ? #"{"workspace_id":"w9","tab_id":"t9","pane_id":"p9","terminal_id":"x9"}"# : nil)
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
