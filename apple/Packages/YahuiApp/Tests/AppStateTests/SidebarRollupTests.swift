import Foundation
import Testing
@testable import AppState

/// The status a sidebar row shows (`SidebarRow.shown`): collapsed, everything below and including
/// it; expanded, only its own agents, so one agent's update is shown on one line only.
@Suite("Sidebar status rollup")
struct SidebarRollupTests {
    static func mark(_ state: String, _ t: String) -> SidebarRowStatus {
        SidebarRowStatus(state: state, attention: ["blocked", "error", "done"].contains(state), terminalId: t)
    }

    /// Rows as the library projects them: `status` and `attentionCount` below and including,
    /// `ownStatus` and `ownAttentionCount` the row's own terminals only.
    static func ws(_ id: String, own: SidebarRowStatus? = nil, children: [SidebarRow] = []) -> SidebarRow {
        var status = own, attention = own?.attention == true ? 1 : 0
        for c in children {
            attention += c.attentionCount
            if status == nil || (c.status?.attention == true && status?.attention != true) { status = c.status ?? status }
        }
        return SidebarRow(id: "workspace:\(id)", kind: .workspace, title: id, machineId: "A", runtimeId: "rt-a", workspaceId: id,
                          attentionCount: attention, status: status, ownStatus: own,
                          ownAttentionCount: own?.attention == true ? 1 : 0, children: children)
    }

    static func group(_ id: String, _ kind: SidebarRowKind, _ children: [SidebarRow]) -> SidebarRow {
        SidebarRow(id: id, kind: kind, title: id, machineId: kind == .project ? nil : "A",
                   attentionCount: children.reduce(0) { $0 + $1.attentionCount },
                   status: children.compactMap(\.status).first { $0.attention } ?? children.compactMap(\.status).first,
                   children: children)
    }

    /// A project on A and B; on A one workspace with an update (done) and one without. Under machine A:
    /// a repository working itself, with a linked worktree that is blocked.
    static let tree: SidebarTree = {
        let project = group("project:alpha", .project, [
            group("project:alpha/machine:A", .machine, [ws("a1", own: mark("done", "t1")), ws("a2")]),
            group("project:alpha/machine:B", .machine, [ws("b1")]),
        ])
        let a = group("machine:A", .machine, [
            group("machine:A/home", .home, [ws("h1")]),
            ws("r1", own: mark("working", "t2"), children: [ws("r1-wt", own: mark("blocked", "t3"))]),
        ])
        return SidebarTree(sharedProjects: [project], machines: [a])
    }()

    /// Each line's row as drawn, by id: its status word and attention count (rows without either left out).
    static func shown(collapsed: Set<String> = []) -> [String: String] {
        let items = SidebarItems.flatten(tree, collapsed: collapsed, expandedUnplaced: [], runtimes: { _ in [] }, unplaced: { _ in [:] })
        var out: [String: String] = [:]
        for item in items where item.kind == .row || item.kind == .machine {
            // The line's row has no children (each child is its own line), as the sidebar draws it.
            guard let row = item.row?.shown(expanded: item.expanded == true) else { continue }
            if let s = row.status { out[item.id] = "\(s.state) \(row.attentionCount)" }
        }
        return out
    }

    @Test func expandedShowsTheUpdateOnlyOnItsWorkspace() {
        #expect(Self.shown()["workspace:a1"] == "done 1")
        #expect(Self.shown()["project:alpha"] == nil, "an expanded project owns no agent")
        #expect(Self.shown()["project:alpha/machine:A"] == nil, "an expanded machine owns no agent")
        #expect(Self.shown().keys.filter { $0.hasPrefix("project:") || $0 == "workspace:a1" || $0 == "workspace:a2" } == ["workspace:a1"])
    }

    @Test func collapsingRollsTheUpdateUpToTheCollapsedRow() {
        let machine = Self.shown(collapsed: ["project:alpha/machine:A"])
        #expect(machine["project:alpha/machine:A"] == "done 1")
        #expect(machine["workspace:a1"] == nil, "hidden")
        #expect(machine["project:alpha"] == nil)

        let both = Self.shown(collapsed: ["project:alpha/machine:A", "project:alpha"])
        #expect(both["project:alpha"] == "done 1")
        #expect(both["project:alpha/machine:A"] == nil, "hidden")

        // The group alone collapsed (the machine inside it still open, but hidden): nested rows roll up too.
        #expect(Self.shown(collapsed: ["project:alpha"])["project:alpha"] == "done 1")

        // Expanded again: the workspace shows it.
        let open = Self.shown()
        #expect(open["workspace:a1"] == "done 1" && open["project:alpha"] == nil && open["project:alpha/machine:A"] == nil)
    }

    /// A workspace owning agents, with its linked worktrees as children: expanded, its own status
    /// only; collapsed, its own and its worktrees'.
    @Test func aWorkspaceWithChildrenShowsItsOwnWhenExpanded() {
        let open = Self.shown()
        #expect(open["workspace:r1"] == "working 0")
        #expect(open["workspace:r1-wt"] == "blocked 1")
        #expect(open["machine:A"] == nil)

        let closed = Self.shown(collapsed: ["workspace:r1"])
        #expect(closed["workspace:r1"] == "blocked 1")
        #expect(closed["workspace:r1-wt"] == nil, "hidden")

        #expect(Self.shown(collapsed: ["machine:A"])["machine:A"] == "blocked 1")
    }

    /// The agent marks follow the status's rule: collapsed, everything below and including the row; expanded, its
    /// own. They leave the status and attention as they were: the touch lists, which draw those, do not change.
    @Test func agentMarksFollowTheRollupAndLeaveTheStatusAlone() {
        let own = [SidebarRowAgent(terminalId: "t2", kind: "claude", state: "working", title: "w")]
        let all = [SidebarRowAgent(terminalId: "t3", kind: "codex", state: "blocked")] + own
        let plain = Self.ws("r1", own: Self.mark("working", "t2"), children: [Self.ws("r1-wt", own: Self.mark("blocked", "t3"))])
        var row = plain
        row.marks = all
        row.ownMarks = own
        #expect(row.shown(expanded: false).marks == all)
        #expect(row.shown(expanded: true).marks == own)
        for expanded in [false, true] {
            #expect(row.shown(expanded: expanded).status == plain.shown(expanded: expanded).status)
            #expect(row.shown(expanded: expanded).attentionCount == plain.shown(expanded: expanded).attentionCount)
        }
    }

    /// A display-only update carries a row's marks to the row's live state; the list's shape has none (a mark that
    /// comes or goes recomputes no line).
    @MainActor @Test func aMarksUpdateReachesTheRowsLiveMarks() {
        let store = SidebarStore(storage: MemoryStorage())
        store.tree = SidebarTree(machines: [Self.ws("x")])
        let marks = [SidebarRowAgent(terminalId: "t1", state: "done", title: "review")]
        store.apply([SidebarRead.Mark(index: 0, status: nil, ownStatus: nil, attention: 1, ownAttention: 1, marks: marks, ownMarks: marks)])
        let row = store.tree.machines[0]
        #expect(row.marks == marks && row.ownMarks == marks)
        #expect(store.live(row).marks == marks && store.live(row).ownMarks == marks)
        #expect(store.shape.machines.first?.marks.isEmpty ?? true)
    }

    /// A row without children (a leaf workspace, an agent) shows its status whatever `expanded` says.
    @Test func aLeafShowsItsOwn() {
        let leaf = Self.ws("x", own: Self.mark("done", "t9"))
        #expect(leaf.shown(expanded: false).status == leaf.shown(expanded: true).status)
        #expect(leaf.shown(expanded: true).attentionCount == 1)
    }
}
