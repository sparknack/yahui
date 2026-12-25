import Foundation
import Testing
@testable import AppState

/// Needs You's agent groups: Active, Done, Idle from the client library, Idle folded by default, the agents waiting
/// on the user first in each, the row of the pane the user is on pinned to its group and place until the user leaves.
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

    static func flat(_ tree: SidebarTree = tree, collapsed: Set<String> = [], search: SidebarSearch? = nil,
                     waiting: Set<String> = [], pin: SidebarAgentPin? = nil) -> [SidebarItem] {
        SidebarItems.flatten(tree, filter: .needsYou, search: search, collapsed: collapsed, expandedUnplaced: [],
                             runtimes: { _ in [] }, unplaced: { _ in [:] }, waiting: waiting, agentPin: pin)
    }

    static func agentLines(_ items: [SidebarItem]) -> [String] {
        items.filter { $0.section == .agents }.map { i in
            i.kind == .agentGroup ? "\(i.id)\(i.expanded == true ? "" : " folded \(i.count ?? -1)")" : i.id
        }
    }

    @Test func theGroupsInOrderIdleFoldedByDefault() {
        #expect(Self.agentLines(Self.flat()) == [
            "agents:active", "agent:a1",
            "agents:done", "agent:d1", "agent:d2",
            "agents:idle folded 2",
        ])
        // A group without agents is not drawn.
        var t = Self.tree
        t.agentGroups = Self.groups([(.idle, ["a1", "d1", "d2", "i1", "i2"])])
        #expect(Self.agentLines(Self.flat(t)) == ["agents:idle folded 5"])
        // No agents: the empty row.
        #expect(Self.agentLines(Self.flat(SidebarTree())) == ["empty:agents"])
    }

    /// The projection the lists draw (`lists`): each group's fold and all its rows, also folded, titled and without
    /// children.
    @Test func theListsGiveEachGroupsFoldAndRows() {
        let l = SidebarAgentGroups.lists(Self.tree, waiting: ["agent:d2"], pin: nil, flipped: [])
        #expect(l.map(\.kind) == [.active, .done, .idle] && l.map(\.open) == [true, true, false])
        #expect(l.map { $0.rows.map(\.id) } == [["agent:a1"], ["agent:d2", "agent:d1"], ["agent:i1", "agent:i2"]])
        #expect(l[0].rows[0].title == "Fix the parser" && l[1].rows[0].title == "codex", "a blank conversation title: the name")
    }

    /// In each group the agents waiting on the user first, the others after them in the client's order; the pinned
    /// row keeps its place (taken as drawn), so a wait never moves it from under the pointer.
    @Test func theWaitingAgentsComeFirstInEachGroupButThePinnedRowStays() {
        let g = Self.groups([(.active, ["a1", "a2", "a3"]), (.idle, ["i1", "i2"])])
        let w: Set<String> = ["agent:a3", "agent:i2"]
        #expect(SidebarAgentGroups.waitingFirst(g, w) == Self.groups([(.active, ["a3", "a1", "a2"]), (.idle, ["i2", "i1"])]))
        #expect(SidebarAgentGroups.waitingFirst(g, []) == g)
        // The user is on a1, drawn second; a2 then waits too: the waiting a2 and a3 go first, in the client's order,
        // and the pinned a1 stays second, between them.
        let pin = SidebarAgentGroups.pin(nil, shownRow: "agent:a1", groups: SidebarAgentGroups.waitingFirst(g, w))
        #expect(pin == SidebarAgentPin(rowId: "agent:a1", kind: .active, index: 1))
        #expect(SidebarAgentGroups.drawn(g, waiting: w.union(["agent:a2"]), pin: pin)[0].agents == ["agent:a2", "agent:a1", "agent:a3"])
        // Through the list's lines.
        var t = Self.tree
        t.agentGroups = Self.groups([(.done, ["d1", "d2"])])
        #expect(Self.agentLines(Self.flat(t, waiting: ["agent:d2"])) == ["agents:done", "agent:d2", "agent:d1"])
        // A row's wait moves it: the motion key says so.
        #expect(SidebarAgentGroups.motionKey(g, pin: nil, flipped: [], waiting: w) != SidebarAgentGroups.motionKey(g, pin: nil, flipped: []))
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
            "agents:active", "agent:a1", "agents:done folded 2", "agents:idle", "agent:i1", "agent:i2",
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

    /// The groups' motion key (what the Mac's list animates by) changes when a row changes group, a group comes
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
            "agents:active", "agent:a1", "agents:done", "agent:d1", "agent:d2", "agents:idle folded 2",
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
