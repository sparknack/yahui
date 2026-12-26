import AppState
import Foundation
import Testing
@testable import PhoneState

// Recent, its own tab: the list is All's with only the workspaces shown in the last 24 hours on any device.

@MainActor @Suite struct RecentTests {
    /// Recent is a tab of the bar, between All and Needs you, with no column over it: a tap shows it, its stack kept;
    /// chosen another way (an iPad chip) it shows its list on top; it comes back with the app.
    @Test func recentIsItsOwnTab() {
        let storage = MemoryStorage()
        let nav = PhoneNavigation(storage: storage)
        #expect(nav.barTabs(groups: []) == [.all, .recent, .needsYou])
        nav.tapTab(.recent)
        #expect(nav.tab == .recent && !nav.groupPickerOpen, "no column")
        nav.tapTab(.recent)
        #expect(nav.tab == .recent && !nav.groupPickerOpen, "tapped again: still no column")
        nav.openWorkspace(WorkspaceRef(machineId: "m1", workspaceId: "w1"))
        nav.tapTab(.needsYou)
        nav.tapTab(.recent)
        #expect(nav.tab == .recent && nav.path == [.workspace(WorkspaceRef(machineId: "m1", workspaceId: "w1"))], "its stack kept")
        #expect(PhoneNavigation(storage: storage).tab == .recent, "kept with the navigation")
        nav.tapTab(.groups)
        nav.choose(.recent)
        #expect(nav.tab == .recent && nav.path.isEmpty && !nav.groupPickerOpen, "the list on top, the group column down")
        nav.beginReorder()
        #expect(nav.reordering == nil, "no Reorder on Recent")
    }

    /// Two machines (studio, build-box) with a workspace each (GroupsTabTests' model).
    func model() -> AppModel { GroupsTabTests().model() }

    /// Only the visited workspaces, in All's sections and order; a section left
    /// without rows goes; nothing visited, nothing listed.
    @Test func recentListsOnlyTheVisitedWorkspaces() {
        let m = model()
        let w1 = WorkspaceRef(machineId: "m1", workspaceId: "w1"), v1 = WorkspaceRef(machineId: "m2", workspaceId: "v1")
        #expect(HomeModel.recent(model: m, visited: []).isEmpty)
        let one = HomeModel.recent(model: m, visited: [v1])
        #expect(one.map(\.title) == ["build-box"] && one[0].rows.map(\.title) == ["carousel"])
        #expect(one[0].rows[0].kind == .workspace(v1) && one[0].machineId == "m2", "All's row and section")
        let both = HomeModel.recent(model: m, visited: [v1, w1])
        #expect(both == HomeModel.sections(model: m), "everything visited: All's sections, unchanged")
        #expect(HomeModel.recent(model: m, visited: [WorkspaceRef(machineId: "m1", workspaceId: "gone")]).isEmpty)
    }

    /// The Recent tab lists this device's visits; Needs you lists its agents.
    @Test func theRecentTabListsTheVisits() {
        let m = model()
        #expect(HomeModel.sections(.recent, model: m).isEmpty, "no visit yet")
        m.visits.visit(WorkspaceRef(machineId: "m1", workspaceId: "w1"))
        m.visits.visit(WorkspaceRef(machineId: "m2", workspaceId: "v1"))
        #expect(HomeModel.sections(.recent, model: m).map(\.title) == ["studio", "build-box"])
        #expect(HomeModel.sections(.recent, model: m) == HomeModel.recent(model: m, visited: m.recentWorkspaces))
        #expect(HomeModel.sections(.needsYou, model: m) == HomeModel.needsYou(model: m), "Needs you lists its agents")
    }

    /// Recent is the client's projection: a workspace another device showed (its machine's time) is
    /// listed though this device never showed it; this device's own visits still count.
    @Test func theRecentListTakesTheClientsProjection() throws {
        let m = model()
        let client = try #require(m.client as? StaticClient)
        #expect(HomeModel.sections(.recent, model: m).isEmpty)
        client.shownElsewhere = [WorkspaceRef(machineId: "m2", workspaceId: "v1")]
        let s = HomeModel.sections(.recent, model: m)
        #expect(s.map(\.title) == ["build-box"] && s[0].rows.map(\.title) == ["carousel"], "the second machine's workspace")
        m.visits.visit(WorkspaceRef(machineId: "m1", workspaceId: "w1"))
        #expect(HomeModel.sections(.recent, model: m).map(\.title) == ["studio", "build-box"])
    }

    /// A project on several machines: under Recent the project, its machine and the visited
    /// workspace, as All's Projects section draws them.
    @Test func aProjectKeepsTheRowsThatLeadToTheVisitedWorkspace() {
        let a = SidebarRow(id: "ws:a", kind: .workspace, title: "alpha", machineId: "m1", runtimeId: "r1", workspaceId: "a")
        let b = SidebarRow(id: "ws:b", kind: .workspace, title: "alpha", machineId: "m2", runtimeId: "r2", workspaceId: "b")
        let project = SidebarRow(id: "project:alpha", kind: .project, title: "alpha", children: [
            SidebarRow(id: "project:alpha/m1", kind: .machine, title: "studio", machineId: "m1", children: [a]),
            SidebarRow(id: "project:alpha/m2", kind: .machine, title: "build-box", machineId: "m2", children: [b]),
        ])
        let tree = SidebarTree(sharedProjects: [project],
                               machines: [SidebarRow(id: "machine:m1", kind: .machine, title: "studio", machineId: "m1"),
                                          SidebarRow(id: "machine:m2", kind: .machine, title: "build-box", machineId: "m2")])
        let m = AppModel(storage: MemoryStorage())
        m.attach(StaticClient(catalogs: [:], tree: tree,
                              machines: [MachineInfo(id: "m1", label: "studio", reachable: true),
                                         MachineInfo(id: "m2", label: "build-box", reachable: true)]))
        m.flushNow()
        let s = HomeModel.recent(model: m, visited: [WorkspaceRef(machineId: "m2", workspaceId: "b")])
        #expect(s.map(\.title) == ["Projects"])
        #expect(s[0].rows.map(\.id) == ["project:alpha"] && s[0].rows[0].children.map(\.id) == ["project:alpha/m2"])
        #expect(s[0].rows[0].children[0].children.map(\.kind) == [.workspace(WorkspaceRef(machineId: "m2", workspaceId: "b"))])
    }
}
