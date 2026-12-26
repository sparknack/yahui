import AppState
import Foundation
import Testing
@testable import PhoneState

/// A machine's header in the touch lists is the Mac sidebar's: under a project each machine is a header line with its
/// workspaces right after it, and every machine header folds its rows by the Mac's own fold store (closed: no rows, the
/// sum of its agents on it; open: its rows, nothing on it). A row opened in place shows nothing of its children's.
@MainActor @Suite struct HomeFoldTests {
    static func mark(_ t: String, _ state: String) -> SidebarRowAgent { SidebarRowAgent(terminalId: t, kind: "claude", state: state, title: t) }

    static func ws(_ id: String, _ m: String, _ marks: [SidebarRowAgent] = [], attention: Int = 0) -> SidebarRow {
        SidebarRow(id: id, kind: .workspace, title: id, machineId: m, runtimeId: "r-\(m)", workspaceId: id, attentionCount: attention,
                   ownAttentionCount: attention, marks: marks, ownMarks: marks)
    }

    /// A project p on machine-a (a1, its agent waiting) and machine-b (b1, a done agent); machine-a's own workspace own.
    func model() -> AppModel {
        func catalog(_ m: String, _ ws: [String]) -> CatalogSnapshot {
            CatalogSnapshot(machineId: m, runtimes: [RuntimeInfo(id: "r-\(m)", backend: "herdr")],
                            workspaces: ws.map { WorkspaceInfo(id: $0, runtimeId: "r-\(m)", label: $0) })
        }
        let x1 = Self.mark("x1", "blocked"), x2 = Self.mark("x2", "done"), x3 = Self.mark("x3", "done")
        let project = SidebarRow(id: "project:p", kind: .project, title: "p", attentionCount: 1, marks: [x1, x2], children: [
            SidebarRow(id: "project:p/m1", kind: .machine, title: "machine-a", machineId: "m1", attentionCount: 1, marks: [x1],
                       children: [Self.ws("a1", "m1", [x1], attention: 1)]),
            SidebarRow(id: "project:p/m2", kind: .machine, title: "machine-b", machineId: "m2", marks: [x2],
                       children: [Self.ws("b1", "m2", [x2])]),
        ])
        let machine = SidebarRow(id: "machine:m1", kind: .machine, title: "machine-a", machineId: "m1", marks: [x3],
                                 children: [Self.ws("own", "m1", [x3])])
        let m = AppModel(storage: MemoryStorage())
        m.attach(StaticClient(catalogs: ["m1": catalog("m1", ["a1", "own"]), "m2": catalog("m2", ["b1"])],
                              tree: SidebarTree(sharedProjects: [project], machines: [machine]),
                              machines: [MachineInfo(id: "m1", label: "machine-a", reachable: true),
                                         MachineInfo(id: "m2", label: "machine-b", reachable: true)]))
        m.flushNow()
        return m
    }

    func project(_ m: AppModel) -> HomeRow? { HomeModel.projects(model: m).first?.rows.first }

    /// The Mac sidebar's line of `id` (All) and whether its lines below are shown.
    func macOpen(_ m: AppModel, _ id: String) -> Bool? { m.sidebarItems.first { $0.id == id }?.expanded }

    @Test func aProjectsMachinesAreHeadersWithTheirWorkspacesRightAfterThem() throws {
        let m = model()
        let p = try #require(project(m))
        #expect(p.lines.map(\.id) == ["project:p/m1", "a1", "project:p/m2", "b1"])
        #expect(p.children.map(\.kind) == [.header(machineId: "m1"), .header(machineId: "m2")])
        #expect(p.children.allSatisfy { $0.subtitle == nil && $0.open }, "no \"N workspaces\"; open as the Mac's")
        #expect(HomeModel.find("b1", in: HomeModel.projects(model: m))?.kind == .workspace(WorkspaceRef(machineId: "m2", workspaceId: "b1")))
    }

    @Test func aClosedHeaderUnderAProjectListsNoRowsAndShowsTheSum() throws {
        let m = model()
        let open = try #require(project(m))
        #expect(open.lines.filter { $0.kind == .header(machineId: "m1") }.allSatisfy { $0.coins.isEmpty && !$0.attention },
                "open: nothing on the header, its rows show theirs")
        #expect(open.lines[1].coins.map(\.id) == ["x1"])
        m.sidebar.setCollapsed("project:p/m1", true)
        let p = try #require(project(m))
        #expect(p.lines.map(\.id) == ["project:p/m1", "project:p/m2", "b1"], "closed: its rows go")
        let h = p.lines[0]
        #expect(!h.open && h.coins.map(\.id) == ["x1"] && h.attention, "closed: its agents' coins")
        #expect(!h.showsAttentionDot, "the waiting coin says it")
        #expect(p.lines[1].open && p.lines[1].coins.isEmpty)
        #expect(p.attention && p.coins.map(\.id) == ["x1", "x2"], "the project stands for everything under it")
        #expect(macOpen(m, "project:p/m1") == false, "the Mac's header: the same state")
        m.sidebar.setCollapsed("project:p/m1", false)
        #expect(project(m)?.lines.map(\.id) == ["project:p/m1", "a1", "project:p/m2", "b1"])
        #expect(project(m)?.lines[0].coins.isEmpty == true)
    }

    @Test func aMachineSectionFoldsByTheMacsHeader() throws {
        let m = model()
        var s = try #require(HomeModel.machines(model: m).first)
        #expect(s.header?.id == "machine:m1" && s.header?.kind == .header(machineId: "m1"), "the Mac's header id")
        #expect(s.shownRows.map(\.id) == ["own"] && s.header?.coins.isEmpty == true)
        m.sidebar.setCollapsed("machine:m1", true)
        s = try #require(HomeModel.machines(model: m).first)
        #expect(s.shownRows.isEmpty && s.rows.map(\.id) == ["own"], "closed: none listed")
        #expect(s.header?.open == false && s.header?.coins.map(\.id) == ["x3"])
        #expect(macOpen(m, "machine:m1") == false)
        let recent = HomeModel.recent(model: m, visited: [WorkspaceRef(machineId: "m1", workspaceId: "own")])
        #expect(recent.map(\.id) == [s.id] && recent[0].shownRows.isEmpty, "Recent keeps the closed section")
    }

    @Test func aRowOpenedInPlaceShowsNoneOfItsChildrensCoins() throws {
        let p = try #require(project(model()))
        #expect(p.shown(open: false) == p)
        let open = p.shown(open: true)
        #expect(open.coins.isEmpty && !open.attention && !open.showsAttentionDot)
        let coin = AgentCoins.Item(id: "t", kind: "claude", look: .working, label: "t")
        let group = HomeRow(id: "g", kind: .group, title: "g", subtitle: nil, icon: "folder", attention: true, disabled: false,
                            children: [], coins: [coin])
        #expect(group.showsAttentionDot && group.shown(open: false).coins == [coin], "closed: the sum and the dot")
        #expect(!group.shown(open: true).showsAttentionDot && group.shown(open: true).coins.isEmpty, "open: neither")
    }
}
