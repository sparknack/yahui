import Testing
@testable import AppState
@testable import PhoneState

/// Needs you on the iPhone and the iPad: every agent in its group (`SidebarAgentGroups.lists`, the Mac's Needs You
/// list), each row's words, the groups' fold, the empty list and where a row goes.
@MainActor @Suite struct HomeNeedsYouTests {
    /// studio: yahui (w1) with Claude working in chat (x1) and Pi blocked in review (x2); meadow (w2) with Codex done
    /// (x3); Claude idle on a terminal in no pane (x4). The client puts x1 before x2 in Active.
    func model(storage: MemoryStorage = MemoryStorage(), agents: Bool = true, muted: Set<String> = []) -> AppModel {
        let rt = RuntimeInfo(id: "r1", backend: "herdr")
        let c = CatalogSnapshot(
            machineId: "m1", runtimes: [rt],
            workspaces: [WorkspaceInfo(id: "w1", runtimeId: "r1", label: "yahui", tabIds: ["t1", "t2"]),
                         WorkspaceInfo(id: "w2", runtimeId: "r1", label: "meadow", tabIds: ["t3"])],
            tabs: [TabInfo(id: "t1", workspaceId: "w1", runtimeId: "r1", label: "chat", paneIds: ["p1"]),
                   TabInfo(id: "t2", workspaceId: "w1", runtimeId: "r1", label: "review", paneIds: ["p2"]),
                   TabInfo(id: "t3", workspaceId: "w2", runtimeId: "r1", label: "bench", paneIds: ["p3"])],
            panes: [PaneInfo(id: "p1", runtimeId: "r1", workspaceId: "w1", tabId: "t1", content: .terminal("x1")),
                    PaneInfo(id: "p2", runtimeId: "r1", workspaceId: "w1", tabId: "t2", content: .terminal("x2")),
                    PaneInfo(id: "p3", runtimeId: "r1", workspaceId: "w2", tabId: "t3", content: .terminal("x3"))],
            terminals: [TerminalInfo(id: "x1", runtimeId: "r1", agentKind: "claude", status: "working", paneIds: ["p1"]),
                        TerminalInfo(id: "x2", runtimeId: "r1", agentKind: "pi", status: "blocked", paneIds: ["p2"]),
                        TerminalInfo(id: "x3", runtimeId: "r1", agentKind: "codex", status: "done", paneIds: ["p3"]),
                        TerminalInfo(id: "x4", runtimeId: "r1", agentKind: "claude", status: "idle", paneIds: [])])
        func agent(_ x: String, _ title: String, _ ws: String, _ state: String) -> SidebarRow {
            let quiet = muted.contains(x)
            return SidebarRow(id: "agent:\(x)", kind: .agent, title: "pane", subtitle: ws, machineId: "m1", runtimeId: "r1", terminalId: x,
                              status: quiet ? nil : SidebarRowStatus(state: state, attention: state == "blocked" || state == "done", terminalId: x),
                              muted: quiet, conversationTitle: title)
        }
        let tree = SidebarTree(
            machines: [SidebarRow(id: "m", kind: .machine, title: "studio", machineId: "m1", children: [
                SidebarRow(id: "w1", kind: .workspace, title: "yahui", machineId: "m1", runtimeId: "r1", workspaceId: "w1"),
                SidebarRow(id: "w2", kind: .workspace, title: "meadow", machineId: "m1", runtimeId: "r1", workspaceId: "w2")])],
            agents: [agent("x1", "Fix the keys", "yahui", "working"), agent("x2", "Bench the filter", "yahui", "blocked"),
                     agent("x3", "Pairing guide", "meadow", "done"), agent("x4", "Notes", "yahui", "idle")],
            agentGroups: agents ? [SidebarAgentGroupRow(kind: .active, agents: ["agent:x1", "agent:x2"]),
                                   SidebarAgentGroupRow(kind: .done, agents: ["agent:x3"]),
                                   SidebarAgentGroupRow(kind: .idle, agents: ["agent:x4"])] : [])
        let m = AppModel(storage: storage)
        m.attach(StaticClient(catalogs: ["m1": c], tree: tree, machines: [MachineInfo(id: "m1", label: "studio", reachable: true)]))
        m.flushNow()
        return m
    }

    func ids(_ s: HomeSection) -> [String] { s.rows.map(\.id) }

    /// Active, Done, Idle with no title above them; in each the agents waiting on the user first; Idle starts folded
    /// (no rows, its count kept). The badge still counts the waiting ones only.
    @Test func everyAgentIsInItsGroupTheWaitingFirst() {
        let m = model()
        let s = HomeModel.sections(.needsYou, model: m)
        #expect(s.map(\.title) == ["Active", "Done", "Idle"])
        #expect(s.map(\.agentGroup) == [.active, .done, .idle])
        #expect(ids(s[0]) == ["needs/agent:x2", "needs/agent:x1"], "the blocked Pi before the working Claude")
        #expect(ids(s[1]) == ["needs/agent:x3"])
        #expect(s[2].rows.isEmpty && !s[2].open && s[2].count == 1, "Idle folded, saying how many")
        #expect(s.map(\.count) == [2, 1, 1])
        #expect(s[0].rows.map(\.title) == ["Bench the filter", "Fix the keys"], "titled by the conversation")
        #expect(NeedsYou.count(model: m) == 2, "the badge: the blocked one and the done one")
        #expect(s.flatMap(\.rows).allSatisfy { $0.icon == "coin" && !$0.expandsInPlace })
    }

    /// Line 2: the workspace and the state word ("yahui · working"); one waiting on the user says what it waits for at
    /// its end and no state word, and draws no dot; a muted one neither; Show agent status off: the workspace alone.
    @Test func aRowSaysItsWorkspaceAndItsStateOrWhatItWaitsFor() {
        let m = model()
        m.sidebar.setAgentGroupOpen(.idle, true)
        let rows = HomeModel.needsYou(model: m).flatMap(\.rows)
        func row(_ x: String) -> HomeRow { rows.first { $0.id == "needs/agent:\(x)" }! }
        #expect(row("x1").subtitle == "yahui · working" && row("x1").working && row("x1").waits == nil)
        #expect(row("x1").agentKind == "claude")
        #expect(row("x2").subtitle == "yahui" && row("x2").waits == "Needs you" && !row("x2").working)
        #expect(row("x2").attention && !row("x2").showsAttentionDot, "the words say it, no dot")
        #expect(row("x3").subtitle == "meadow · done" && row("x3").waits == nil)
        #expect(row("x4").subtitle == "yahui · idle")

        let mutedRow = HomeModel.needsYou(model: model(muted: ["x2"])).flatMap(\.rows).first { $0.id == "needs/agent:x2" }
        #expect(mutedRow?.muted == true && mutedRow?.waits == nil && mutedRow?.subtitle == "yahui", "muted: its glyph, no words")

        m.preferences.showAgentStatus = false
        #expect(HomeModel.needsYou(model: m).flatMap(\.rows).first { $0.id == "needs/agent:x1" }?.subtitle == "yahui")

        #expect(HomeModel.waitWords(state: "blocked", need: nil) == "Needs you")
        #expect(HomeModel.waitWords(state: "error", need: nil) == "Needs you")
        #expect(HomeModel.waitWords(state: "working", need: .approval) == "Needs approval", "the pending request's words")
        #expect(HomeModel.waitWords(state: "done", need: nil) == nil && HomeModel.waitWords(state: nil, need: nil) == nil)
    }

    /// A group folds and unfolds through the Mac's preference (`SidebarPreferences.collapsed`), kept across launches.
    @Test func theFoldIsTheMacsPreferenceKeptAcrossLaunches() {
        let storage = MemoryStorage()
        let m = model(storage: storage)
        m.sidebar.setAgentGroupOpen(.idle, true)
        m.sidebar.setAgentGroupOpen(.active, false)
        let s = HomeModel.needsYou(model: m)
        #expect(s[0].rows.isEmpty && !s[0].open && s[0].count == 2, "Active folded")
        #expect(ids(s[2]) == ["needs/agent:x4"], "Idle open")
        let again = HomeModel.needsYou(model: model(storage: storage))
        #expect(again.map(\.open) == [false, true, true], "the next launch keeps both")
    }

    /// No agent: no section, so the list shows its one empty state ("No agents", the Mac's words).
    @Test func noAgentNoSection() {
        #expect(HomeModel.sections(.needsYou, model: model(agents: false)).isEmpty)
        #expect(L10n.t("empty.sidebar.noAgents") == "No agents")
    }

    /// A row opens its agent's workspace on its tab and pane; an agent in no pane its terminal (the peek); the
    /// long-press menu is the pane's, or the terminal's.
    @Test func aRowGoesToItsAgentsPane() {
        let m = model()
        m.sidebar.setAgentGroupOpen(.idle, true)
        let rows = HomeModel.needsYou(model: m).flatMap(\.rows)
        let blocked = rows.first { $0.id == "needs/agent:x2" }!
        #expect(blocked.kind == .workspace(WorkspaceRef(machineId: "m1", workspaceId: "w1")))
        HomeModel.focusAgent(model: m, rowId: blocked.id)
        #expect(m.window.selectedTabs["w1"] == "t2" && m.window.focusedPanes["t2"] == "p2")
        #expect(HomeActions.menu(for: blocked, sidebar: nil, agentPane: "p2") == .agent(rowId: "agent:x2", machineId: "m1", paneId: "p2"))
        let loose = rows.first { $0.id == "needs/agent:x4" }!
        #expect(loose.kind == .terminal(machineId: "m1", terminalId: "x4"))
        #expect(HomeActions.menu(for: loose, sidebar: nil, agentPane: nil) == .terminal(machineId: "m1", terminalId: "x4"))
    }
}
