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

    // MARK: Muted status alerts

    /// Machine m1, workspace alpha: tab one with p1 (claude, blocked) and p2 (codex, done), tab two with p3 (pi,
    /// blocked). `edit` mutes what a test needs as the client library publishes it: the own flags (`TabInfo.muted`,
    /// `TerminalInfo.muted`) and the effective one (`TerminalInfo.alertsMuted`: own, or a muted tab shows it).
    static func muteClient(_ edit: (inout CatalogSnapshot) -> Void = { _ in }) -> FakeClient {
        var cat = CatalogSnapshot(
            machineId: "m1", runtimes: [RuntimeInfo(id: "r1", backend: "herdr")],
            workspaces: [WorkspaceInfo(id: "w1", runtimeId: "r1", label: "alpha", tabIds: ["t1", "t2"])],
            tabs: [TabInfo(id: "t1", workspaceId: "w1", runtimeId: "r1", label: "one", order: 0, paneIds: ["p1", "p2"]),
                   TabInfo(id: "t2", workspaceId: "w1", runtimeId: "r1", label: "two", order: 1, paneIds: ["p3"])],
            panes: [PaneInfo(id: "p1", runtimeId: "r1", workspaceId: "w1", tabId: "t1", content: .terminal("x1")),
                    PaneInfo(id: "p2", runtimeId: "r1", workspaceId: "w1", tabId: "t1", content: .terminal("x2")),
                    PaneInfo(id: "p3", runtimeId: "r1", workspaceId: "w1", tabId: "t2", content: .terminal("x3"))],
            terminals: [TerminalInfo(id: "x1", runtimeId: "r1", label: "claude", agentKind: "claude", status: "blocked", paneIds: ["p1"]),
                        TerminalInfo(id: "x2", runtimeId: "r1", label: "codex", agentKind: "codex", status: "done", paneIds: ["p2"]),
                        TerminalInfo(id: "x3", runtimeId: "r1", label: "pi", agentKind: "pi", status: "blocked", paneIds: ["p3"])])
        edit(&cat)
        let c = FakeClient()
        c.machineList = [MachineInfo(id: "m1", label: "mac", reachable: true)]
        c.settled = true
        c.catalogs = ["m1": cat]
        c.tree = SidebarTree(
            machines: [SidebarRow(id: "m", kind: .machine, title: "mac", machineId: "m1", children: [
                SidebarRow(id: "w1", kind: .workspace, title: "alpha", machineId: "m1", runtimeId: "r1", workspaceId: "w1")])],
            agents: ["x1", "x2", "x3"].map { SidebarRow(id: "a" + $0, kind: .agent, title: $0, machineId: "m1", runtimeId: "r1", terminalId: $0) })
        return c
    }

    static func attached(_ c: FakeClient) -> AppModel {
        let m = AppModel(storage: MemoryStorage())
        m.attach(c)
        m.flushNow()
        return m
    }

    static func lines(_ m: AppModel) -> [String] { NeedsYou.sections(model: m).flatMap(\.entries).map(\.title) }

    /// The tab one of `muteClient` muted: both its agents' alerts are muted, their own flags are not.
    static func mutedTabOne(_ c: inout CatalogSnapshot) {
        c.tabs[0].muted = true
        c.terminals[0].alertsMuted = true
        c.terminals[1].alertsMuted = true
    }

    /// A muted pane is no line and not counted; its siblings in the same tab and the next one still are. The
    /// Dock badge is the Needs You count.
    @Test func aMutedPaneIsNotALine() {
        #expect(Self.lines(Self.attached(Self.muteClient())) == ["claude · one", "codex · one", "pi · two"])
        let m = Self.attached(Self.muteClient {
            $0.terminals[0].muted = true
            $0.terminals[0].alertsMuted = true
        })
        #expect(Self.lines(m) == ["codex · one", "pi · two"])
        #expect(NeedsYou.count(model: m) == 2)
        #expect(NeedsYou.badge(model: m) == "2", "the Dock badge is the Needs You count")
    }

    /// A muted tab's panes are no lines; the agent in the workspace's other tab still is.
    @Test func aMutedTabsPanesAreNotLines() {
        let m = Self.attached(Self.muteClient(Self.mutedTabOne))
        #expect(Self.lines(m) == ["pi · two"])
        #expect(NeedsYou.badge(model: m) == "1")
    }

    /// Unmute Pane in a muted tab clears the pane's own flag only: the tab still mutes its alerts, so it stays out.
    @Test func unmutingAPaneInAMutedTabKeepsItOut() {
        let m = Self.attached(Self.muteClient(Self.mutedTabOne))
        #expect(!m.isPaneMuted("m1", "p1") && m.isTabMuted("m1", "t1"), "the pane's own flag is off, the tab's on")
        #expect(Self.lines(m) == ["pi · two"])
    }

    /// Unmute Tab: the alerts come back from the agents' state now, `done` (finished since last looked at) included.
    @Test func unmutingTheTabBringsItsAgentsBackAsTheyAreNow() {
        let c = Self.muteClient(Self.mutedTabOne)
        let m = Self.attached(c)
        #expect(Self.lines(m) == ["pi · two"])
        c.catalogs["m1"]?.tabs[0].muted = false
        c.catalogs["m1"]?.terminals[0].alertsMuted = false
        c.catalogs["m1"]?.terminals[1].alertsMuted = false
        c.catalogs["m1"]?.revision = "2"
        m.refreshAll()
        let entries = NeedsYou.sections(model: m).flatMap(\.entries)
        #expect(entries.map(\.title) == ["claude · one", "codex · one", "pi · two"])
        #expect(entries[1].subtitle == "Codex done")
        #expect(NeedsYou.badge(model: m) == "3")
    }

    /// A pending request in a watched conversation makes a line whatever Herdr says, but not while the pane is muted
    /// (the request itself stays).
    @Test func aPendingRequestOfAMutedPaneIsNotALine() {
        func model(muted: Bool) -> AppModel {
            let c = Self.muteClient {
                $0.terminals[0].status = "idle"
                $0.terminals[0].chatBinding = .bound(conversationId: "conv-1", token: "t", agentKind: "claude", agentName: nil)
                $0.terminals[0].muted = muted
                $0.terminals[0].alertsMuted = muted
            }
            let fake = FakeConversation()
            fake.head = ConversationHeaderValue(conversationId: "conv-1", agentKind: "claude", generation: "g1", revision: "1",
                                                liveJSON: #"{"requests":[{"id":"rq","kind":"permission"}]}"#)
            c.conversation = fake
            let m = Self.attached(c)
            m.chats.session(machineId: "m1", conversationId: "conv-1")?.refresh()
            return m
        }
        let plain = model(muted: false)
        #expect(plain.requestNeed("m1", terminalId: "x1") == .approval)
        #expect(NeedsYou.sections(model: plain).flatMap(\.entries).first?.subtitle == "Claude needs approval")
        let m = model(muted: true)
        #expect(m.requestNeed("m1", terminalId: "x1") == .approval, "the request is still pending")
        #expect(Self.lines(m) == ["codex · one", "pi · two"])
        #expect(NeedsYou.badge(model: m) == "2")
        m.chats.closeAll()
        plain.chats.closeAll()
    }
}
