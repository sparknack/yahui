import AppState
import Foundation
import Testing
@testable import PhoneState

/// Home in the iPad's sidebar: the same lists and tab bar as on iPhone; a workspace opens beside it.
@MainActor @Suite struct PadSidebarTests {
    /// The bar: exactly All, Recent and Needs you; Groups after them only with a group.
    @Test func theBarListsTheShownLists() {
        let nav = PhoneNavigation(storage: MemoryStorage())
        #expect(nav.barTabs(groups: []) == [.all, .recent, .needsYou])
        #expect(nav.barTabs(groups: ["g"]) == [.all, .recent, .needsYou, .groups])
    }

    /// The sidebar lists the shown tab: each of the bar's lists, and Groups while it is shown (it stays in the bar
    /// until `followGroups` moves it).
    @Test func theSidebarShowsATabOfTheBar() {
        let nav = PhoneNavigation(storage: MemoryStorage())
        for t in [HomeTab.all, .recent, .needsYou] {
            nav.tab = t
            #expect(nav.sidebarTab(groups: []) == t, "\(t)")
        }
        nav.tab = .groups
        #expect(nav.sidebarTab(groups: ["g"]) == .groups)
        #expect(nav.sidebarTab(groups: []) == .groups, "shown: until followGroups moves it")
    }

    /// An iPhone stack that ends in a workspace keeps its lists in the sidebar.
    @Test func theSidebarStackStopsAtTheWorkspace() {
        let nav = PhoneNavigation(storage: MemoryStorage())
        nav.tab = .all
        nav.open(.group(rowId: "n-p", title: "yahui"))
        nav.openWorkspace(WorkspaceRef(machineId: "m1", workspaceId: "w1"))
        #expect(nav.sidebarPath(for: .all) == [.group(rowId: "n-p", title: "yahui")])
        #expect(nav.sidebarPath(for: .needsYou) == [])
    }

    @Test func theOpenWorkspacesRowStaysPicked() {
        let a = WorkspaceRef(machineId: "m1", workspaceId: "w1")
        let b = WorkspaceRef(machineId: "m1", workspaceId: "w2")
        let ws = HomeRow(id: "m1/w1", kind: .workspace(a), title: "a", icon: "folder", attention: false, disabled: false, children: [])
        let needs = HomeRow(id: "needs/agent-1", kind: .workspace(a), title: "Codex", icon: "agent", attention: true,
                            disabled: false, children: [])
        let group = HomeRow(id: "p", kind: .group, title: "p", icon: "folder", attention: false, disabled: false, children: [ws])
        #expect(HomeModel.isPicked(ws, selectedWorkspace: a, selectedRowId: nil))
        #expect(!HomeModel.isPicked(ws, selectedWorkspace: b, selectedRowId: nil))
        #expect(!HomeModel.isPicked(group, selectedWorkspace: a, selectedRowId: "p"))
        // A Needs-you row: only while its agent is what was picked, not every agent of the workspace.
        #expect(HomeModel.isPicked(needs, selectedWorkspace: a, selectedRowId: "agent-1"))
        #expect(!HomeModel.isPicked(needs, selectedWorkspace: a, selectedRowId: "agent-2"))
        #expect(HomeModel.needsAgent("needs/agent-1") == "agent-1" && HomeModel.needsAgent("m1/w1") == nil)
    }
}
