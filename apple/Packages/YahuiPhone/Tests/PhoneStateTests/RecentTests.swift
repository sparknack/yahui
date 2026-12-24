import AppState
import Foundation
import Testing
@testable import PhoneState

// Recent in the Needs you tab: the choice in the tab's column, kept with the navigation; the list is
// the Projects and Machines tabs' with only the workspaces shown in the last 24 hours on any device.

@MainActor @Suite struct RecentTests {
    /// The first tap on Needs you and a tap on it when shown put its column up; another tap takes it
    /// down, and so does another tab; a pick takes it down and shows the list on top.
    @Test func tapsOpenAndCloseTheNeedsColumn() {
        let nav = PhoneNavigation(storage: MemoryStorage())
        nav.tab = .machines
        nav.tapTab(.needsYou)
        #expect(nav.tab == .needsYou && nav.needsPickerOpen && !nav.groupPickerOpen, "first tap")
        nav.tapTab(.needsYou)
        #expect(!nav.needsPickerOpen, "tapped again while up")
        nav.tapTab(.needsYou)
        #expect(nav.needsPickerOpen, "tapped while shown")
        nav.tapTab(.groups)
        #expect(nav.tab == .groups && !nav.needsPickerOpen && nav.groupPickerOpen, "one column at a time")
        nav.tapTab(.needsYou)
        #expect(nav.needsPickerOpen && !nav.groupPickerOpen)
        nav.chooseNeeds(.recent)
        #expect(nav.tab == .needsYou && !nav.needsPickerOpen && nav.needs == .recent)
        // A pane screen on the tab's stack: no column over it.
        nav.openWorkspace(WorkspaceRef(machineId: "m1", workspaceId: "w1"))
        nav.tab = .machines
        nav.tapTab(.needsYou)
        #expect(nav.tab == .needsYou && !nav.needsPickerOpen && nav.workspace != nil)
        // A pick shows the list, not the workspace opened before.
        nav.needsPickerOpen = true
        nav.chooseNeeds(.needsYou)
        #expect(nav.path.isEmpty && nav.needs == .needsYou)
        // The list's edit state takes the column down.
        nav.needsPickerOpen = true
        nav.tab = .machines
        nav.beginReorder()
        #expect(!nav.needsPickerOpen)
    }

    /// The choice comes back with the app; a navigation saved before it lists Needs you.
    @Test func theChoiceIsKept() {
        let storage = MemoryStorage()
        #expect(PhoneNavigation(storage: storage).needs == .needsYou)
        let nav = PhoneNavigation(storage: storage)
        nav.chooseNeeds(.recent)
        let again = PhoneNavigation(storage: storage)
        #expect(again.needs == .recent && again.tab == .needsYou && !again.needsPickerOpen)
        let old = #"{"tab":"machines","modes":{},"group":"group:m1/g1"}"#
        storage.set(Data(old.utf8), forKey: PhoneNavigation.key)
        #expect(PhoneNavigation(storage: storage).needs == .needsYou)
    }

    /// Two machines (studio, build-box) with a workspace each (GroupsTabTests' model).
    func model() -> AppModel { GroupsTabTests().model() }

    /// Only the visited workspaces, in the Machines tab's sections and order; a section left
    /// without rows goes; nothing visited, nothing listed.
    @Test func recentListsOnlyTheVisitedWorkspaces() {
        let m = model()
        let w1 = WorkspaceRef(machineId: "m1", workspaceId: "w1"), v1 = WorkspaceRef(machineId: "m2", workspaceId: "v1")
        #expect(HomeModel.recent(model: m, visited: []).isEmpty)
        let one = HomeModel.recent(model: m, visited: [v1])
        #expect(one.map(\.title) == ["build-box"] && one[0].rows.map(\.title) == ["carousel"])
        #expect(one[0].rows[0].kind == .workspace(v1) && one[0].machineId == "m2", "the Machines tab's row and section")
        let both = HomeModel.recent(model: m, visited: [v1, w1])
        #expect(both == HomeModel.sections(model: m), "everything visited: the Projects and Machines tabs' sections, unchanged")
        #expect(HomeModel.recent(model: m, visited: [WorkspaceRef(machineId: "m1", workspaceId: "gone")]).isEmpty)
    }

    /// The Needs you tab lists Recent when chosen, from this device's visits; its search field filters it.
    @Test func theNeedsTabListsRecentWhenChosen() {
        let m = model()
        #expect(HomeModel.sections(.needsYou, model: m, needs: .recent).isEmpty, "no visit yet")
        m.visits.visit(WorkspaceRef(machineId: "m1", workspaceId: "w1"))
        m.visits.visit(WorkspaceRef(machineId: "m2", workspaceId: "v1"))
        #expect(HomeModel.sections(.needsYou, model: m, needs: .recent).map(\.title) == ["studio", "build-box"])
        #expect(HomeModel.sections(.needsYou, model: m, search: "caro", needs: .recent).flatMap(\.rows).map(\.title) == ["carousel"])
        #expect(HomeModel.sections(.needsYou, model: m, needs: .needsYou) == HomeModel.needsYou(model: m), "Needs you as before")
    }

    /// Recent is the client's projection: a workspace another device showed (its machine's time) is
    /// listed though this device never showed it; this device's own visits still count.
    @Test func theRecentListTakesTheClientsProjection() throws {
        let m = model()
        let client = try #require(m.client as? StaticClient)
        #expect(HomeModel.sections(.needsYou, model: m, needs: .recent).isEmpty)
        client.shownElsewhere = [WorkspaceRef(machineId: "m2", workspaceId: "v1")]
        let s = HomeModel.sections(.needsYou, model: m, needs: .recent)
        #expect(s.map(\.title) == ["build-box"] && s[0].rows.map(\.title) == ["carousel"], "the second machine's workspace")
        m.visits.visit(WorkspaceRef(machineId: "m1", workspaceId: "w1"))
        #expect(HomeModel.sections(.needsYou, model: m, needs: .recent).map(\.title) == ["studio", "build-box"])
    }

    /// A project on several machines: under Recent the project, its machine and the visited
    /// workspace, as the Projects tab draws them.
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
