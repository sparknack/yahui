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

    static func flat(_ filter: SidebarFilter, search: SidebarSearch? = nil, tree: SidebarTree = tree, collapsed: Set<String> = [],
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

    /// A search's lines: the hits (the client's, `SidebarSearch`) and the lines that lead to them; collapsed rows
    /// opened for it; no hit: one line saying so.
    @Test func searchKeepsHitsAndTheLinesThatLeadToThem() {
        let items = Self.flat(.all, search: SidebarSearch(rows: ["workspace:r1-wt1"]), collapsed: ["machine:A", "workspace:r1"])
        #expect(Self.ids(items) == ["section:machines", "machine:A", "workspace:r1", "workspace:r1-wt1"])
        #expect(Self.ids(Self.flat(.all, search: SidebarSearch(rows: ["agent:t2"]))) == ["section:agents", "agent:t2"])
        let empty = Self.flat(.all, search: SidebarSearch())
        #expect(empty.map(\.kind) == [.noResults])
        // A machine that is a hit: its header, not its workspaces.
        #expect(Self.ids(Self.flat(.all, search: SidebarSearch(rows: ["machine:B"]))) == ["section:machines", "machine:B"])
    }

    /// With text in the field the list is from everything, whatever the filter: a workspace that Needs You,
    /// Projects, a group or Recent does not list is found. Before: the search narrowed the filter's own lines.
    @Test func searchListsFromEverythingWhateverTheFilter() {
        let h1 = SidebarSearch(rows: ["workspace:h1"])
        let expected = ["section:machines", "machine:A", "machine:A/home/rt-a", "workspace:h1"]
        for f in [SidebarFilter.needsYou, .projects, .group("group:A/g1"), .recent, .machines] {
            #expect(Self.ids(Self.flat(f, search: h1)) == expected, "\(f.key)")
        }
        // A hit inside a workspace (a tab, a pane, an agent) keeps that workspace's line.
        let tab = SearchHit(kind: .tab, segments: [SearchSegment(role: .tab, text: "logs")],
                            target: SearchTarget(machineId: "B", workspaceId: "b1", tabId: "t"), rows: ["workspace:b1"])
        #expect(Self.ids(Self.flat(.needsYou, search: SidebarSearch(hits: [tab]))) ==
                ["section:projects", "project:alpha", "project:alpha/machine:B", "workspace:b1"])
    }

    @Test func searchKeepsTheRuntimesRowAndUnplacedGroupAboveAHit() {
        let rts = [RuntimeInfo(id: "rt-a", backend: "herdr", sessionName: "default", epoch: "e", live: true, capabilities: []),
                   RuntimeInfo(id: "rt-b", backend: "herdr-core", sessionName: "default", epoch: "e", live: true, capabilities: [])]
        var t = Self.tree
        t.machines[0].children.append(T.ws("core1", "A", rt: "rt-b"))
        let headed = Self.flat(.machines, search: SidebarSearch(rows: ["workspace:core1"]), tree: t, runtimes: ["A": rts])
        #expect(Self.ids(headed) == ["section:machines", "machine:A#rt-b", "workspace:core1"])
        let l1 = Self.flat(.machines, search: SidebarSearch(rows: ["workspace:l1"]), tree: t, runtimes: ["A": rts])
        #expect(Self.ids(l1) == ["section:machines", "machine:A#rt-a", "workspace:l1"], "not the next runtime's row")
        // A machine that is a hit keeps each of its runtimes' headers.
        let machine = Self.flat(.machines, search: SidebarSearch(rows: ["machine:A"]), tree: t, runtimes: ["A": rts])
        #expect(Self.ids(machine) == ["section:machines", "machine:A#rt-a", "machine:A#rt-b"])

        let loose: [String: [String?: [TerminalInfo]]] = ["A": [nil: [TerminalInfo(id: "x9", runtimeId: "rt-a", label: "watcher")]]]
        let found = Self.flat(.machines, search: SidebarSearch(terminals: ["A/x9"]), unplaced: loose)
        #expect(Self.ids(found) == ["section:machines", "machine:A", "machine:A#unplaced", "terminal:A:x9"], "a closed Unplaced group opens")
    }

    /// Recent: All's sections, places and order with only the visited workspaces (one on another
    /// machine, B, included) and the rows that lead to them; no Agents section.
    @Test func recentIsAllWithOnlyTheVisitedWorkspaces() {
        let ref = { (w: String, m: String) in WorkspaceRef(machineId: m, workspaceId: w) }
        let visited: Set<WorkspaceRef> = [ref("b1", "B"), ref("l1", "A"), ref("r1-wt2", "A"), ref("gone", "A")]
        let flat = { (search: SidebarSearch?, collapsed: Set<String>) in
            SidebarItems.flatten(Self.tree, filter: .recent, search: search, collapsed: collapsed, expandedUnplaced: [],
                                 runtimes: { _ in [] }, unplaced: { _ in [:] }, recent: visited)
        }
        let items = flat(nil, [])
        #expect(Self.ids(items) == ["section:projects", "project:alpha", "project:alpha/machine:B", "workspace:b1",
                                    "section:machines", "machine:A", "workspace:r1", "workspace:r1-wt2", "workspace:l1"])
        // The same depths, chevrons and order as under All.
        let all = Dictionary(uniqueKeysWithValues: Self.flat(.all).map { ($0.id, $0) })
        for i in items {
            #expect(i.depth == all[i.id]?.depth && i.section == all[i.id]?.section, "\(i.id) as under All")
        }
        let allOrder = Self.ids(Self.flat(.all))
        #expect(Self.ids(items) == allOrder.filter(Set(Self.ids(items)).contains), "All's order")
        #expect(!items.contains { $0.section == .agents }, "no Agents section")
        // A collapsed row works as under All.
        #expect(!Self.ids(flat(nil, ["workspace:r1"])).contains("workspace:r1-wt2"))

        // A machine's own Unplaced terminals are no workspace; a visited workspace's are kept.
        let loose: [String: [String?: [TerminalInfo]]] = ["A": [nil: [TerminalInfo(id: "x9", runtimeId: "rt-a", label: "w")],
                                                                "l1": [TerminalInfo(id: "x8", runtimeId: "rt-a", label: "v")]]]
        let withLoose = SidebarItems.flatten(Self.tree, filter: .recent, search: nil, collapsed: [], expandedUnplaced: [],
                                             runtimes: { _ in [] }, unplaced: { loose[$0] ?? [:] }, recent: visited)
        #expect(Self.ids(withLoose).contains("workspace:l1#unplaced") && !Self.ids(withLoose).contains("machine:A#unplaced"))

        // Nothing visited: the empty line of a filtered list.
        let none = Self.flat(.recent)
        #expect(Self.ids(none) == ["empty:recent"] && none[0].kind == .noMembers)
        #expect(SidebarFilter.recent.resolved(in: SidebarTree()) == .recent)
    }

    @Test func filterKeys() {
        for f in [SidebarFilter.all, .recent, .needsYou, .projects, .machines, .group("group:A/g1")] {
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
