import Foundation
import Testing
@testable import AppState

/// The Mac's Needs You lists the agents in their groups (Active, Done, Idle), All lists no agent, and the Needs You
/// count stays the agents waiting on the user.
@Suite("Needs You list") @MainActor
struct NeedsYouListTests {
    /// Machine m1 (`Fixture.catalog`): x1 and x3 shells nobody waits on, x2 a blocked claude. x1 and x2 in Done, the
    /// client's order putting x1 first; x3 in Idle (folded by default).
    static func model(agents: Bool = true) -> AppModel {
        let c = Fixture.client()
        var t = Fixture.tree
        func agent(_ id: String, _ term: String, _ title: String) -> SidebarRow {
            SidebarRow(id: id, kind: .agent, title: title, machineId: "m1", runtimeId: "r1", terminalId: term)
        }
        t.agents = agents ? [agent("n-a1", "x1", "shell"), agent("n-a2", "x2", "claude"), agent("n-a3", "x3", "shell")] : []
        t.agentGroups = agents ? [SidebarAgentGroupRow(kind: .done, agents: ["n-a1", "n-a2"]),
                                  SidebarAgentGroupRow(kind: .idle, agents: ["n-a3"])] : []
        c.tree = t
        let m = AppModel(storage: MemoryStorage())
        m.attach(c)
        m.flushNow()
        return m
    }

    static func ids(_ m: AppModel, _ filter: SidebarFilter) -> [String] { m.sidebarItems(filter: filter, search: "").map(\.id) }

    /// Before: All ended with the Agents section (its title, Done with both rows, Idle folded).
    @Test func allListsNoAgent() {
        let m = Self.model()
        let items = m.sidebarItems(filter: .all, search: "")
        #expect(!items.contains { $0.kind == .agentGroup || $0.row?.kind == .agent || $0.section == .agents }, "\(items.map(\.id))")
        #expect(items.map(\.id) == ["section:machines", "n-m1", "n-w1", "n-w2"])
    }

    /// Before: one header per project and a line per waiting agent (only the blocked claude).
    @Test func needsYouListsTheAgentGroupsWithoutASectionTitle() {
        let m = Self.model()
        let items = m.sidebarItems(filter: .needsYou, search: "")
        #expect(items.map(\.id) == ["agents:done", "n-a2", "n-a1", "agents:idle"])
        #expect(items.map(\.kind) == [.agentGroup, .row, .row, .agentGroup])
        let idle = items.last
        #expect(idle?.expanded == false && idle?.count == 1, "Idle folded with its number")
        #expect(SidebarItems.selectable(items).map(\.id) == ["n-a2", "n-a1"], "the keyboard steps through the agents' rows")
        m.sidebar.setAgentGroupOpen(.idle, true)
        #expect(Self.ids(m, .needsYou) == ["agents:done", "n-a2", "n-a1", "agents:idle", "n-a3"])
        #expect(m.sidebar.preferences.collapsed.contains(SidebarAgentGroups.id(.idle)), "the fold is kept with the sidebar's")
    }

    /// The client puts x1 before x2 in Done; x2 waits on the user, so it comes first. Before: no groups under Needs You.
    @Test func aWaitingAgentComesFirstInItsGroup() {
        let m = Self.model()
        let rows = m.sidebarItems(filter: .needsYou, search: "").filter { $0.kind == .row }.map(\.id)
        #expect(rows.first == "n-a2", "\(rows)")
        #expect(m.sidebar.shape.agentGroups.first?.agents == ["n-a1", "n-a2"], "the client's order is left alone")
    }

    /// Before: the agent's line was Needs You's "Nothing needs you" when nobody waited, and no agent was "No agents".
    @Test func anEmptyNeedsYouIsOneQuietLine() {
        let items = Self.model(agents: false).sidebarItems(filter: .needsYou, search: "")
        #expect(items.map(\.id) == ["empty:agents"] && items.first?.kind == .noAgents)
    }

    /// An agent's row shown from elsewhere (`reveal`): the filter that lists it is Needs You, its folded group opens.
    /// Before: the filter went to All.
    @Test func revealingAnAgentsRowFromAnotherFilterSelectsNeedsYou() {
        let m = Self.model()
        m.window.setSidebarFilter(.machines)
        m.reveal(rowId: "n-a3")
        #expect(m.window.sidebarFilter == .needsYou)
        #expect(m.sidebar.isAgentGroupOpen(.idle), "its group opened")
        #expect(m.window.selectedRowId == "n-a3" && m.sidebar.reveal == "n-a3", "selected and scrolled to")
        #expect(Self.ids(m, m.sidebarFilter).contains("n-a3"))
        // A workspace's row still goes to All.
        m.reveal(rowId: "n-w2")
        #expect(m.window.sidebarFilter == .all)
    }

    /// The chip, the Dock badge and the shortcuts count the agents waiting, not the agents listed.
    @Test func theCountIsStillTheWaitingOnes() {
        let m = Self.model()
        #expect(NeedsYou.count(model: m) == 1)
        #expect(NeedsYou.badge(model: m) == "1")
        m.sidebar.setAgentGroupOpen(.idle, true)
        #expect(m.sidebarItems(filter: .needsYou, search: "").filter { $0.row?.kind == .agent }.count == 3)
    }
}
