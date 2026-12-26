import AppState
import CoreGraphics
import Testing
@testable import ShellUI

/// The sidebar's filter row and the lines it picks (docs/01-overview/01.08 › Mac sidebar): the
/// strip's segments in order, which one is selected, the Needs You count, the capsule's place, the
/// groups' buttons (only while offered) and their wrapping, and which row a line selects. The look is checked by real clicks, not here.
@Suite("Sidebar filter row")
struct SidebarFilterBarTests {
    static let groups = [
        SidebarGroupRow(id: "group:A/g1", groupId: "g1", storeMachineId: "A", name: "Release"),
        SidebarGroupRow(id: "group:B/g2", groupId: "g2", storeMachineId: "B", name: "Frontend", editable: false, offline: true),
    ]

    @Test func theStripIsAllRecentNeedsYou() {
        let strip = SidebarFilterRow.segments(needsYou: 0)
        #expect(strip.map(\.id) == ["all", "recent", "needsYou"])
        #expect(strip.map(\.kind) == [.filter(.all), .filter(.recent), .filter(.needsYou)])
        #expect(strip.map(\.title) == ["All", "Recent", "Needs You"])
        #expect(!strip.contains { $0.kind == .add }, "no `+` in the strip")
    }

    /// Workspace Groups not offered: no line under the strip, whatever groups there are. Offered: `+`, then a
    /// button per group in the projection's order.
    @Test func groupButtonsOnlyWhileGroupsAreOffered() {
        #expect(SidebarFilterRow.groupButtons(groups: Self.groups, offered: false).isEmpty)
        let some = SidebarFilterRow.groupButtons(groups: Self.groups, offered: true)
        #expect(some.map(\.id) == ["add", "group:group:A/g1", "group:group:B/g2"])
        #expect(some.suffix(2).map(\.title) == ["Release", "Frontend"])
        #expect(some.map(\.offline) == [false, false, true], "an offline group is marked")
        #expect(SidebarFilterRow.groupButtons(groups: [], offered: true).map(\.kind) == [.add])
    }

    @Test func theSelectedSegmentIsTheWindowsFilter() {
        let strip = SidebarFilterRow.segments(needsYou: 2)
        for filter in SidebarFilter.row {
            #expect(strip.filter { $0.isSelected(filter) }.map(\.kind) == [.filter(filter)], "exactly one for \(filter.key)")
        }
        #expect(strip.filter { $0.isSelected(.group("group:A/g1")) }.isEmpty, "a group's list: no segment")
    }

    @Test func needsYouCountsTheAgentsWaiting() {
        #expect(SidebarFilterRow.segments(needsYou: 0)[2].count == nil, "no count while nobody waits")
        #expect(SidebarFilterRow.segments(needsYou: 3)[2].count == 3)
        #expect(SidebarFilterRow.segments(needsYou: 3).filter { $0.count != nil }.count == 1, "only Needs You counts")
    }

    /// The capsule lies on the chosen third of the strip, inset on every side; none without a chosen segment or
    /// before the strip has a width.
    @Test func theCapsuleIsOnTheChosenSegment() {
        #expect(SidebarFilterRow.capsule(index: 0, count: 3, width: 240, height: 24, inset: 2) == CGRect(x: 2, y: 2, width: 76, height: 20))
        #expect(SidebarFilterRow.capsule(index: 2, count: 3, width: 240, height: 24, inset: 2) == CGRect(x: 162, y: 2, width: 76, height: 20))
        #expect(SidebarFilterRow.capsule(index: nil, count: 3, width: 240, height: 24, inset: 2) == nil)
        #expect(SidebarFilterRow.capsule(index: 3, count: 3, width: 240, height: 24, inset: 2) == nil)
        #expect(SidebarFilterRow.capsule(index: 0, count: 3, width: 0, height: 24, inset: 2) == nil)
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
        #expect(all != SidebarFilterRow.listKey(filter: .recent, search: ""))
        #expect(all != SidebarFilterRow.listKey(filter: .all, search: "a"))
        #expect(SidebarFilterRow.listKey(filter: .group("g"), search: "x") != SidebarFilterRow.listKey(filter: .group("gx"), search: ""))
    }

    // MARK: Which row a line selects

    @Test func anAgentGroupsRowSelectsItsAgent() {
        let agent = SidebarRow(id: "agent:t2", kind: .agent, title: "claude", machineId: "A", terminalId: "t2")
        let ws = SidebarRow(id: "workspace:w1", kind: .workspace, title: "w1", machineId: "A", workspaceId: "w1")
        let items = [
            SidebarItem(id: "agents:active", kind: .agentGroup, section: .agents, depth: 0, expanded: true, count: 1, agentGroup: .active),
            SidebarItem(id: "agent:t2", kind: .row, section: .agents, depth: 0, row: agent),
            SidebarItem(id: "workspace:w1", kind: .row, section: .group, depth: 0, row: ws, text: "Mac A"),
            SidebarItem(id: "unavailable:g", kind: .groupUnavailable, section: .group, depth: 0, count: 2),
        ]
        #expect(SidebarPick.row(items[1])?.id == "agent:t2", "the agent's row opens its workspace, tab and pane")
        #expect(SidebarPick.row(items[2])?.id == "workspace:w1")
        #expect(SidebarPick.row(items[0]) == nil && SidebarPick.row(items[3]) == nil, "headers and notes select nothing")
        #expect(SidebarPick.line(items, selectedRowId: "agent:t2") == "agent:t2", "the selected agent shows on its row")
        #expect(SidebarPick.line(items, selectedRowId: "workspace:w1") == "workspace:w1")
        #expect(SidebarPick.line(items, selectedRowId: "workspace:other") == nil)
        #expect(SidebarPick.line(items, selectedRowId: nil) == nil)
        // The arrow keys step from the selected agent's line to the next selectable one.
        let next = SidebarItems.step(items, from: SidebarPick.line(items, selectedRowId: "agent:t2"), by: 1)
        #expect(next?.id == "workspace:w1")
    }
}
