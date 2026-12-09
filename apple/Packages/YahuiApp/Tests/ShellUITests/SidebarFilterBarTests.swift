import AppState
import CoreGraphics
import Testing
@testable import ShellUI

/// The sidebar's filter row and the lines it picks (docs/01-overview/01.08 › Mac sidebar): the
/// buttons in order, which one is selected, the Needs You count, the groups' buttons, the
/// wrapping, and which row a line selects. The look is checked by real clicks, not here.
@Suite("Sidebar filter row")
struct SidebarFilterBarTests {
    static let groups = [
        SidebarGroupRow(id: "group:A/g1", groupId: "g1", storeMachineId: "A", name: "Release"),
        SidebarGroupRow(id: "group:B/g2", groupId: "g2", storeMachineId: "B", name: "Frontend", editable: false, offline: true),
    ]

    @Test func theButtonsComeInTheirOrder() {
        let none = SidebarFilterRow.buttons(groups: [], needsYou: 0)
        #expect(none.map(\.id) == ["all", "needsYou", "projects", "machines", "add"])
        #expect(none.map(\.kind) == [.filter(.all), .filter(.needsYou), .filter(.projects), .filter(.machines), .add])

        let some = SidebarFilterRow.buttons(groups: Self.groups, needsYou: 0)
        #expect(some.map(\.id) == ["all", "needsYou", "projects", "machines", "add", "group:group:A/g1", "group:group:B/g2"],
                "a button per group after `+`, in the projection's order")
        #expect(some.suffix(2).map(\.title) == ["Release", "Frontend"])
        #expect(Set(some.map(\.id)).count == some.count, "one identity per button")
    }

    /// "Group matching projects across machines" off: no Projects button.
    @Test func projectsIsOfferedOnlyWhileProjectsAreGrouped() {
        let off = SidebarFilterRow.buttons(groups: Self.groups, needsYou: 0, projects: false)
        #expect(off.map(\.id) == ["all", "needsYou", "machines", "add", "group:group:A/g1", "group:group:B/g2"])
        #expect(SidebarFilterRow.buttons(groups: [], needsYou: 0, projects: true).map(\.id).contains("projects"))
    }

    @Test func theSelectedButtonIsTheWindowsFilter() {
        let buttons = SidebarFilterRow.buttons(groups: Self.groups, needsYou: 2)
        for filter in [SidebarFilter.all, .needsYou, .projects, .machines, .group("group:B/g2")] {
            let selected = buttons.filter { $0.isSelected(filter) }
            #expect(selected.map(\.kind) == [.filter(filter)], "exactly one button selected for \(filter.key)")
        }
        #expect(!buttons.contains { $0.kind == .add && $0.isSelected(.all) }, "`+` is never the selected one")
        #expect(buttons.filter { $0.isSelected(.group("group:A/gone")) }.isEmpty)
    }

    @Test func needsYouCountsTheAgentsWaiting() {
        #expect(SidebarFilterRow.buttons(groups: [], needsYou: 0)[1].count == nil, "no count while nobody waits")
        #expect(SidebarFilterRow.buttons(groups: [], needsYou: 3)[1].count == 3)
        #expect(SidebarFilterRow.buttons(groups: [], needsYou: 3).filter { $0.count != nil }.count == 1, "only Needs You counts")
    }

    @Test func anOfflineGroupIsMarked() {
        let b = SidebarFilterRow.buttons(groups: Self.groups, needsYou: 0)
        #expect(b.map(\.offline) == [false, false, false, false, false, false, true])
    }

    // MARK: Wrapping

    @Test func wrappingKeepsEveryButtonInOrder() {
        let widths: [CGFloat] = [30, 80, 64, 70, 24, 90, 40, 120]
        let lines = SidebarFilterRow.lines(widths: widths, maxWidth: 200, spacing: 6)
        #expect(lines.flatMap { $0 } == Array(widths.indices), "every button once, in order")
        #expect(lines == [[0, 1, 2], [3, 4, 5], [6, 7]])
        for line in lines {
            let used = line.map { widths[$0] }.reduce(0, +) + 6 * CGFloat(line.count - 1)
            #expect(used <= 200)
        }
    }

    @Test func aButtonWiderThanTheRowHasALineOfItsOwn() {
        let lines = SidebarFilterRow.lines(widths: [30, 500, 40], maxWidth: 200, spacing: 6)
        #expect(lines == [[0], [1], [2]], "the wide one is not dropped and does not take its neighbours")
        #expect(SidebarFilterRow.lines(widths: [500], maxWidth: 200, spacing: 6) == [[0]])
    }

    @Test func anUnboundedRowIsOneLine() {
        #expect(SidebarFilterRow.lines(widths: [30, 80, 64, 70, 24], maxWidth: .infinity, spacing: 6) == [[0, 1, 2, 3, 4]])
        #expect(SidebarFilterRow.lines(widths: [], maxWidth: 200, spacing: 6).isEmpty)
    }

    @Test func aFilterOrASearchIsANewListForTheCapsule() {
        let all = SidebarFilterRow.listKey(filter: .all, search: "")
        #expect(all == SidebarFilterRow.listKey(filter: .all, search: ""))
        #expect(all != SidebarFilterRow.listKey(filter: .machines, search: ""))
        #expect(all != SidebarFilterRow.listKey(filter: .all, search: "a"))
        #expect(SidebarFilterRow.listKey(filter: .group("g"), search: "x") != SidebarFilterRow.listKey(filter: .group("gx"), search: ""))
    }

    // MARK: Which row a line selects

    @Test func aNeedsYouLineSelectsItsAgentsRow() {
        let agent = SidebarRow(id: "agent:t2", kind: .agent, title: "claude", machineId: "A", terminalId: "t2")
        let ws = SidebarRow(id: "workspace:w1", kind: .workspace, title: "w1", machineId: "A", workspaceId: "w1")
        let entry = NeedsYouEntry(id: "needs/agent:t2", agentRowId: "agent:t2", workspace: WorkspaceRef(machineId: "A", workspaceId: "w1"),
                                  tabId: "tab2", paneId: "p3", title: "Fix tests · review", subtitle: "Claude needs you")
        let items = [
            SidebarItem(id: "needs/workspace:w1", kind: .needsYouHeader, section: .needsYou, depth: 0, text: "w1"),
            SidebarItem(id: "needs/agent:t2", kind: .needsYou, section: .needsYou, depth: 0, row: agent, needs: entry),
            SidebarItem(id: "workspace:w1", kind: .row, section: .group, depth: 0, row: ws, text: "Mac A"),
            SidebarItem(id: "unavailable:g", kind: .groupUnavailable, section: .group, depth: 0, count: 2),
        ]
        #expect(SidebarPick.row(items[1])?.id == "agent:t2", "the agent's row opens its workspace, tab and pane")
        #expect(SidebarPick.row(items[2])?.id == "workspace:w1")
        #expect(SidebarPick.row(items[0]) == nil && SidebarPick.row(items[3]) == nil, "headers and notes select nothing")
        #expect(SidebarPick.line(items, selectedRowId: "agent:t2") == "needs/agent:t2", "the selected agent shows on its Needs You line")
        #expect(SidebarPick.line(items, selectedRowId: "workspace:w1") == "workspace:w1")
        #expect(SidebarPick.line(items, selectedRowId: "workspace:other") == nil)
        #expect(SidebarPick.line(items, selectedRowId: nil) == nil)
        // The arrow keys step from the selected agent's line to the next selectable one.
        let next = SidebarItems.step(items, from: SidebarPick.line(items, selectedRowId: "agent:t2"), by: 1)
        #expect(next?.id == "workspace:w1")
    }
}
