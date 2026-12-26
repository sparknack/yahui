import AppState
import Foundation
import Testing
import YahuiKit
@testable import YahuiBridge

/// Muted status alerts cross from the library: a tab's own mute, a terminal's own mute and its effective one (its
/// own or its tab's), and an Agents row's.
@Suite("Mute fields from the library")
struct MuteMappingTests {
    static func terminal(_ id: String, muted: Bool, alertsMuted: Bool, labelSource: TerminalLabelSource = .name) -> Terminal {
        Terminal(id: id, runtimeId: "r1", label: id, labelSource: labelSource, title: nil, cwd: nil, lifecycle: .live, agent: nil, status: nil,
                 placement: [], parentTerminalId: nil, capabilities: [], busy: nil,
                 chatBinding: .unavailable(revision: "1", reason: "no_agent", remedies: []), launch: nil,
                 muted: muted, alertsMuted: alertsMuted, revision: "1")
    }

    static func tab(_ id: String, muted: Bool) -> Tab {
        Tab(id: id, workspaceId: "w1", runtimeId: "r1", label: id, order: 0, paneIds: [], layout: nil, zoomedPaneId: nil,
            muted: muted, revision: "1", herdrAddress: nil)
    }

    static func agentRow(_ id: String, muted: Bool, children: [SidebarNode] = []) -> SidebarNode {
        SidebarNode(id: id, kind: .agent, title: id, subtitle: nil, machineId: "machine-a", runtimeId: "r1", workspaceId: "w1",
                    terminalId: id, backend: nil, reachable: true, stale: false, upgradeRequired: false, linkedWorktree: false, hue: nil,
                    remoteUrl: nil, home: false, counts: SidebarCounts(workspaces: 0, tabs: 0, terminals: 1, agents: 1, attention: 0), status: nil,
                    ownStatus: nil, ownAttention: 0, marks: [], ownMarks: [], muted: muted, conversationTitle: nil, actions: [], collapsed: false, children: children, runtimes: [])
    }

    /// A Home row's flag reaches the app's tree, and a project's remote (its first main workspace's: its picture); a
    /// workspace row's picture stays the catalog's.
    @Test func aHomeRowAndAProjectsRemoteReachTheTree() {
        var p = Self.agentRow("project:app", muted: false)
        p.kind = .project
        p.remoteUrl = "https://github.com/example/app"
        #expect(LiveClient.row(p).remoteURL == "https://github.com/example/app")
        var h = Self.agentRow("machine:machine-a/home/r1", muted: false)
        h.kind = .workspace
        h.home = true
        h.remoteUrl = "https://github.com/example/dotfiles"
        let r = LiveClient.row(h)
        #expect(r.home && r.kind == .workspace && r.remoteURL == nil)
        #expect(!LiveClient.row(Self.agentRow("agent:t1", muted: false)).home)
    }

    /// An Agents row's conversation title and the Agents groups reach the app's tree.
    @Test func theAgentsGroupsAndConversationTitlesReachTheTree() {
        var n = Self.agentRow("agent:t1", muted: false)
        n.conversationTitle = "Fix the parser"
        #expect(LiveClient.row(n).conversationTitle == "Fix the parser")
        #expect(LiveClient.row(Self.agentRow("agent:t2", muted: false)).conversationTitle == nil)
        let g = LiveClient.agentGroup(SidebarAgentGroup(group: .done, agents: ["agent:t1"]))
        #expect(g == SidebarAgentGroupRow(kind: .done, agents: ["agent:t1"]))
        #expect(LiveClient.agentGroup(SidebarAgentGroup(group: .active, agents: [])).kind == .active)
        #expect(LiveClient.agentGroup(SidebarAgentGroup(group: .idle, agents: [])).kind == .idle)
    }

    /// The tab's `muted`; the terminal's own `muted` and its `alertsMuted`, which a muted tab sets without the own flag.
    @Test func theCatalogKeepsTheTabsAndTerminalsFlags() {
        let c = LiveClient.catalog(Catalog(
            machineId: "machine-a", revision: "1", home: nil, stale: false, hub: 0, runtimes: [], workspaces: [],
            tabs: [Self.tab("t1", muted: true), Self.tab("t2", muted: false)], panes: [],
            terminals: [Self.terminal("x1", muted: true, alertsMuted: true), Self.terminal("x2", muted: false, alertsMuted: true),
                        Self.terminal("x3", muted: false, alertsMuted: false)]))
        #expect(c.tab("t1")?.muted == true && c.tab("t2")?.muted == false)
        #expect(c.terminal("x1")?.muted == true && c.terminal("x1")?.alertsMuted == true)
        #expect(c.terminal("x2")?.muted == false && c.terminal("x2")?.alertsMuted == true, "muted by its tab only")
        #expect(c.terminal("x3")?.muted == false && c.terminal("x3")?.alertsMuted == false)
    }

    /// An Agents row's `muted`, at every depth.
    @Test func anAgentsRowKeepsItsMute() {
        let row = LiveClient.row(Self.agentRow("a1", muted: true, children: [Self.agentRow("a2", muted: false)]))
        #expect(row.muted && row.children.map(\.muted) == [false])
        #expect(!LiveClient.row(Self.agentRow("a3", muted: false)).muted)
    }

    /// A machine's rows of its runtimes cross with their own status.
    @Test func aMachinesRuntimeRowsCross() {
        var rt = Self.agentRow("machine:A#r2", muted: false)
        rt.kind = .machine
        rt.status = SidebarStatus(state: "blocked", reason: nil, attention: true, terminalId: "x1")
        var m = Self.agentRow("machine:A", muted: false)
        m.kind = .machine
        m.runtimes = [rt]
        let row = LiveClient.row(m)
        #expect(row.runtimes.map(\.id) == ["machine:A#r2"] && row.runtimes.first?.status?.state == "blocked")
    }

    /// Where a terminal's label comes from crosses (the row's cut, `TerminalInfo.labelCut`).
    @Test func theLabelSourceCrosses() {
        let c = LiveClient.catalog(Catalog(
            machineId: "machine-a", revision: "1", home: nil, stale: false, hub: 0, runtimes: [], workspaces: [], tabs: [],
            panes: [], terminals: [Self.terminal("x1", muted: false, alertsMuted: false, labelSource: .title),
                                   Self.terminal("x2", muted: false, alertsMuted: false, labelSource: .agent)]))
        #expect(c.terminal("x1")?.labelSource == .title && c.terminal("x2")?.labelSource == .agent)
    }
}
