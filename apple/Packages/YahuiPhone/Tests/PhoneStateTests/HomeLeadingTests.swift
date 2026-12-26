import AppState
import Foundation
import Testing
@testable import PhoneState

// What leads a Home row and a search hit's line: the Mac sidebar's rule (`SidebarLeading`), a workspace's colour
// block from its hue.

@MainActor @Suite struct HomeLeadingTests {
    /// HomeTests' fleet with hues on yahui (250) and its linked worktree anchor (35); meadow has none (an older source).
    func model() -> AppModel {
        let base = HomeTests().model()
        var tree = base.sidebar.tree
        tree.machines[0].children[0].hue = 250
        tree.machines[0].children[0].children[0].hue = 35
        let m = AppModel(storage: MemoryStorage())
        m.attach(StaticClient(catalogs: ["m1": base.catalog.catalog("m1")!], tree: tree,
                              machines: [MachineInfo(id: "m1", label: "mbp-studio", reachable: true)]))
        m.flushNow()
        return m
    }

    /// Every row that stands for a workspace carries its hue: the repository's group, its own row under it, its
    /// linked worktree; a workspace without one, an agent's row and a machine's row carry none.
    @Test func aWorkspaceRowCarriesItsHue() {
        let m = model()
        let rows = HomeModel.machines(model: m)[0].rows
        #expect(rows.map(\.title) == ["yahui", "meadow"])
        #expect(rows[0].hue == 250, "the repository's group")
        #expect(rows[0].children.map(\.hue) == [250, 35], "its own row, then its worktree's")
        #expect(rows[1].hue == nil, "no hue from the source")
        #expect(HomeModel.needsYou(model: m).flatMap(\.rows).allSatisfy { $0.hue == nil }, "an agent's row")
    }

    /// The Mac's order: the picture, else the block, else the symbol; the same answer as the Mac sidebar's row.
    @Test func aRowIsLedAsOnTheMac() {
        let m = model()
        let rows = HomeModel.machines(model: m)[0].rows
        let anchor = rows[0].children[1]
        #expect(rows[0].leading(ownIcon: true) == .ownIcon, "a picture first")
        #expect(rows[0].leading(ownIcon: false) == .block(hue: 250))
        #expect(anchor.icon == "branch" && anchor.leading(ownIcon: false) == .block(hue: 35), "a worktree has its block")
        #expect(rows[1].icon == "folder" && rows[1].leading(ownIcon: false) == .symbol, "neither: the folder")
        for r in m.sidebar.tree.machines[0].flattened where r.kind == .workspace {
            let home = HomeModel.find(r.id, in: HomeModel.machines(model: m))
            #expect(home?.leading(ownIcon: false) == SidebarLeading.of(r, ownIcon: false), "\(r.title): as the Mac's row")
        }
    }

    /// The Home row that is the home workspace: its hue, the house where it has none, it opens a list of itself then
    /// the other workspaces in the home folder (as a repository with its worktrees); alone, it opens its panes. A
    /// project on several machines takes its hue and remote from the library's row.
    @Test func theHomeRowAndAProjectCarryAWorkspacesMark() {
        let base = HomeTests().model()
        var tree = base.sidebar.tree
        let ws = { (id: String, title: String, hue: Int?) in
            SidebarRow(id: "workspace:\(id)", kind: .workspace, title: title, machineId: "m1", runtimeId: "r1", workspaceId: id, hue: hue)
        }
        var home = ws("w1", "Home", 210)
        home.id = "machine:m1/home/r1"
        home.home = true
        home.children = [ws("w3", "notes", 95)]
        tree.machines[0].children = [home]
        tree.sharedProjects = [SidebarRow(id: "project:app", kind: .project, title: "app",
                                          children: [SidebarRow(id: "project:app/machine:m1", kind: .machine, title: "mbp-studio", machineId: "m1",
                                                                children: [ws("w2", "app", 40)])],
                                          hue: 40, remoteURL: "https://github.com/example/app")]
        let m = AppModel(storage: MemoryStorage())
        m.attach(StaticClient(catalogs: ["m1": base.catalog.catalog("m1")!], tree: tree,
                              machines: [MachineInfo(id: "m1", label: "mbp-studio", reachable: true)]))
        m.flushNow()
        let row = HomeModel.machines(model: m)[0].rows[0]
        #expect((row.kind, row.title, row.icon, row.hue) == (HomeRow.Kind.group, "Home", "house", 210))
        #expect(row.leading(ownIcon: false) == .block(hue: 210))
        #expect(row.children.map(\.title) == ["Home", "notes"], "itself first, then the others; no ~")
        #expect(row.children[0].kind == .workspace(WorkspaceRef(machineId: "m1", workspaceId: "w1")))
        var none = row.children[0]
        none.hue = nil
        #expect(none.leading(ownIcon: false) == .symbol && none.icon == "house")
        let project = HomeModel.projects(model: m)[0].rows[0]
        #expect((project.hue, project.remoteURL) == (40, "https://github.com/example/app"))
        #expect(project.leading(ownIcon: false) == .block(hue: 40))
    }

    /// A workspace's hit is led as its home row; a tab's or an agent's has no row (its kind's symbol, its mark).
    @Test func aHitIsLedAsItsHomeRow() {
        let m = model()
        let anchor = HomeModel.leadingRow(of: HomeSearchTests.hit(.workspace, SearchTarget(machineId: "m1", workspaceId: "w2", rowId: "w2")), model: m)
        #expect(anchor?.leading(ownIcon: false) == .block(hue: 35))
        let meadow = HomeModel.leadingRow(of: HomeSearchTests.hit(.workspace, SearchTarget(machineId: "m1", workspaceId: "w3", rowId: "w3")), model: m)
        #expect(meadow?.icon == "folder" && meadow?.leading(ownIcon: false) == .symbol)
        #expect(HomeModel.leadingRow(of: HomeSearchTests.hit(.tab, SearchTarget(machineId: "m1", workspaceId: "w3", tabId: "t4", rowId: "w3")), model: m) == nil)
        #expect(HomeModel.leadingRow(of: HomeSearchTests.hit(.agent, SearchTarget(machineId: "m1", workspaceId: "w3", rowId: "w3")), model: m) == nil)
    }
}
