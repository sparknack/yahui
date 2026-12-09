import Foundation
import Testing
@testable import AppState

/// The sidebar's filters (All, Needs You, Projects, Machines, a Workspace Group) and its search,
/// over constructed trees (docs/01-overview/01.08 › Mac sidebar; the iPad uses the same list).
@Suite("Sidebar filters and search")
struct SidebarFilterTests {
    typealias T = SidebarItemsTests

    /// The lines test tree with two groups kept on A: Release (a1 on A, b1 on B, one closed,
    /// two unavailable) and Empty.
    static let tree: SidebarTree = {
        var t = T.tree
        t.groups = [
            SidebarGroupRow(id: "group:A/g1", groupId: "g1", storeMachineId: "A", name: "Release",
                            members: [T.ws("l1", "A"), T.ws("b1", "B")],
                            closed: [WorkspaceRef(machineId: "A", workspaceId: "gone")], unavailable: 2),
            SidebarGroupRow(id: "group:A/g2", groupId: "g2", storeMachineId: "A", name: "Empty"),
        ]
        t.groupHome = "A"
        return t
    }()

    static func flat(_ filter: SidebarFilter, search: String = "", tree: SidebarTree = tree, collapsed: Set<String> = [],
                     needsYou: [NeedsYouSection] = [], runtimes: [String: [RuntimeInfo]] = [:],
                     unplaced: [String: [String?: [TerminalInfo]]] = [:]) -> [SidebarItem] {
        SidebarItems.flatten(tree, filter: filter, search: search, collapsed: collapsed, expandedUnplaced: [],
                             runtimes: { runtimes[$0] ?? [] }, unplaced: { unplaced[$0] ?? [:] }, needsYou: needsYou)
    }

    static func ids(_ items: [SidebarItem]) -> [String] { items.map(\.id) }

    @Test func allIsTodaysSidebar() {
        let old = SidebarItems.flatten(Self.tree, collapsed: ["workspace:r1"], expandedUnplaced: [], runtimes: { _ in [] }, unplaced: { _ in [:] })
        #expect(Self.flat(.all, collapsed: ["workspace:r1"]) == old)
        #expect(!Self.flat(.all).contains { $0.section == .group || $0.section == .needsYou }, "groups are not lines of All")
    }

    @Test func projectsAndMachinesAreTheirSectionAlone() {
        let projects = Self.flat(.projects)
        #expect(Self.ids(projects) == ["section:projects", "project:alpha", "project:alpha/machine:A", "workspace:a1", "workspace:a1-wt",
                                       "project:alpha/machine:B", "workspace:b1"])
        var none = Self.tree
        none.sharedProjects = []
        #expect(Self.ids(Self.flat(.projects, tree: none)) == ["section:projects", "empty:projects"], "the empty Projects filter says so")

        let machines = Self.flat(.machines)
        #expect(machines.first?.id == "section:machines" && machines.allSatisfy { $0.section == .machines })
        #expect(Self.ids(machines) == Self.ids(Self.flat(.all).filter { $0.section == .machines }))
    }

    /// Projects not grouped across machines: a saved Projects filter is All (and Projects again once
    /// the setting is back on).
    @Test func projectsIsAllWhileProjectsAreNotGrouped() {
        #expect(SidebarFilter.projects.resolved(in: Self.tree, projects: false) == .all)
        #expect(SidebarFilter.projects.resolved(in: Self.tree, projects: true) == .projects)
        #expect(SidebarFilter.machines.resolved(in: Self.tree, projects: false) == .machines)
        #expect(SidebarFilter.group("group:A/g1").resolved(in: Self.tree, projects: false) == .group("group:A/g1"))
    }

    @Test func needsYouIsAHeaderPerProjectAndALinePerAgent() {
        let entry = { (agent: String, ws: String) in
            NeedsYouEntry(id: "needs/agent:\(agent)", agentRowId: "agent:\(agent)", workspace: WorkspaceRef(machineId: "A", workspaceId: ws),
                          tabId: "tab", paneId: "pane", title: "Fix tests · review", subtitle: "Claude needs you", agentKind: "claude")
        }
        let sections = [NeedsYouSection(id: "needs/workspace:r1", title: "r1", entries: [entry("t1", "r1")]),
                        NeedsYouSection(id: "needs/workspace:l1", title: "l1", entries: [entry("t2", "l1")])]
        let items = Self.flat(.needsYou, needsYou: sections)
        #expect(Self.ids(items) == ["needs/workspace:r1", "needs/agent:t1", "needs/workspace:l1", "needs/agent:t2"])
        #expect(items.map(\.kind) == [.needsYouHeader, .needsYou, .needsYouHeader, .needsYou])
        #expect(items[0].text == "r1" && items[1].needs == sections[0].entries[0])
        #expect(items[1].row?.id == "agent:t1" && items[1].row?.children.isEmpty == true, "the agent's row, for selection and its caption")
        #expect(SidebarItems.selectable(items).map(\.id) == ["needs/agent:t1", "needs/agent:t2"], "the keyboard steps through the agents")
        #expect(Self.ids(Self.flat(.needsYou)) == ["empty:needsYou"])
    }

    @Test func aGroupIsItsMembersFlatWithTheirMachine() {
        let items = Self.flat(.group("group:A/g1"))
        #expect(Self.ids(items) == ["workspace:l1", "workspace:b1", "unavailable:group:A/g1"])
        #expect(items.prefix(2).allSatisfy { $0.kind == .row && $0.depth == 0 && $0.expanded == nil && $0.section == .group })
        #expect(items.prefix(2).map(\.text) == ["A", "B"], "line 2: the member's machine")
        #expect(items[2].kind == .groupUnavailable && items[2].count == 2)
        #expect(Self.ids(Self.flat(.group("group:A/g2"))) == ["empty:group:A/g2"])
    }

    @Test func aGroupThatIsGoneIsAll() {
        #expect(Self.flat(.group("group:A/deleted")) == Self.flat(.all))
        #expect(SidebarFilter.group("group:A/deleted").resolved(in: Self.tree) == .all)
        #expect(SidebarFilter.group("group:A/g1").resolved(in: Self.tree) == .group("group:A/g1"))
        #expect(SidebarFilter.needsYou.resolved(in: SidebarTree()) == .needsYou)
    }

    @Test func searchKeepsMatchesAndTheLinesThatLeadToThem() {
        let items = Self.flat(.all, search: "WT1", collapsed: ["machine:A", "workspace:r1"])
        #expect(Self.ids(items) == ["section:machines", "machine:A", "workspace:r1", "workspace:r1-wt1"],
                "case ignored; collapsed rows opened for the search")
        let agents = Self.flat(.all, search: "l1 /")
        #expect(Self.ids(agents) == ["section:agents", "agent:t2"], "a subtitle matches")
        let empty = Self.flat(.all, search: "nothing like it")
        #expect(empty.map(\.kind) == [.noResults])
    }

    @Test func searchUnderEachFilter() {
        #expect(Self.ids(Self.flat(.projects, search: "b1")) == ["section:projects", "project:alpha", "project:alpha/machine:B", "workspace:b1"])
        #expect(Self.ids(Self.flat(.machines, search: "h1")) == ["section:machines", "machine:A", "machine:A/home", "workspace:h1"])
        #expect(Self.ids(Self.flat(.group("group:A/g1"), search: "b")) == ["workspace:b1"], "a member by its title or machine")
        #expect(Self.ids(Self.flat(.group("group:A/g1"), search: "  ")) == Self.ids(Self.flat(.group("group:A/g1"))), "blank is no search")
        let sections = [NeedsYouSection(id: "needs/p", title: "p", entries: [
            NeedsYouEntry(id: "needs/agent:t1", agentRowId: "agent:t1", workspace: WorkspaceRef(machineId: "A", workspaceId: "r1"),
                          tabId: "t", paneId: "p", title: "build · 2", subtitle: "Codex needs you"),
            NeedsYouEntry(id: "needs/agent:t2", agentRowId: "agent:t2", workspace: WorkspaceRef(machineId: "A", workspaceId: "l1"),
                          tabId: "t", paneId: "p", title: "review", subtitle: "Claude needs you"),
        ])]
        #expect(Self.ids(Self.flat(.needsYou, search: "codex", needsYou: sections)) == ["needs/p", "needs/agent:t1"])
    }

    @Test func searchKeepsTheRuntimeHeaderAndUnplacedGroupAboveAMatch() {
        let rts = [RuntimeInfo(id: "rt-a", backend: "herdr", sessionName: "default", epoch: "e", live: true, capabilities: []),
                   RuntimeInfo(id: "rt-b", backend: "herdr-core", sessionName: "default", epoch: "e", live: true, capabilities: [])]
        var t = Self.tree
        t.machines[0].children.append(T.ws("core1", "A", rt: "rt-b"))
        let headed = Self.flat(.machines, search: "core1", tree: t, runtimes: ["A": rts])
        #expect(Self.ids(headed) == ["section:machines", "machine:A", "header:machine:A#rt-b", "workspace:core1"])
        let l1 = Self.flat(.machines, search: "l1", tree: t, runtimes: ["A": rts])
        #expect(Self.ids(l1) == ["section:machines", "machine:A", "header:machine:A#rt-a", "workspace:l1"], "not the next runtime's header")

        let loose: [String: [String?: [TerminalInfo]]] = ["A": [nil: [TerminalInfo(id: "x9", runtimeId: "rt-a", label: "watcher")]]]
        let found = Self.flat(.machines, search: "watch", unplaced: loose)
        #expect(Self.ids(found) == ["section:machines", "machine:A", "machine:A#unplaced", "terminal:A:x9"], "a closed Unplaced group opens")
    }

    @Test func filterKeys() {
        for f in [SidebarFilter.all, .needsYou, .projects, .machines, .group("group:A/g1")] {
            #expect(SidebarFilter(key: f.key) == f)
            let data = try! JSONEncoder().encode(f)
            #expect(try! JSONDecoder().decode(SidebarFilter.self, from: data) == f)
        }
        #expect(SidebarFilter(key: "something else") == .all)
    }
}

/// The filter is per window and saved with it; a saved group that is gone shows All.
@Suite("Sidebar filter per window") @MainActor
struct SidebarFilterWindowTests {
    @Test func savedPerWindow() {
        let storage = MemoryStorage()
        let a = WindowState(id: "a", storage: storage)
        #expect(a.sidebarFilter == .all)
        a.setSidebarFilter(.group("group:A/g1"))
        #expect(WindowState(id: "a", storage: storage).sidebarFilter == .group("group:A/g1"))
        #expect(WindowState(id: "b", storage: storage).sidebarFilter == .all, "another window keeps its own")
    }

    /// Lets the bridge task pass the signals sent so far on, then applies them.
    func settle(_ m: AppModel, until: () -> Bool) async {
        for _ in 0..<200 {
            await Task.yield()
            m.flushNow()
            if until() { return }
            try? await Task.sleep(for: .milliseconds(2))
        }
    }

    @Test func aGroupThatGoesShowsAllAndComesBack() async {
        let c = Fixture.client()
        c.tree.groups = [SidebarGroupRow(id: "group:m1/g1", groupId: "g1", storeMachineId: "m1", name: "Release",
                                         members: [Fixture.tree.machines[0].children[1]])]
        let m = AppModel(storage: MemoryStorage())
        m.attach(c)
        m.flushNow()
        m.window.setSidebarFilter(.group("group:m1/g1"))
        #expect(m.sidebarFilter == .group("group:m1/g1"))
        #expect(m.sidebarItems(filter: m.sidebarFilter, search: "").map(\.id) == ["n-w2"])

        // The store's snapshot without it (deleted on another device).
        let groups = c.tree.groups
        c.tree.groups = []
        c.send(.groups)
        await settle(m) { m.sidebarFilter == .all }
        #expect(m.sidebarFilter == .all)
        #expect(m.sidebarItems(filter: m.window.sidebarFilter, search: "") == m.sidebarItems)
        #expect(m.window.sidebarFilter == .group("group:m1/g1"), "the saved filter is kept")

        // A store that comes back (a cold start before its snapshot) shows the group again.
        c.tree.groups = groups
        c.send(.groups)
        await settle(m) { m.sidebarFilter == .group("group:m1/g1") }
        #expect(m.sidebarFilter == .group("group:m1/g1"))
    }

    @Test func changingTheFilterKeepsTheSelection() {
        let m = AppModel(storage: MemoryStorage())
        m.attach(Fixture.client())
        m.flushNow()
        let ref = WorkspaceRef(machineId: "m1", workspaceId: "w2")
        m.window.select(row: m.sidebar.tree.row("n-w2"), workspace: ref)
        m.window.setSidebarFilter(.projects)
        #expect(m.window.selectedWorkspace == ref && m.window.selectedRowId == "n-w2")
    }
}
