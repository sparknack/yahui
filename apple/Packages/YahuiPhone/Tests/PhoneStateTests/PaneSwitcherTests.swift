import AppState
import Foundation
import Testing
@testable import PhoneState

// The pane switcher's model: the recent workspaces under the layout and the tab list (kept on the
// device), the workspace a capsule opens, and the long-press menu's pane commands.

@MainActor @Suite struct RecentWorkspacesTests {
    func ws(_ m: String, _ w: String) -> WorkspaceRef { WorkspaceRef(machineId: m, workspaceId: w) }

    /// studio (m1): yahui (w1: tabs t1 with p1, t2 with p2a and p2b), notes (w2), meadow (w3); build-box (m2):
    /// carousel (v1). Groups: Release (yahui, carousel), Docs (yahui, meadow), Lab (carousel); kept while `groups`
    /// (Workspace Groups offered, `SidebarStore.groupsOffered`).
    func model(capabilities: [String] = ["pane.split", "pane.rename", "pane.close"], reachable: Bool = true,
               groups: Bool = true) -> AppModel {
        func row(_ m: String, _ w: String, _ title: String) -> SidebarRow {
            SidebarRow(id: "ws:\(w)", kind: .workspace, title: title, machineId: m, runtimeId: m == "m1" ? "r1" : "r2", workspaceId: w)
        }
        let w1 = row("m1", "w1", "yahui"), w2 = row("m1", "w2", "notes"), w3 = row("m1", "w3", "meadow"), v1 = row("m2", "v1", "carousel")
        let tree = SidebarTree(
            machines: [SidebarRow(id: "machine:m1", kind: .machine, title: "studio", machineId: "m1", children: [w1, w2, w3]),
                       SidebarRow(id: "machine:m2", kind: .machine, title: "build-box", machineId: "m2", children: [v1])],
            groups: [SidebarGroupRow(id: "group:m1/release", groupId: "release", storeMachineId: "m1", name: "Release", members: [w1, v1]),
                     SidebarGroupRow(id: "group:m1/docs", groupId: "docs", storeMachineId: "m1", name: "Docs", members: [w1, w3]),
                     SidebarGroupRow(id: "group:m2/lab", groupId: "lab", storeMachineId: "m2", name: "Lab", members: [v1])])
        let rt1 = RuntimeInfo(id: "r1", backend: "herdr", capabilities: capabilities)
        let rt2 = RuntimeInfo(id: "r2", backend: "herdr", capabilities: capabilities)
        let c1 = CatalogSnapshot(
            machineId: "m1", runtimes: [rt1],
            workspaces: [WorkspaceInfo(id: "w1", runtimeId: "r1", label: "yahui", tabIds: ["t1", "t2"]),
                         WorkspaceInfo(id: "w2", runtimeId: "r1", label: "notes", tabIds: ["t3"]),
                         WorkspaceInfo(id: "w3", runtimeId: "r1", label: "meadow", tabIds: ["t4"])],
            tabs: [TabInfo(id: "t1", workspaceId: "w1", runtimeId: "r1", label: "chat", paneIds: ["p1"]),
                   TabInfo(id: "t2", workspaceId: "w1", runtimeId: "r1", label: "work", paneIds: ["p2a", "p2b"]),
                   TabInfo(id: "t3", workspaceId: "w2", runtimeId: "r1", label: "notes", paneIds: ["p3"]),
                   TabInfo(id: "t4", workspaceId: "w3", runtimeId: "r1", label: "bench", paneIds: ["p4"])],
            panes: [PaneInfo(id: "p1", runtimeId: "r1", workspaceId: "w1", tabId: "t1", content: .terminal("x1")),
                    PaneInfo(id: "p2a", runtimeId: "r1", workspaceId: "w1", tabId: "t2", content: .terminal("x2a")),
                    PaneInfo(id: "p2b", runtimeId: "r1", workspaceId: "w1", tabId: "t2", content: .terminal("x2b")),
                    PaneInfo(id: "p3", runtimeId: "r1", workspaceId: "w2", tabId: "t3", content: .terminal("x3")),
                    PaneInfo(id: "p4", runtimeId: "r1", workspaceId: "w3", tabId: "t4", content: .terminal("x4"))],
            terminals: [TerminalInfo(id: "x1", runtimeId: "r1", agentKind: "claude", status: "working", paneIds: ["p1"]),
                        TerminalInfo(id: "x2a", runtimeId: "r1", paneIds: ["p2a"]),
                        TerminalInfo(id: "x2b", runtimeId: "r1", agentKind: "codex", status: "idle", paneIds: ["p2b"]),
                        TerminalInfo(id: "x3", runtimeId: "r1", paneIds: ["p3"]),
                        TerminalInfo(id: "x4", runtimeId: "r1", paneIds: ["p4"])])
        let c2 = CatalogSnapshot(
            machineId: "m2", runtimes: [rt2],
            workspaces: [WorkspaceInfo(id: "v1", runtimeId: "r2", label: "carousel", tabIds: ["u1"])],
            tabs: [TabInfo(id: "u1", workspaceId: "v1", runtimeId: "r2", label: "main", paneIds: ["q1"])],
            panes: [PaneInfo(id: "q1", runtimeId: "r2", workspaceId: "v1", tabId: "u1", content: .terminal("y1"))],
            terminals: [TerminalInfo(id: "y1", runtimeId: "r2", paneIds: ["q1"])])
        let m = AppModel(storage: MemoryStorage())
        m.sidebar.groupsOffered = groups
        m.attach(StaticClient(catalogs: ["m1": c1, "m2": c2], tree: tree,
                              machines: [MachineInfo(id: "m1", label: "studio", reachable: reachable),
                                         MachineInfo(id: "m2", label: "build-box", reachable: true)]))
        m.flushNow()
        return m
    }

    /// Most recent first, one entry per workspace with the pane shown last; kept across launches.
    @Test func orderAndPersistence() {
        let storage = MemoryStorage()
        let r = RecentWorkspaces(storage: storage)
        r.visit(ws("m1", "w1"), paneId: "p1")
        r.visit(ws("m1", "w2"), paneId: "p3")
        r.visit(ws("m1", "w1"), paneId: "p2b")
        #expect(r.visits.map(\.workspace) == [ws("m1", "w1"), ws("m1", "w2")], "one entry per workspace, the latest first")
        #expect(r.pane(of: ws("m1", "w1")) == "p2b", "the pane shown last")
        let again = RecentWorkspaces(storage: storage)
        #expect(again.visits == r.visits, "kept on the device across launches")
        #expect(again.pane(of: ws("m1", "w2")) == "p3")
    }

    /// A list leaves out the current workspace and shows at most five; older visits are kept (to a
    /// bound) so a group's column still fills.
    @Test func excludesCurrentAndShowsFive() {
        let r = RecentWorkspaces(storage: MemoryStorage())
        for i in 0..<8 { r.visit(ws("m1", "w\(i)"), paneId: nil) }
        let list = r.list(excluding: ws("m1", "w7"), where: { _ in true })
        #expect(list.map(\.workspace.workspaceId) == ["w6", "w5", "w4", "w3", "w2"])
        #expect(r.list(excluding: ws("m1", "w3"), where: { _ in true }).map(\.workspace.workspaceId) == ["w7", "w6", "w5", "w4", "w2"])
        for i in 0..<60 { r.visit(ws("m9", "x\(i)"), paneId: nil) }
        #expect(r.visits.count == 40, "kept to a bound")
    }

    /// One column when the current workspace is in no group; two when it is and the group has one to show:
    /// every recent workspace, and the group's own. A workspace the catalogs no longer have is left out.
    @Test func columns() {
        let m = model()
        let r = RecentWorkspaces(storage: MemoryStorage())
        r.visit(ws("m1", "w3"), paneId: "p4")
        r.visit(ws("m2", "v1"), paneId: "q1")
        r.visit(ws("m1", "gone"), paneId: nil)
        r.visit(ws("m1", "w2"), paneId: "p3")
        r.visit(ws("m1", "w1"), paneId: "p1")
        // notes (w2) is in no group: one column.
        let notes = r.columns(current: ws("m1", "w2"), model: m, chosenGroup: nil)
        #expect(notes.group == nil && notes.inGroup.isEmpty)
        #expect(notes.all.map(\.workspace.workspaceId) == ["w1", "v1", "w3"], "without the current one and the gone one")
        // yahui (w1) is in Release and Docs: the first in the projection's order…
        let yahui = r.columns(current: ws("m1", "w1"), model: m, chosenGroup: nil)
        #expect(yahui.all.map(\.workspace.workspaceId) == ["w2", "v1", "w3"])
        #expect(yahui.group?.name == "Release")
        #expect(yahui.inGroup.map(\.workspace.workspaceId) == ["v1"], "only the group's, without the current one")
        // …or the one the Groups tab shows when it holds the workspace.
        let docs = r.columns(current: ws("m1", "w1"), model: m, chosenGroup: "group:m1/docs")
        #expect(docs.group?.name == "Docs" && docs.inGroup.map(\.workspace.workspaceId) == ["w3"])
        let lab = r.columns(current: ws("m1", "w1"), model: m, chosenGroup: "group:m2/lab")
        #expect(lab.group?.name == "Release", "Lab does not hold yahui: the first that does")
        // Workspace Groups not offered: one column.
        let off = r.columns(current: ws("m1", "w1"), model: model(groups: false), chosenGroup: "group:m1/docs")
        #expect(off.group == nil && off.inGroup.isEmpty && off.all.map(\.workspace.workspaceId) == ["w2", "v1", "w3"])
    }

    /// A group with no recent workspace to show besides the current one has no column: one column, across the
    /// width, as outside any group.
    @Test func aGroupWithNothingToShowHasNoColumn() {
        let m = model()
        let r = RecentWorkspaces(storage: MemoryStorage())
        r.visit(ws("m1", "w2"), paneId: "p3")
        r.visit(ws("m2", "v1"), paneId: "q1")
        // carousel (v1) is in Release (with yahui, not visited) and Lab (only carousel).
        let release = r.columns(current: ws("m2", "v1"), model: m, chosenGroup: nil)
        #expect(release.all.map(\.workspace.workspaceId) == ["w2"])
        #expect(release.group == nil && release.inGroup.isEmpty, "nothing of Release to show: no column")
        let lab = r.columns(current: ws("m2", "v1"), model: m, chosenGroup: "group:m2/lab")
        #expect(lab.group == nil, "Lab holds only the current workspace: no column")
        // yahui visited: Release has one to show again.
        r.visit(ws("m1", "w1"), paneId: "p1")
        r.visit(ws("m2", "v1"), paneId: "q1")
        let again = r.columns(current: ws("m2", "v1"), model: m, chosenGroup: nil)
        #expect(again.group?.name == "Release" && again.inGroup.map(\.workspace.workspaceId) == ["w1"])
    }

    /// An entry: the workspace's name and its machine's as the rest of the app names it (the
    /// machine's name), in both columns; a machine never named on this device: "Unknown machine", never its id.
    @Test func entriesNameTheirMachine() {
        let m = model()
        let r = RecentWorkspaces(storage: MemoryStorage())
        r.visit(ws("m2", "v1"), paneId: "q1")
        r.visit(ws("m1", "w3"), paneId: "p4")
        r.visit(ws("m1", "w1"), paneId: "p1")
        let notes = r.columns(current: ws("m1", "w2"), model: m, chosenGroup: nil)
        #expect(notes.all.map { "\($0.name) · \($0.machine)" } == ["yahui · studio", "meadow · studio", "carousel · build-box"])
        let yahui = r.columns(current: ws("m1", "w1"), model: m, chosenGroup: nil)
        #expect(yahui.inGroup.map { "\($0.name) · \($0.machine)" } == ["carousel · build-box"], "the group's column too")
        #expect(RecentWorkspaces.entry(ws("m9", "x"), model: m).machine == "Unknown machine", "an unknown machine: never its id")
    }

    /// A machine running two runtimes (Herdr and herdr-core may both have `tb-alpha`): each entry names
    /// its runtime, backend and session, after the machine; a machine with one runtime: none.
    @Test func entriesOnAMachineOfTwoRuntimesNameTheirRuntime() {
        let rows = [SidebarRow(id: "ws:a", kind: .workspace, title: "tb-alpha", machineId: "m1", runtimeId: "r1", workspaceId: "a"),
                    SidebarRow(id: "ws:b", kind: .workspace, title: "tb-alpha", machineId: "m1", runtimeId: "r2", workspaceId: "b")]
        let tree = SidebarTree(machines: [SidebarRow(id: "machine:m1", kind: .machine, title: "studio", machineId: "m1", children: rows)],
                               groups: [])
        let c = CatalogSnapshot(
            machineId: "m1",
            runtimes: [RuntimeInfo(id: "r1", backend: "herdr", sessionName: "default"),
                       RuntimeInfo(id: "r2", backend: "herdr-core", sessionName: "work")],
            workspaces: [WorkspaceInfo(id: "a", runtimeId: "r1", label: "tb-alpha", tabIds: []),
                         WorkspaceInfo(id: "b", runtimeId: "r2", label: "tb-alpha", tabIds: [])],
            tabs: [], panes: [], terminals: [])
        let m = AppModel(storage: MemoryStorage())
        m.attach(StaticClient(catalogs: ["m1": c], tree: tree, machines: [MachineInfo(id: "m1", label: "studio", reachable: true)]))
        m.flushNow()
        let a = RecentWorkspaces.entry(ws("m1", "a"), model: m), b = RecentWorkspaces.entry(ws("m1", "b"), model: m)
        #expect([a.name, a.machine, a.runtime] == ["tb-alpha", "studio", "herdr · default"])
        #expect([b.name, b.machine, b.runtime] == ["tb-alpha", "studio", "herdr-core · work"])
        #expect(RecentWorkspaces.entry(ws("m1", "w1"), model: model()).runtime == nil, "one runtime: not named")
    }

    /// A capsule opens its workspace on the pane it showed last, in place of the shown workspace
    /// (no way through Home); a pane closed since: the workspace's own pane.
    @Test func openOnTheLastPaneElseTheWorkspacesOwn() {
        let m = model()
        let nav = PhoneNavigation(storage: MemoryStorage())
        let r = RecentWorkspaces(storage: MemoryStorage())
        nav.open(.group(rowId: "machine:m1", title: "studio"))
        nav.openWorkspace(ws("m1", "w2"))
        nav.paneSwitcherOpen = true
        r.visit(ws("m1", "w1"), paneId: "p2b")
        #expect(r.paneToOpen(ws("m1", "w1"), model: m) == "p2b")
        r.open(ws("m1", "w1"), model: m, nav: nav)
        #expect(nav.path == [.group(rowId: "machine:m1", title: "studio"), .workspace(ws("m1", "w1"))], "in place, the screens under it kept")
        #expect(!nav.paneSwitcherOpen, "the switcher closed")
        let w1 = m.catalog.workspace(ws("m1", "w1"))
        let tab = m.window.displayedTab(in: m.shownTabs(ws("m1", "w1")), workspace: w1)
        #expect(tab?.id == "t2" && tab.flatMap { m.window.focusedPane(in: $0) } == "p2b", "the pane shown last")

        // meadow's pane shown last is gone: its own pane (the first tab's focused one), the selection untouched.
        r.visit(ws("m1", "w3"), paneId: "p-closed")
        #expect(r.paneToOpen(ws("m1", "w3"), model: m) == "p4")
        r.open(ws("m1", "w3"), model: m, nav: nav)
        #expect(nav.workspace == ws("m1", "w3"))
        #expect(m.window.focusedPane(in: m.catalog.catalog("m1")!.tab("t4")!) == "p4")
        // A pane id of another workspace does not count as this one's.
        r.visit(ws("m1", "w2"), paneId: "p1")
        #expect(r.paneToOpen(ws("m1", "w2"), model: m) == "p3")
    }

    /// The long-press menu on any pane of the tab (not only the shown one): Split Right, Split Down,
    /// Rename Pane…, Close Pane, with the pane menu's availability: a command the source lacks is left
    /// out, one it cannot run now is disabled with the reason.
    @Test func longPressMenuAvailability() {
        let m = model()
        let all = PaneCommands.switcherMenu(m, "m1", "p2a")
        #expect(all.map(\.id) == ["splitRight", "splitDown", "renamePane", "closePane"])
        #expect(all.map(\.title) == ["Split Right", "Split Down", "Rename Pane…", "Close Pane"])
        #expect(all.allSatisfy { $0.availability.isEnabled })
        #expect(all.map(\.destructive) == [false, false, false, true])
        // The pane that is not focused in its tab (p2b) gets the same commands, on itself.
        #expect(PaneCommands.switcherMenu(m, "m1", "p2b").map(\.availability) == all.map(\.availability))
        // A source without split or rename: only Close Pane.
        #expect(PaneCommands.switcherMenu(model(capabilities: ["pane.close"]), "m1", "p2a").map(\.id) == ["closePane"])
        // A machine not reachable: offered, disabled, with the reason.
        let offline = PaneCommands.switcherMenu(model(reachable: false), "m1", "p2a")
        #expect(offline.count == 4 && offline.allSatisfy { !$0.availability.isEnabled && $0.availability.reason != nil })
        // A pane the catalog does not have: nothing.
        #expect(PaneCommands.switcherMenu(m, "m1", "p-unknown").isEmpty)
    }
}

@MainActor @Suite struct SwitchWorkspaceTests {
    @Test func replacesTheShownWorkspace() {
        let nav = PhoneNavigation(storage: MemoryStorage())
        let a = WorkspaceRef(machineId: "m1", workspaceId: "a"), b = WorkspaceRef(machineId: "m1", workspaceId: "b")
        nav.switchWorkspace(to: a)
        #expect(nav.path == [.workspace(a)], "nothing shown: opened")
        nav.tabListOpen = true
        nav.switchWorkspace(to: b)
        #expect(nav.path == [.workspace(b)] && !nav.popupOpen, "replaced, the popups closed")
        nav.tab = .groups
        nav.open(.group(rowId: "g", title: "x"))
        nav.openWorkspace(a)
        nav.switchWorkspace(to: b)
        #expect(nav.path == [.group(rowId: "g", title: "x"), .workspace(b)])
        #expect(nav.path(for: .all) == [.workspace(b)], "another tab's stack untouched")
    }
}
