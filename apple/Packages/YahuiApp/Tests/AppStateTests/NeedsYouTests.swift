import Foundation
import Testing
@testable import AppState

/// Needs You, shared by the Mac sidebar, the iPad and the phone (moved here from the phone's Home tests).
@Suite("Needs You") @MainActor
struct NeedsYouTests {
    static func model(catalogs: [String: CatalogSnapshot], tree: SidebarTree, machines: [MachineInfo]) -> AppModel {
        let c = FakeClient()
        c.machineList = machines
        c.settled = true
        c.catalogs = catalogs
        c.tree = tree
        let m = AppModel(storage: MemoryStorage())
        m.attach(c)
        m.flushNow()
        return m
    }

    /// A section per project in the order the projects first come (a repository with its
    /// worktrees, a project on several machines, a machine's Home), each row "pane · tab";
    /// the workspace is named only when it is not the project's own.
    @Test func groupsByProjectWithPaneAndTabTitles() {
        let r1 = RuntimeInfo(id: "r1", backend: "herdr"), r2 = RuntimeInfo(id: "r2", backend: "herdr")
        func ws(_ id: String, _ rt: String, _ label: String, _ tab: String, linked: Bool = false) -> WorkspaceInfo {
            WorkspaceInfo(id: id, runtimeId: rt, label: label, tabIds: [tab], isLinkedWorktree: linked)
        }
        func place(_ id: String, _ ws: String, _ rt: String, _ tab: String, _ label: String, pane: String?, term: String, kind: String)
            -> (TabInfo, PaneInfo, TerminalInfo) {
            (TabInfo(id: tab, workspaceId: ws, runtimeId: rt, label: label, paneIds: [id]),
             PaneInfo(id: id, runtimeId: rt, workspaceId: ws, tabId: tab, title: pane, content: .terminal("x" + id)),
             TerminalInfo(id: "x" + id, runtimeId: rt, label: term, agentKind: kind, status: "blocked", paneIds: [id]))
        }
        let m1 = [place("p1", "w1", "r1", "t1", "review", pane: "Fix tests", term: "claude", kind: "claude"),
                  place("p2", "w2", "r1", "t2", "work", pane: nil, term: "pi", kind: "pi"),
                  place("p3", "w3", "r1", "t3", "4", pane: nil, term: "", kind: "codex"),
                  place("p4", "w4", "r1", "t4", "shared", pane: "Index", term: "codex", kind: "codex"),
                  place("p5", "w5", "r1", "t5", "1", pane: nil, term: "claude", kind: "claude")]
        let m2 = [place("q1", "v1", "r2", "u1", "claude", pane: nil, term: "claude", kind: "claude")]
        let c1 = CatalogSnapshot(machineId: "m1", runtimes: [r1],
                                 workspaces: [ws("w1", "r1", "yahui", "t1"), ws("w2", "r1", "anchor", "t2", linked: true),
                                              ws("w3", "r1", "meadow", "t3"), ws("w4", "r1", "carousel", "t4"), ws("w5", "r1", "~", "t5")],
                                 tabs: m1.map(\.0), panes: m1.map(\.1), terminals: m1.map(\.2))
        let c2 = CatalogSnapshot(machineId: "m2", runtimes: [r2], workspaces: [ws("v1", "r2", "carousel", "u1")],
                                 tabs: m2.map(\.0), panes: m2.map(\.1), terminals: m2.map(\.2))
        func w(_ id: String, _ m: String, _ title: String, linked: Bool = false, _ kids: [SidebarRow] = []) -> SidebarRow {
            SidebarRow(id: id, kind: .workspace, title: title, machineId: m, runtimeId: m == "m1" ? "r1" : "r2", workspaceId: id,
                       linkedWorktree: linked, children: kids)
        }
        func agent(_ x: String, _ m: String) -> SidebarRow {
            SidebarRow(id: "a" + x, kind: .agent, title: x, machineId: m, terminalId: x,
                       status: SidebarRowStatus(state: "blocked", attention: true, terminalId: x))
        }
        let tree = SidebarTree(
            sharedProjects: [SidebarRow(id: "project:carousel", kind: .project, title: "carousel", children: [
                SidebarRow(id: "project:carousel/m1", kind: .machine, title: "mbp-studio", machineId: "m1", children: [w("w4", "m1", "carousel")]),
                SidebarRow(id: "project:carousel/m2", kind: .machine, title: "box", machineId: "m2", children: [w("v1", "m2", "carousel")])])],
            machines: [SidebarRow(id: "m", kind: .machine, title: "mbp-studio", machineId: "m1", children: [
                           SidebarRow(id: "m/home", kind: .home, title: "Home", machineId: "m1", children: [w("w5", "m1", "~")]),
                           w("w1", "m1", "yahui", [w("w2", "m1", "anchor", linked: true)]),
                           w("w3", "m1", "meadow")]),
                       SidebarRow(id: "mm2", kind: .machine, title: "box", machineId: "m2")],
            // The library's order: by machine, workspace, tab. The worktree's agent comes after meadow's here.
            agents: [agent("xp1", "m1"), agent("xp3", "m1"), agent("xp2", "m1"), agent("xp4", "m1"), agent("xp5", "m1"), agent("xq1", "m2")])
        let m = Self.model(catalogs: ["m1": c1, "m2": c2], tree: tree,
                           machines: [MachineInfo(id: "m1", label: "mbp-studio", reachable: true), MachineInfo(id: "m2", label: "box", reachable: true)])
        let s = NeedsYou.sections(model: m)
        #expect(s.map(\.title) == ["yahui", "meadow", "carousel", "mbp-studio · Home"])
        #expect(s.map { $0.entries.map(\.title) } == [["Fix tests · review", "pi · work"], ["Codex · 4"], ["Index · shared", "claude"], ["claude · 1"]])
        #expect(s[0].entries.map(\.subtitle) == ["Claude needs you", "anchor · Pi needs you"], "the worktree named, the repository not")
        #expect(s[3].entries[0].subtitle == "~ · Claude needs you")
        #expect(Set(s.map(\.id)).count == s.count && s.allSatisfy { $0.entries.allSatisfy { $0.id.hasPrefix("needs/") } })
        // Each entry leads to its agent's workspace, tab and pane.
        #expect(s[0].entries[1].workspace == WorkspaceRef(machineId: "m1", workspaceId: "w2"))
        #expect(s[0].entries[1].tabId == "t2" && s[0].entries[1].paneId == "p2" && s[0].entries[1].agentRowId == "axp2")
        #expect(s[0].entries[1].agentKind == "pi")
        #expect(NeedsYou.count(model: m) == 6)
        // The Mac's Needs You list is the same sections.
        let items = m.sidebarItems(filter: .needsYou, search: "")
        #expect(items.filter { $0.kind == .needsYouHeader }.map(\.text) == ["yahui", "meadow", "carousel", "mbp-studio · Home"])
        #expect(items.compactMap(\.needs) == s.flatMap(\.entries))
    }

    @Test func needsTitleIsPaneThenTab() {
        #expect(NeedsYou.needsTitle(pane: "Fix tests", terminal: "claude", agent: "Claude", tab: "review") == "Fix tests · review")
        #expect(NeedsYou.needsTitle(pane: nil, terminal: "codex", agent: "Codex", tab: "2") == "codex · 2")
        #expect(NeedsYou.needsTitle(pane: " ", terminal: "", agent: "Pi", tab: "1") == "Pi · 1", "nothing named: the agent")
        #expect(NeedsYou.needsTitle(pane: "build", terminal: nil, agent: "Pi", tab: "build") == "build", "the same word once")
        #expect(NeedsYou.needsTitle(pane: "build", terminal: nil, agent: "Pi", tab: " ") == "build")
    }

    /// Choosing an agent selects its tab and pane in its workspace.
    @Test func focusAgentSelectsTheAgentsTabAndPane() {
        let m = Self.model(catalogs: ["m1": Fixture.catalog()], tree: Fixture.tree, machines: [Fixture.machine])
        NeedsYou.focusAgent(model: m, rowId: "needs/n-a2")
        #expect(m.window.selectedTabs["w1"] == "t1")
        #expect(m.window.focusedPanes["t1"] == "p2")
        let s = NeedsYou.sections(model: m)
        #expect(s.flatMap(\.entries).map(\.id) == ["needs/n-a2"], "the blocked claude in alpha's first tab")
    }
}
