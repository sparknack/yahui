import Foundation
import Testing
@testable import AppState

/// The Mac's Agents section in groups: Active, Done, Idle from the client library, Idle folded by
/// default, the row of the pane the user is on pinned to its group and place until the user leaves.
@Suite("Sidebar agent groups")
struct SidebarAgentGroupsTests {
    static func agent(_ t: String, _ state: String?, conversation: String? = nil) -> SidebarRow {
        SidebarRow(id: "agent:\(t)", kind: .agent, title: "codex", subtitle: "ws / 1", machineId: "A", terminalId: t,
                   status: state.map { SidebarRowStatus(state: $0, attention: ["blocked", "error", "done"].contains($0), terminalId: t) },
                   conversationTitle: conversation)
    }

    static func groups(_ g: [(SidebarAgentGroupKind, [String])]) -> [SidebarAgentGroupRow] {
        g.map { SidebarAgentGroupRow(kind: $0.0, agents: $0.1.map { "agent:\($0)" }) }
    }

    static let tree = SidebarTree(
        agents: [agent("a1", "working", conversation: "Fix the parser"), agent("d1", "done"), agent("d2", "done", conversation: " "),
                 agent("i1", "idle"), agent("i2", nil)],
        agentGroups: groups([(.active, ["a1"]), (.done, ["d1", "d2"]), (.idle, ["i1", "i2"])]))

    static func flat(_ tree: SidebarTree = tree, grouped: Bool = true, collapsed: Set<String> = [], search: SidebarSearch? = nil,
                     pin: SidebarAgentPin? = nil) -> [SidebarItem] {
        SidebarItems.flatten(tree, filter: .all, search: search, collapsed: collapsed, expandedUnplaced: [],
                             runtimes: { _ in [] }, unplaced: { _ in [:] }, agentGroups: grouped, agentPin: pin)
    }

    static func agentLines(_ items: [SidebarItem]) -> [String] {
        items.filter { $0.section == .agents }.map { i in
            i.kind == .agentGroup ? "\(i.id)\(i.expanded == true ? "" : " folded \(i.count ?? -1)")" : i.id
        }
    }

    @Test func theGroupsInOrderIdleFoldedByDefault() {
        #expect(Self.agentLines(Self.flat()) == [
            "section:agents",
            "agents:active", "agent:a1",
            "agents:done", "agent:d1", "agent:d2",
            "agents:idle folded 2",
        ])
        // A group without agents is not drawn.
        var t = Self.tree
        t.agentGroups = Self.groups([(.idle, ["a1", "d1", "d2", "i1", "i2"])])
        #expect(Self.agentLines(Self.flat(t)) == ["section:agents", "agents:idle folded 5"])
        // No agents: the empty row.
        #expect(Self.agentLines(Self.flat(SidebarTree())) == ["section:agents", "empty:agents"])
    }

    @Test func theIPadsAndIPhonesListStaysFlat() {
        let items = Self.flat(grouped: false)
        #expect(Self.agentLines(items) == ["section:agents", "agent:a1", "agent:d1", "agent:d2", "agent:i1", "agent:i2"])
        #expect(items.compactMap(\.row).allSatisfy { $0.title == "codex" }, "the flat list keeps the agent's name")
    }

    @Test func aRowIsTitledByItsConversationElseItsName() {
        let rows = Self.flat(collapsed: [SidebarAgentGroups.id(.idle)]).compactMap(\.row)
        #expect(rows.map(\.title) == ["Fix the parser", "codex", "codex", "codex", "codex"])
    }

    @Test @MainActor func theFoldsAreFlippedFromTheirDefaultsAndKept() {
        #expect(!SidebarAgentGroups.isOpen(.idle, flipped: []))
        #expect(SidebarAgentGroups.isOpen(.active, flipped: []) && SidebarAgentGroups.isOpen(.done, flipped: []))
        #expect(SidebarAgentGroups.isOpen(.idle, flipped: ["agents:idle"]))
        #expect(!SidebarAgentGroups.isOpen(.done, flipped: ["agents:done"]))
        #expect(Self.agentLines(Self.flat(collapsed: ["agents:idle", "agents:done"])) == [
            "section:agents", "agents:active", "agent:a1", "agents:done folded 2", "agents:idle", "agent:i1", "agent:i2",
        ])

        let storage = MemoryStorage()
        let store = SidebarStore(storage: storage)
        store.setAgentGroupOpen(.idle, true)
        store.setAgentGroupOpen(.active, false)
        store.pruneCollapsed()
        #expect(store.isAgentGroupOpen(.idle) && !store.isAgentGroupOpen(.active), "an empty tree forgets no group's fold")
        let again = SidebarStore(storage: storage)
        #expect(again.isAgentGroupOpen(.idle) && !again.isAgentGroupOpen(.active) && again.isAgentGroupOpen(.done))
        again.setAgentGroupOpen(.idle, false)
        #expect(!again.preferences.collapsed.contains("agents:idle"), "back to its default, nothing is stored")
    }

    /// The section's motion key (what the Mac's list animates by) changes when a row changes group, a group comes
    /// or goes, or a fold flips; not while the user's row is pinned (it is made of the groups only, not what rows draw).
    /// Before: a row that changed group took its new place in one frame.
    @Test func theSectionMovesWhenARowChangesGroupOrAFoldFlips() {
        let now = Self.groups([(.active, ["a1"]), (.done, ["d1", "d2"]), (.idle, ["i1"])])
        let key = SidebarAgentGroups.motionKey(now, pin: nil, flipped: [])
        #expect(key == ["agents:active", "agent:a1", "agents:done", "agent:d1", "agent:d2", "agents:idle:folded", "agent:i1"])
        // d1 seen: to Idle.
        let seen = Self.groups([(.active, ["a1"]), (.done, ["d2"]), (.idle, ["d1", "i1"])])
        #expect(SidebarAgentGroups.motionKey(seen, pin: nil, flipped: []) != key)
        // The user is on d1's pane: it keeps its place, nothing moves.
        let pin = SidebarAgentPin(rowId: "agent:d1", kind: .done, index: 0)
        #expect(SidebarAgentGroups.motionKey(seen, pin: pin, flipped: []) == key)
        // a1's turn ends: Active goes, Done gets it.
        let ended = Self.groups([(.done, ["a1", "d1", "d2"]), (.idle, ["i1"])])
        #expect(SidebarAgentGroups.motionKey(ended, pin: nil, flipped: []) != key)
        // Idle opened by its header.
        #expect(SidebarAgentGroups.motionKey(now, pin: nil, flipped: [SidebarAgentGroups.id(.idle)]) != key)
    }

    @Test func theHeaderCountsOnlyWhenFolded() {
        let items = Self.flat()
        let header = { (k: SidebarAgentGroupKind) in items.first { $0.agentGroup == k }! }
        #expect(SidebarAgentGroups.headerNumber(header(.idle)) == 2)
        #expect(SidebarAgentGroups.headerNumber(header(.done)) == nil)
        #expect(SidebarAgentGroups.headerNumber(header(.active)) == nil)
    }

    @Test func aSearchOpensTheGroupsAndKeepsTheHeadersOfWhatItFinds() {
        #expect(Self.agentLines(Self.flat(search: SidebarSearch(rows: ["agent:a1"]))) == ["section:agents", "agents:active", "agent:a1"])
        // Folded Idle is opened for the search.
        #expect(Self.agentLines(Self.flat(search: SidebarSearch(rows: ["agent:i2"]))) == ["section:agents", "agents:idle", "agent:i2"])
    }

    @Test func theCaptionSaysWhereAndOnlyWhatABlockedAgentWaitsFor() {
        let where_ = "ws / 1"
        func caption(_ state: String) -> String? {
            SidebarCaption.of(Self.agent("x", state), showAgentStatus: true, everyState: false)
        }
        #expect(caption("working") == where_)
        #expect(caption("done") == where_)
        #expect(caption("idle") == where_)
        #expect(caption("blocked") == "\(where_) · \(L10n.t("status.caption.blocked"))")
        #expect(SidebarCaption.of(Self.agent("x", "working"), showAgentStatus: true) != where_, "the iPad keeps the state word")
    }

    @Test func noDotOnlyTheBlockedLookAndTheMutedGlyph() {
        #expect(!SidebarAgentGroups.drawsMark(StatusMark(state: .done, attention: 1)))
        #expect(!SidebarAgentGroups.drawsMark(StatusMark(state: .working, attention: 0)))
        #expect(!SidebarAgentGroups.drawsMark(StatusMark(state: .idle, attention: 0)))
        #expect(!SidebarAgentGroups.drawsMark(nil))
        #expect(SidebarAgentGroups.drawsMark(StatusMark(state: .blocked, attention: 1)))
        #expect(SidebarAgentGroups.drawsMark(StatusMark(state: .error, attention: 1)))
        #expect(SidebarAgentGroups.drawsMark(StatusMark(state: .idle, attention: 0, muted: true)))
    }

    // MARK: The pinned row

    static let before = groups([(.active, ["a1"]), (.done, ["d1", "d2"]), (.idle, ["i1", "i2"])])

    /// Arrives at `row` in `before`, the client then gives `after`: the groups while the user stays, and after
    /// the user left.
    static func visit(_ row: String, after: [SidebarAgentGroupRow]) -> (staying: [SidebarAgentGroupRow], left: [SidebarAgentGroupRow]) {
        let pin = SidebarAgentGroups.pin(nil, shownRow: "agent:\(row)", groups: before)
        let still = SidebarAgentGroups.pin(pin, shownRow: "agent:\(row)", groups: after)
        #expect(still == pin, "the pin holds while the user stays")
        let gone = SidebarAgentGroups.pin(still, shownRow: nil, groups: after)
        return (SidebarAgentGroups.pinned(after, still), SidebarAgentGroups.pinned(after, gone))
    }

    @Test func aDoneRowOpenedStaysInDoneAtItsPlaceUntilTheUserLeaves() {
        // Seen: the client puts it in Idle, newest first.
        let after = Self.groups([(.active, ["a1"]), (.done, ["d1"]), (.idle, ["d2", "i1", "i2"])])
        let v = Self.visit("d2", after: after)
        #expect(v.staying == Self.before)
        #expect(v.left == after)
    }

    @Test func anInterruptedActiveRowStaysInActiveUntilTheUserLeavesThenIdle() {
        let after = Self.groups([(.done, ["d1", "d2"]), (.idle, ["a1", "i1", "i2"])])
        let v = Self.visit("a1", after: after)
        #expect(v.staying == Self.before, "Active comes back for its one pinned row")
        #expect(v.left == after)
    }

    @Test func anActiveRowWhoseTurnEndsWhileWatchedStaysInActiveThenIdle() {
        // The turn ends (done), the user is there, so it is seen at once: idle.
        let done = Self.groups([(.done, ["a1", "d1", "d2"]), (.idle, ["i1", "i2"])])
        let seen = Self.groups([(.done, ["d1", "d2"]), (.idle, ["a1", "i1", "i2"])])
        let pin = SidebarAgentGroups.pin(nil, shownRow: "agent:a1", groups: Self.before)
        #expect(SidebarAgentGroups.pinned(done, pin) == Self.before)
        #expect(SidebarAgentGroups.pinned(seen, pin) == Self.before)
        #expect(SidebarAgentGroups.pinned(seen, SidebarAgentGroups.pin(pin, shownRow: nil, groups: seen)) == seen)
    }

    @Test func anIdleRowTheUserSendsInStaysInIdleThenActiveIfItStillRuns() {
        let after = Self.groups([(.active, ["i2", "a1"]), (.done, ["d1", "d2"]), (.idle, ["i1"])])
        let v = Self.visit("i2", after: after)
        #expect(v.staying == Self.before)
        #expect(v.left == after)
        // Folded Idle stays folded; the pinned row is in it, not drawn.
        let t = SidebarTree(agents: Self.tree.agents, agentGroups: after)
        let pin = SidebarAgentGroups.pin(nil, shownRow: "agent:i2", groups: Self.before)
        #expect(Self.agentLines(Self.flat(t, pin: pin)) == [
            "section:agents", "agents:active", "agent:a1", "agents:done", "agent:d1", "agent:d2", "agents:idle folded 2",
        ])
    }

    @Test func thePinnedRowKeepsItsPlaceWhileOthersMove() {
        let pin = SidebarAgentGroups.pin(nil, shownRow: "agent:d2", groups: Self.before)
        let after = Self.groups([(.active, ["a1"]), (.done, ["d3", "d2", "d1"]), (.idle, ["i1", "i2"])])
        #expect(SidebarAgentGroups.pinned(after, pin)[1].agents == ["agent:d3", "agent:d2", "agent:d1"])
        let reordered = Self.groups([(.active, ["a1"]), (.done, ["d2", "d1", "d3"]), (.idle, ["i1", "i2"])])
        #expect(SidebarAgentGroups.pinned(reordered, pin)[1].agents == ["agent:d1", "agent:d2", "agent:d3"])
    }

    @Test func openingASecondRowReleasesTheFirstToItsStatesGroup() {
        let first = SidebarAgentGroups.pin(nil, shownRow: "agent:d2", groups: Self.before)
        let after = Self.groups([(.active, ["a1"]), (.done, ["d1"]), (.idle, ["d2", "i1", "i2"])])
        let second = SidebarAgentGroups.pin(first, shownRow: "agent:d1", groups: after)
        #expect(second == SidebarAgentPin(rowId: "agent:d1", kind: .done, index: 0))
        #expect(SidebarAgentGroups.pinned(after, second) == after, "the first goes to Idle, the second stays in Done")
    }
}
