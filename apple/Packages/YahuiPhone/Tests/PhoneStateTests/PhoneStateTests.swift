import AppState
import Foundation
import Testing
@testable import PhoneState

// The iPhone shell's own logic: the navigation stack and its restoration, Home's sections.

@MainActor @Suite struct NavigationTests {
    @Test func pathAndModesPersist() {
        let storage = MemoryStorage()
        let nav = PhoneNavigation(storage: storage)
        nav.open(.group(rowId: "n-p", title: "yahui"))
        nav.openWorkspace(WorkspaceRef(machineId: "m1", workspaceId: "w1"))
        nav.setMode(.terminal, machineId: "m1", paneId: "p2")
        let again = PhoneNavigation(storage: storage)
        #expect(again.path == nav.path)
        #expect(again.workspace == WorkspaceRef(machineId: "m1", workspaceId: "w1"))
        #expect(again.mode(machineId: "m1", paneId: "p2") == .terminal)
        #expect(again.mode(machineId: "m1", paneId: "p1") == nil)
    }

    /// The kept modes are the model's choices: one made on the chat page (Open Terminal) is kept,
    /// and one dropped because an agent was started in the pane is gone after a relaunch too.
    @Test func modesFollowTheModelsChoices() {
        let storage = MemoryStorage()
        let nav = PhoneNavigation(storage: storage)
        nav.setMode(.terminal, machineId: "m1", paneId: "p1")
        let chats = ChatStore(storage: MemoryStorage())
        chats.setMode(.terminal, machineId: "m1", paneId: "p2")
        nav.followModes(chats.modes)
        #expect(PhoneNavigation(storage: storage).mode(machineId: "m1", paneId: "p2") == .terminal)
        #expect(PhoneNavigation(storage: storage).mode(machineId: "m1", paneId: "p1") == nil, "only the model's choices")
        chats.clearMode(machineId: "m1", paneId: "p2")
        nav.followModes(chats.modes)
        #expect(PhoneNavigation(storage: storage).mode(machineId: "m1", paneId: "p2") == nil, "the launch shows its chat again")
    }

    /// Home's groups open in place, and stay open across launches.
    @Test func homeGroupsRememberTheirExpansion() {
        let storage = MemoryStorage()
        let nav = PhoneNavigation(storage: storage)
        nav.setExpanded("project:alpha", true)
        nav.setExpanded("project:alpha/machine:B", true)
        nav.setExpanded("project:alpha/machine:B", false)
        let again = PhoneNavigation(storage: storage)
        #expect(again.isExpanded("project:alpha"))
        #expect(!again.isExpanded("project:alpha/machine:B"))
        // The popups close together.
        again.paneMenuOpen = true
        #expect(again.popupOpen)
        again.closePopups()
        #expect(!again.popupOpen)
    }

    @Test func pruneCutsAtTheFirstGoneScreenOnlyWhenCurrent() {
        let nav = PhoneNavigation(storage: MemoryStorage())
        let w = WorkspaceRef(machineId: "m1", workspaceId: "w1")
        nav.path = [.group(rowId: "g", title: "x"), .workspace(w)]
        nav.prune(knownWorkspaces: [], knownRows: ["g"], current: false)
        #expect(nav.path.count == 2)
        nav.prune(knownWorkspaces: [], knownRows: ["g"], current: true)
        #expect(nav.path == [.group(rowId: "g", title: "x")])
        nav.prune(knownWorkspaces: [], knownRows: [], current: true)
        #expect(nav.path.isEmpty)
    }

    /// Home's tabs: each keeps its own stack; the tab shown and every stack come back
    /// with the app; Forget All empties them all; a gone workspace leaves every stack.
    @Test func tabsKeepTheirOwnStacks() {
        let storage = MemoryStorage()
        let nav = PhoneNavigation(storage: storage)
        #expect(nav.tab == .all, "All first")
        let a = WorkspaceRef(machineId: "m1", workspaceId: "w1"), b = WorkspaceRef(machineId: "m2", workspaceId: "w2")
        nav.tab = .recent
        nav.openWorkspace(a)
        nav.tab = .needsYou
        #expect(nav.path.isEmpty && nav.workspace == nil, "another tab, its own stack")
        nav.openWorkspace(b)
        let again = PhoneNavigation(storage: storage)
        #expect(again.tab == .needsYou && again.workspace == b)
        #expect(again.path(for: .recent) == [.workspace(a)])
        again.prune(knownWorkspaces: [b], knownRows: [], current: true)
        #expect(again.path(for: .recent).isEmpty && again.path == [.workspace(b)])
        again.popToHome()
        #expect(HomeTab.allCases.allSatisfy { again.path(for: $0).isEmpty })
        #expect(PhoneNavigation(storage: storage).path.isEmpty)
    }

    /// Offline (or Network debug on), the pane screen showed Home's status slot under its composer too,
    /// though its tab capsule (and the debug bar under it) already said so: the slot is Home's lists' only.
    @Test func homeStatusSlotIsNotOverAPaneScreen() {
        let nav = PhoneNavigation(storage: MemoryStorage())
        #expect(nav.showsHomeStatus, "Home's list")
        nav.open(.group(rowId: "p1", title: "Project"))
        #expect(nav.showsHomeStatus, "a group of workspaces is a list too")
        nav.openWorkspace(WorkspaceRef(machineId: "m", workspaceId: "w"))
        #expect(!nav.showsHomeStatus, "a workspace's panes")
        nav.tab = .recent
        #expect(nav.showsHomeStatus, "another tab's list")
        nav.tab = .all
        nav.path.removeLast()
        #expect(nav.showsHomeStatus, "back from the panes")
    }

    @Test func openingClosesOverlays() {
        let nav = PhoneNavigation(storage: MemoryStorage())
        nav.tabListOpen = true
        nav.paneSwitcherOpen = true
        nav.openWorkspace(WorkspaceRef(machineId: "m", workspaceId: "w"))
        #expect(!nav.tabListOpen && !nav.paneSwitcherOpen)
    }
}

// MARK: - Home

final class StaticClient: ClientAPI, @unchecked Sendable {
    let catalogs: [String: CatalogSnapshot]
    let tree: SidebarTree
    /// A test may change it, then flush the model.
    var machineList: [MachineInfo]
    init(catalogs: [String: CatalogSnapshot], tree: SidebarTree, machines: [MachineInfo]) {
        self.catalogs = catalogs; self.tree = tree; self.machineList = machines
    }
    /// What `search` answers, and each query asked.
    var searchHits: [SearchHit] = []
    var searches: [String] = []
    func search(_ query: String, preferences: SidebarPreferences, own: [WorkspaceRef: Date], limit: Int?) -> [SearchHit] {
        searches.append(query)
        return searchHits
    }
    func signals() -> AsyncStream<ClientSignal> { AsyncStream { _ in } }
    func hubs() -> [HubInfo] { [HubInfo(index: 0, gatewayId: "g1", connected: true)] }
    func machines() -> [MachineInfo] { machineList }
    func discoverySettled() -> Bool { true }
    func catalog(machineId: String) -> CatalogSnapshot? { catalogs[machineId] }
    /// The machines' part of the Recent projection (the workspaces other devices showed).
    var shownElsewhere: Set<WorkspaceRef> = []
    func recentWorkspaces(own: [WorkspaceRef: Date], now: Date) -> Set<WorkspaceRef> {
        shownElsewhere.union(own.filter { now.timeIntervalSince($0.value) < 24 * 60 * 60 }.keys)
    }
    func watchCatalog(machineId: String) {}
    func unwatchCatalog(machineId: String) {}
    /// The projection's machine order (rule 4): the saved machines first, the others after them in their order.
    func sidebar(preferences: SidebarPreferences) -> SidebarTree {
        var t = tree
        let rank = { (r: SidebarRow) in preferences.machineOrder.firstIndex(of: r.machineId ?? "") ?? Int.max }
        t.machines = t.machines.enumerated().sorted { (rank($0.element), $0.offset) < (rank($1.element), $1.offset) }.map(\.element)
        return t
    }
    func submit(machineId: String, kind: String, inputJSON: String, runtimeId: String?, timeoutMs: UInt32) async throws -> SubmitOutcome {
        SubmitOutcome(commandId: "c", status: .accepted)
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

@MainActor @Suite struct HomeTests {
    func model() -> AppModel {
        let rt = RuntimeInfo(id: "r1", backend: "herdr")
        let c = CatalogSnapshot(
            machineId: "m1", runtimes: [rt],
            workspaces: [WorkspaceInfo(id: "w1", runtimeId: "r1", label: "yahui", tabIds: ["t1", "t2"]),
                         WorkspaceInfo(id: "w2", runtimeId: "r1", label: "anchor", tabIds: ["t3"], isLinkedWorktree: true),
                         WorkspaceInfo(id: "w3", runtimeId: "r1", label: "meadow", tabIds: ["t4"])],
            tabs: [TabInfo(id: "t1", workspaceId: "w1", runtimeId: "r1", label: "chat", paneIds: ["p1"]),
                   TabInfo(id: "t2", workspaceId: "w1", runtimeId: "r1", label: "notes", paneIds: ["p2"]),
                   TabInfo(id: "t3", workspaceId: "w2", runtimeId: "r1", label: "work", paneIds: ["p3"]),
                   TabInfo(id: "t4", workspaceId: "w3", runtimeId: "r1", label: "codex", paneIds: ["p4"])],
            panes: [PaneInfo(id: "p1", runtimeId: "r1", workspaceId: "w1", tabId: "t1", content: .terminal("x1")),
                    PaneInfo(id: "p2", runtimeId: "r1", workspaceId: "w1", tabId: "t2", content: .terminal("x2")),
                    PaneInfo(id: "p3", runtimeId: "r1", workspaceId: "w2", tabId: "t3", content: .terminal("x3")),
                    PaneInfo(id: "p4", runtimeId: "r1", workspaceId: "w3", tabId: "t4", content: .terminal("x4"))],
            terminals: [TerminalInfo(id: "x1", runtimeId: "r1", agentKind: "claude", status: "working", paneIds: ["p1"]),
                        TerminalInfo(id: "x2", runtimeId: "r1", paneIds: ["p2"]),
                        TerminalInfo(id: "x3", runtimeId: "r1", agentKind: "pi", status: "blocked", paneIds: ["p3"]),
                        TerminalInfo(id: "x4", runtimeId: "r1", agentKind: "codex", status: "idle", paneIds: ["p4"])])
        let tree = SidebarTree(
            machines: [SidebarRow(id: "m", kind: .machine, title: "mbp-studio", machineId: "m1", children: [
                SidebarRow(id: "w1", kind: .workspace, title: "yahui", machineId: "m1", runtimeId: "r1", workspaceId: "w1", children: [
                    SidebarRow(id: "w2", kind: .workspace, title: "anchor", machineId: "m1", runtimeId: "r1", workspaceId: "w2",
                               linkedWorktree: true, attentionCount: 1)
                ]),
                SidebarRow(id: "w3", kind: .workspace, title: "meadow", machineId: "m1", runtimeId: "r1", workspaceId: "w3")
            ])],
            agents: [SidebarRow(id: "a3", kind: .agent, title: "pi", subtitle: "anchor", machineId: "m1", runtimeId: "r1", terminalId: "x3",
                                status: SidebarRowStatus(state: "blocked", attention: true, terminalId: "x3"))],
            agentGroups: [SidebarAgentGroupRow(kind: .active, agents: ["a3"])])
        let m = AppModel(storage: MemoryStorage())
        m.attach(StaticClient(catalogs: ["m1": c], tree: tree, machines: [MachineInfo(id: "m1", label: "mbp-studio", reachable: true)]))
        m.flushNow()
        return m
    }

    @Test func needsYouAndAllHaveTheirOwnTabs() {
        let m = model()
        let needs = HomeModel.sections(.needsYou, model: m)
        #expect(needs.map(\.title) == ["Active"], "the agent in its group")
        #expect(needs[0].rows.map(\.title) == ["pi"])
        #expect(needs[0].rows[0].subtitle == "anchor" && needs[0].rows[0].waits == "Needs you")
        #expect(needs[0].rows[0].kind == .workspace(WorkspaceRef(machineId: "m1", workspaceId: "w2")))
        #expect(HomeModel.sections(.all, model: m).map(\.title) == ["mbp-studio"], "no project on several machines: the machine")
        #expect(HomeModel.projects(model: m).isEmpty)
        #expect(HomeModel.sections(.recent, model: m).isEmpty, "nothing shown yet")
    }

    // Needs you's groups, words, fold and focus: HomeNeedsYouTests.

    /// A chevron only on a row that opens in place: a repository with its worktrees, a
    /// project on several machines and its machines; never a workspace or a Needs-you row (they open panes).
    @Test func onlyRowsThatOpenInPlaceHaveAChevron() {
        let m = model()
        let rows = HomeModel.machines(model: m)[0].rows
        #expect(rows.map(\.expandsInPlace) == [true, false], "yahui with its worktree opens in place; meadow opens its panes")
        #expect(rows[0].children.allSatisfy { !$0.expandsInPlace })
        #expect(HomeModel.needsYou(model: m).flatMap(\.rows).allSatisfy { !$0.expandsInPlace })
    }

    @Test func groupsAndWorkspaces() {
        let rows = HomeModel.machines(model: model())[0].rows
        #expect(rows.map(\.title) == ["yahui", "meadow"])
        // A workspace with a linked worktree opens a list: itself, then the worktree.
        #expect(rows[0].kind == .group)
        #expect(rows[0].subtitle == "2 workspaces", "the agents are the coins")
        #expect(rows[0].attention)
        #expect(rows[0].children.map(\.title) == ["yahui", "anchor"])
        #expect(rows[0].children[1].icon == "branch")
        #expect(rows[0].children[0].subtitle == "2 tabs")
        #expect(rows[1].subtitle == nil, "one tab, its agent a coin: a one-line row")
        // The group stands for its worktree's blocked agent; the repository's own line (its worktree
        // beside it) shows its own agents only, the worktree's line its own.
        #expect(!rows[0].children[0].attention, "yahui itself has nothing asking")
        #expect(rows[0].children[1].attention)
    }

    /// Project icons on the phone: every row that stands for a project carries its
    /// remote (a repository with worktrees, its own row under it, a single workspace), never a linked
    /// worktree (the worktree glyph); Needs-you rows show their agent's mark.
    @Test func projectRowsCarryTheirRemoteAndAgentRowsTheirAgent() {
        let m = model()
        var c = m.catalog.catalog("m1")!
        for i in c.workspaces.indices { c.workspaces[i].remoteURL = "git@github.com:acme/\(c.workspaces[i].label).git" }
        let tree = m.sidebar.tree
        let model2 = AppModel(storage: MemoryStorage())
        model2.attach(StaticClient(catalogs: ["m1": c], tree: tree, machines: [MachineInfo(id: "m1", label: "mbp-studio", reachable: true)]))
        model2.flushNow()
        let rows = HomeModel.machines(model: model2)[0].rows
        #expect(rows[0].remoteURL == "git@github.com:acme/yahui.git")
        #expect(rows[0].children[0].remoteURL == "git@github.com:acme/yahui.git", "the repository's own row under it")
        #expect(rows[0].children[1].icon == "branch" && rows[0].children[1].remoteURL == nil, "a worktree keeps its glyph")
        #expect(rows[1].remoteURL == "git@github.com:acme/meadow.git")
        let needs = HomeModel.needsYou(model: model2)[0].rows[0]
        #expect(needs.icon == "coin" && needs.agentKind == "pi")
    }

    /// A project on several machines (the Mac sidebar's Projects section):
    /// project → machine → its workspaces; its workspaces are nowhere else.
    @Test func projectsOnSeveralMachines() {
        let m = model()
        let c2 = CatalogSnapshot(
            machineId: "m2", runtimes: [RuntimeInfo(id: "r2", backend: "herdr")],
            workspaces: [WorkspaceInfo(id: "v1", runtimeId: "r2", label: "shared", tabIds: ["u1"])],
            tabs: [TabInfo(id: "u1", workspaceId: "v1", runtimeId: "r2", label: "main", paneIds: ["q1"])],
            panes: [PaneInfo(id: "q1", runtimeId: "r2", workspaceId: "v1", tabId: "u1", content: .terminal("y1"))],
            terminals: [TerminalInfo(id: "y1", runtimeId: "r2", agentKind: "codex", status: "working", paneIds: ["q1"])])
        let tree = SidebarTree(
            sharedProjects: [SidebarRow(id: "project:shared", kind: .project, title: "shared", children: [
                SidebarRow(id: "project:shared/m1", kind: .machine, title: "mbp-studio", machineId: "m1", children: [
                    SidebarRow(id: "w1", kind: .workspace, title: "shared", machineId: "m1", runtimeId: "r1", workspaceId: "w1", children: [
                        SidebarRow(id: "w2", kind: .workspace, title: "anchor", machineId: "m1", runtimeId: "r1", workspaceId: "w2",
                                   linkedWorktree: true)])]),
                SidebarRow(id: "project:shared/m2", kind: .machine, title: "box", machineId: "m2", children: [
                    SidebarRow(id: "v1", kind: .workspace, title: "shared", machineId: "m2", runtimeId: "r2", workspaceId: "v1")])])],
            machines: [SidebarRow(id: "m", kind: .machine, title: "mbp-studio", machineId: "m1", children: [
                SidebarRow(id: "w3", kind: .workspace, title: "meadow", machineId: "m1", runtimeId: "r1", workspaceId: "w3")]),
                       SidebarRow(id: "mm2", kind: .machine, title: "box", machineId: "m2", children: [])])
        let model2 = AppModel(storage: MemoryStorage())
        model2.attach(StaticClient(catalogs: ["m1": m.catalog.catalog("m1")!, "m2": c2], tree: tree,
                                   machines: [MachineInfo(id: "m1", label: "mbp-studio", reachable: true),
                                              MachineInfo(id: "m2", label: "box", reachable: true)]))
        model2.flushNow()
        let s = HomeModel.sections(model: model2)
        #expect(s.map(\.title) == ["Projects", "mbp-studio"], "box has nothing outside the project: no empty section")
        let p = s[0].rows[0]
        #expect(p.title == "shared" && p.kind == .group && p.subtitle == "2 machines")
        #expect(p.children.map(\.title) == ["mbp-studio", "box"])
        #expect(p.children[0].children.map(\.title) == ["shared"])
        #expect(p.children[0].children[0].children.map(\.title) == ["shared", "anchor"], "the repository, then its worktree")
        #expect(p.children[1].children[0].kind == .workspace(WorkspaceRef(machineId: "m2", workspaceId: "v1")))
        #expect(p.children.allSatisfy { if case .header = $0.kind { $0.subtitle == nil } else { false } }, "a machine under a project is a header line")
        #expect(HomeModel.find("project:shared/m2", in: s)?.children.count == 1, "a nested group opens")
        // All: the Projects section holds the project, the machines' sections the rest; both open in place.
        #expect(HomeModel.projects(model: model2).map(\.title) == ["Projects"])
        #expect(HomeModel.machines(model: model2).map(\.title) == ["mbp-studio"])
        #expect(HomeModel.sections(.all, model: model2) == s)
        #expect(p.expandsInPlace && !p.children.contains(where: \.expandsInPlace), "the project opens in place; its machines are headers, not rows that open")
    }

    /// The Mac sidebar's rule: a running machine with no workspace keeps its section (empty, with its
    /// New Workspace) while other machines' workspaces are in Projects; a machine whose workspaces are
    /// all in Projects shows none.
    @Test func anEmptyMachineKeepsItsSectionBesideProjects() {
        func ws(_ id: String, _ title: String, _ machine: String) -> SidebarRow {
            SidebarRow(id: id, kind: .workspace, title: title, machineId: machine, runtimeId: "r", workspaceId: id)
        }
        let tree = SidebarTree(
            sharedProjects: [SidebarRow(id: "project:shared", kind: .project, title: "shared", children: [
                SidebarRow(id: "project:shared/m2", kind: .machine, title: "b", machineId: "m2", children: [ws("v1", "shared", "m2")]),
                SidebarRow(id: "project:shared/m3", kind: .machine, title: "c", machineId: "m3", children: [ws("u1", "shared", "m3")])])],
            machines: [SidebarRow(id: "machine:m1", kind: .machine, title: "a", machineId: "m1"),
                       SidebarRow(id: "machine:m2", kind: .machine, title: "b", machineId: "m2"),
                       SidebarRow(id: "machine:m3", kind: .machine, title: "c", machineId: "m3", children: [ws("u2", "meadow", "m3")])])
        let m = AppModel(storage: MemoryStorage())
        m.attach(StaticClient(catalogs: [:], tree: tree, machines: [MachineInfo(id: "m1", label: "a", reachable: true),
                                                                    MachineInfo(id: "m2", label: "b", reachable: true),
                                                                    MachineInfo(id: "m3", label: "c", reachable: true)]))
        m.flushNow()
        let s = HomeModel.machines(model: m)
        #expect(s.map(\.title) == ["a", "c"], "b's only workspace is in Projects")
        #expect(s.first?.rows.isEmpty == true && s.first?.machineId == "m1" && s.first?.footer == nil)
    }

    /// Settings › Machines reorders Home's machines: the list in Home's order, a
    /// drag there saved in the client's machine order (this device's settings), Home following it.
    @Test func machineOrderFromSettingsReordersHomesMachines() {
        let storage = MemoryStorage()
        let infos = [MachineInfo(id: "m1", label: "a", reachable: true), MachineInfo(id: "m2", label: "b", reachable: true),
                     MachineInfo(id: "m3", label: "c", reachable: true)]
        let tree = SidebarTree(machines: infos.map { SidebarRow(id: "machine:\($0.id)", kind: .machine, title: $0.label, machineId: $0.id) })
        let m = AppModel(storage: storage)
        m.attach(StaticClient(catalogs: [:], tree: tree, machines: infos))
        m.flushNow()
        func shown() -> [String] { MachineOrder.sorted(m.connection.machines, as: m.sidebar.tree.machines.compactMap(\.machineId)).map(\.label) }
        #expect(shown() == ["a", "b", "c"] && HomeModel.machines(model: m).map(\.title) == ["a", "b", "c"])
        // c dragged to the top: List's onMove gives the row and the offset it is dropped at.
        let ids = MachineOrder.sorted(m.connection.machines, as: m.sidebar.tree.machines.compactMap(\.machineId)).map(\.id)
        let c = MachineOrder.move(ids, from: [2], to: 0)
        #expect(c?.id == "m3" && c?.before == "m1")
        m.sidebar.moveMachine(c!.id, before: c!.before)
        #expect(shown() == ["c", "a", "b"] && HomeModel.machines(model: m).map(\.title) == ["c", "a", "b"])
        #expect(SidebarStore(storage: storage).preferences.machineOrder == ["m3", "m1", "m2"], "kept with this device's settings")
        // a dragged to the end.
        let a = MachineOrder.move(["m3", "m1", "m2"], from: [1], to: 3)
        #expect(a?.id == "m1" && a?.before == nil)
        m.sidebar.moveMachine(a!.id, before: a!.before)
        #expect(HomeModel.machines(model: m).map(\.title) == ["c", "b", "a"])
    }

    /// The list Settings shows: the projection's order, then machines it has no place for yet, in their own
    /// order; a drop where the row was moves nothing.
    @Test func machineOrderMerge() {
        let infos = ["m1", "m2", "m3", "m4"].map { MachineInfo(id: $0, label: $0, reachable: true) }
        #expect(MachineOrder.sorted(infos, as: ["m3", "m1"]).map(\.id) == ["m3", "m1", "m2", "m4"])
        #expect(MachineOrder.sorted(infos, as: ["m9", "m2"]).map(\.id) == ["m2", "m1", "m3", "m4"], "an order naming a gone machine")
        #expect(MachineOrder.sorted(infos, as: []).map(\.id) == ["m1", "m2", "m3", "m4"])
        #expect(MachineOrder.move(["a", "b", "c"], from: [1], to: 1) == nil && MachineOrder.move(["a", "b", "c"], from: [1], to: 2) == nil)
        #expect(MachineOrder.move(["a", "b", "c"], from: [0], to: 2).map { [$0.id, $0.before ?? "-"] } == ["a", "c"])
        #expect(MachineOrder.move(["a", "b", "c"], from: [2], to: 1).map { [$0.id, $0.before ?? "-"] } == ["c", "b"])
    }
}

// MARK: - Machine names

@MainActor @Suite struct MachineNameTests {
    /// Home names a machine as every screen does (its `name`: Herdr's, else Yahui's label): the
    /// machine's section and its offline footer, a group member's line 2, a Recent Workspaces
    /// entry; once the machine left the list, and after a relaunch, the name this device showed last;
    /// a machine never named here: "Unknown machine", never its id.
    @Test func homeSectionsGroupsAndRecentsNameMachinesAlike() {
        let storage = MemoryStorage()
        let w1 = SidebarRow(id: "ws:w1", kind: .workspace, title: "yahui", machineId: "m1", runtimeId: "r1", workspaceId: "w1")
        let tree = SidebarTree(
            machines: [SidebarRow(id: "machine:m1", kind: .machine, title: "Build box", machineId: "m1", reachable: false, children: [w1])],
            groups: [SidebarGroupRow(id: "group:m1/g1", groupId: "g1", storeMachineId: "m1", name: "Release", members: [w1])])
        let c1 = CatalogSnapshot(machineId: "m1", runtimes: [RuntimeInfo(id: "r1", backend: "herdr")],
                                 workspaces: [WorkspaceInfo(id: "w1", runtimeId: "r1", label: "yahui", tabIds: ["t1"])],
                                 tabs: [TabInfo(id: "t1", workspaceId: "w1", runtimeId: "r1", label: "main", paneIds: ["p1"])],
                                 panes: [PaneInfo(id: "p1", runtimeId: "r1", workspaceId: "w1", tabId: "t1", content: .terminal("x1"))],
                                 terminals: [TerminalInfo(id: "x1", runtimeId: "r1", paneIds: ["p1"])])
        let client = StaticClient(catalogs: ["m1": c1], tree: tree,
                                  machines: [MachineInfo(id: "m1", label: "me@build", reachable: false, herdrName: "Build box")])
        let m = AppModel(storage: storage)
        m.sidebar.groupsOffered = true
        m.attach(client)
        m.flushNow()
        let yahui = WorkspaceRef(machineId: "m1", workspaceId: "w1")
        let section = HomeModel.machines(model: m)
        #expect(section.map(\.title) == ["Build box"])
        #expect(section.first?.footer == nil)
        #expect(section.first?.state == "Offline", "the header says it")
        #expect(HomeModel.sections(.groups, model: m, group: "group:m1/g1").first?.rows.map(\.subtitle) == ["Build box"])
        #expect(RecentWorkspaces.entry(yahui, model: m).machine == "Build box")
        // The machine leaves the list (removed, or no hub lists it any more): the name shown last.
        client.machineList = []
        m.refreshAll()
        #expect(m.connection.machines.isEmpty)
        #expect(RecentWorkspaces.entry(yahui, model: m).machine == "Build box")
        // A relaunch with no hub reachable: no machine listed yet, the name is kept on the device.
        let relaunched = AppModel(storage: storage)
        #expect(RecentWorkspaces.entry(yahui, model: relaunched).machine == "Build box")
        #expect(RecentWorkspaces.entry(WorkspaceRef(machineId: "m9", workspaceId: "w9"), model: relaunched).machine == "Unknown machine")
    }
}

// MARK: - Groups tab

@MainActor @Suite struct GroupsTabTests {
    /// Two machines, a group kept on m1 with a member on each and one on a machine not in the list,
    /// and an offline group kept on m2. `offered`: Workspace Groups are offered (`SidebarStore.groupsOffered`, off
    /// by default in the product; on for the tests of the group behaviour).
    func model(groups: Bool = true, offered: Bool = true) -> AppModel {
        let w1 = SidebarRow(id: "ws:w1", kind: .workspace, title: "yahui", machineId: "m1", runtimeId: "r1", workspaceId: "w1")
        let v1 = SidebarRow(id: "ws:v1", kind: .workspace, title: "carousel", machineId: "m2", runtimeId: "r2", workspaceId: "v1")
        let tree = SidebarTree(
            machines: [SidebarRow(id: "machine:m1", kind: .machine, title: "studio", machineId: "m1", children: [w1]),
                       SidebarRow(id: "machine:m2", kind: .machine, title: "build-box", machineId: "m2", children: [v1])],
            groups: groups ? [
                SidebarGroupRow(id: "group:m1/g1", groupId: "g1", storeMachineId: "m1", name: "Release", members: [w1, v1], unavailable: 2),
                SidebarGroupRow(id: "group:m2/g2", groupId: "g2", storeMachineId: "m2", name: "Lab", editable: false, offline: true, members: [v1]),
            ] : [])
        let rt1 = RuntimeInfo(id: "r1", backend: "herdr"), rt2 = RuntimeInfo(id: "r2", backend: "herdr")
        let c1 = CatalogSnapshot(machineId: "m1", runtimes: [rt1],
                                 workspaces: [WorkspaceInfo(id: "w1", runtimeId: "r1", label: "yahui", tabIds: ["t1"])],
                                 tabs: [TabInfo(id: "t1", workspaceId: "w1", runtimeId: "r1", label: "main", paneIds: ["p1"])],
                                 panes: [PaneInfo(id: "p1", runtimeId: "r1", workspaceId: "w1", tabId: "t1", content: .terminal("x1"))],
                                 terminals: [TerminalInfo(id: "x1", runtimeId: "r1", agentKind: "claude", status: "working", paneIds: ["p1"])])
        let c2 = CatalogSnapshot(machineId: "m2", runtimes: [rt2],
                                 workspaces: [WorkspaceInfo(id: "v1", runtimeId: "r2", label: "carousel", tabIds: ["u1"])],
                                 tabs: [TabInfo(id: "u1", workspaceId: "v1", runtimeId: "r2", label: "main", paneIds: ["q1"])],
                                 panes: [PaneInfo(id: "q1", runtimeId: "r2", workspaceId: "v1", tabId: "u1", content: .terminal("y1"))],
                                 terminals: [TerminalInfo(id: "y1", runtimeId: "r2", paneIds: ["q1"])])
        let m = AppModel(storage: MemoryStorage())
        m.sidebar.groupsOffered = offered
        m.attach(StaticClient(catalogs: ["m1": c1, "m2": c2], tree: tree,
                              machines: [MachineInfo(id: "m1", label: "studio", reachable: true),
                                         MachineInfo(id: "m2", label: "build-box", reachable: true)]))
        m.flushNow()
        return m
    }

    /// Workspace Groups are not offered by default: with a projection that has groups, a default model keeps none (no
    /// Groups tab, no group chip, no group list); switched on, it keeps them.
    @Test func groupsAreNotOfferedByDefault() {
        #expect(!GroupEditing.offered)
        #expect(!AppModel(storage: MemoryStorage()).sidebar.groupsOffered)
        let off = model(offered: false)
        #expect(off.sidebar.tree.groups.isEmpty && off.sidebar.shape.groups.isEmpty)
        #expect(off.sidebar.tree.machines.map(\.title) == ["studio", "build-box"], "the machines stay")
        let ids = off.sidebar.shape.groups.map(\.id)
        let nav = PhoneNavigation(storage: MemoryStorage())
        #expect(nav.barTabs(groups: ids) == [.all, .recent, .needsYou] && PhoneNavigation.chips(groups: ids) == [.all, .recent, .needsYou])
        #expect(HomeModel.sections(.groups, model: off, group: "group:m1/g1").isEmpty)
        let on = model()
        #expect(on.sidebar.tree.groups.map(\.name) == ["Release", "Lab"])
        #expect(nav.barTabs(groups: on.sidebar.shape.groups.map(\.id)) == [.all, .recent, .needsYou, .groups])
    }

    /// Home's lists: All, Recent, Needs you, and Groups, which is in the bar only with a group (or while it is the
    /// tab shown, until the catalogs say there is none).
    @Test func tabOnlyWithGroups() {
        #expect(HomeTab.allCases == [.all, .recent, .needsYou, .groups], "no search or settings tab")
        let nav = PhoneNavigation(storage: MemoryStorage())
        #expect(nav.showsGroupsTab(groups: ["group:m1/g1"]))
        #expect(!nav.showsGroupsTab(groups: []))
        nav.tab = .groups
        #expect(nav.showsGroupsTab(groups: []), "the shown tab stays until followGroups moves it")
    }

    /// A saved tab of an earlier build that is no tab any more (Projects, Machines) reads as All; the earlier
    /// Needs you tab's choice of list is ignored; the rest of the saved state stays.
    @Test func savedProjectsOrMachinesTabReadsAsAll() {
        for old in ["projects", "machines"] {
            let storage = MemoryStorage()
            let saved = #"{"tab":"\#(old)","paths":{"\#(old)":[]},"modes":{"m1/p1":"terminal"},"expanded":["project:alpha"],"needs":"recent"}"#
            storage.set(Data(saved.utf8), forKey: PhoneNavigation.key)
            let nav = PhoneNavigation(storage: storage)
            #expect(nav.tab == .all, "\(old)")
            #expect(nav.path.isEmpty && nav.mode(machineId: "m1", paneId: "p1") == .terminal && nav.isExpanded("project:alpha"), "\(old)")
        }
    }

    /// A saved Groups tab with no group left falls back to Needs you, only once the catalogs are current
    /// (at launch the projection is empty before the cache and the stores answer).
    @Test func savedGroupsTabFallsBackToNeedsYou() {
        let storage = MemoryStorage()
        let nav = PhoneNavigation(storage: storage)
        nav.chooseGroup("group:m1/g1")
        let again = PhoneNavigation(storage: storage)
        #expect(again.tab == .groups && again.group == "group:m1/g1", "the tab and the group come back with the app")
        again.followGroups([], current: false)
        #expect(again.tab == .groups, "not current: no decision yet")
        again.followGroups(["group:m1/g1"], current: true)
        #expect(again.tab == .groups)
        again.followGroups([], current: true)
        #expect(again.tab == .all && !again.showsGroupsTab(groups: []))
        #expect(PhoneNavigation(storage: storage).tab == .all)
        #expect(PhoneNavigation(storage: storage).group == "group:m1/g1", "the choice is kept for when the group comes back")
    }

    /// A saved tab that is no tab (an earlier build's search or settings tab) reads as All; the rest of the saved
    /// state (modes, open groups, the chosen group) stays.
    @Test func savedTabThatIsNoTabFallsBackToAll() {
        let storage = MemoryStorage()
        let saved = #"{"tab":"settings","paths":{"search":[],"machines":[]},"modes":{"m1/p1":"terminal"},"expanded":["project:alpha"],"group":"group:m1/g1"}"#
        storage.set(Data(saved.utf8), forKey: PhoneNavigation.key)
        let nav = PhoneNavigation(storage: storage)
        #expect(nav.tab == .all)
        #expect(nav.mode(machineId: "m1", paneId: "p1") == .terminal)
        #expect(nav.isExpanded("project:alpha") && nav.group == "group:m1/g1")
    }

    /// The first tap on Groups and a tap on it when shown put the column up; another tap takes it
    /// down; another tab takes it down; picking takes it down and shows the group's list on top.
    @Test func tapsOpenAndCloseTheColumn() {
        let nav = PhoneNavigation(storage: MemoryStorage())
        nav.tapTab(.groups)
        #expect(nav.tab == .groups && nav.groupPickerOpen, "first tap")
        nav.tapTab(.groups)
        #expect(!nav.groupPickerOpen, "tapped again while up")
        nav.tapTab(.groups)
        #expect(nav.groupPickerOpen, "tapped while shown")
        nav.tapTab(.recent)
        #expect(nav.tab == .recent && !nav.groupPickerOpen)
        nav.tapTab(.groups)
        nav.openWorkspace(WorkspaceRef(machineId: "m1", workspaceId: "w1"))
        nav.tapTab(.groups)
        nav.chooseGroup("group:m2/g2")
        #expect(nav.tab == .groups && !nav.groupPickerOpen && nav.group == "group:m2/g2")
        #expect(nav.path.isEmpty, "the group's list, not the workspace opened before")
        // No group left: the column goes too.
        nav.groupPickerOpen = true
        nav.followGroups([], current: false)
        #expect(!nav.groupPickerOpen)
    }

    /// One section: the group's name, its members as workspace rows with their machine as line 2,
    /// how many cannot be reached under them.
    @Test func groupSection() {
        let m = model()
        let s = HomeModel.sections(.groups, model: m, group: "group:m1/g1")
        #expect(s.map(\.title) == ["Release"])
        #expect(s[0].rows.map(\.title) == ["yahui", "carousel"])
        #expect(s[0].rows.map(\.subtitle) == ["studio", "build-box"])
        #expect(s[0].rows[1].kind == .workspace(WorkspaceRef(machineId: "m2", workspaceId: "v1")))
        #expect(s[0].rows.allSatisfy { !$0.expandsInPlace }, "a member opens its panes")
        #expect(s[0].footer == "2 workspaces not reachable")
        let lab = HomeModel.sections(.groups, model: m, group: "group:m2/g2")
        #expect(lab.map(\.title) == ["Lab"] && lab[0].rows.map(\.title) == ["carousel"] && lab[0].footer == nil)
    }

    /// A saved group that is gone shows the first group; with none chosen, the first too; with no
    /// group at all, nothing.
    @Test func savedGroupGone() {
        let m = model()
        #expect(HomeModel.chosenGroup(model: m, group: "group:m9/gone")?.id == "group:m1/g1")
        #expect(HomeModel.chosenGroup(model: m, group: nil)?.id == "group:m1/g1")
        #expect(HomeModel.sections(.groups, model: m, group: "group:m9/gone").map(\.title) == ["Release"])
        #expect(HomeModel.sections(.groups, model: model(groups: false), group: "group:m1/g1").isEmpty)
    }
}
