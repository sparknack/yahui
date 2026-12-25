import Foundation
import Testing
@testable import AppState

/// Next / Previous Workspace held on their modifiers (`WorkspaceStepping`), one test per rule, and the row the
/// sidebar's capsule takes under Needs You.
@Suite("Workspace stepping") @MainActor
struct WorkspaceSteppingTests {
    static let order = ["w1", "w2", "w3", "w4"].map { WorkspaceRef(machineId: "m1", workspaceId: $0) }
    static func ws(_ n: Int) -> WorkspaceRef { order[n - 1] }
    static let held: KeyChord.Modifiers = [.option, .command]

    /// Rule 1: a step key with its modifiers held starts a pending switch to the next or previous workspace (wrapping);
    /// further steps, either direction, move the target from the pending one.
    @Test func aStepWithItsModifiersHeldStartsAPendingSwitchAndFurtherStepsMoveIt() {
        var s = WorkspaceStepping()
        #expect(s.step(1, modifiers: Self.held, order: Self.order, current: Self.ws(1)) == nil)
        #expect(s.target == Self.ws(2))
        _ = s.step(1, modifiers: Self.held, order: Self.order, current: Self.ws(1))
        _ = s.step(1, modifiers: Self.held, order: Self.order, current: Self.ws(1))
        #expect(s.target == Self.ws(4), "each step (a key repeat too) from the pending target")
        _ = s.step(1, modifiers: Self.held, order: Self.order, current: Self.ws(1))
        #expect(s.target == Self.ws(1), "wraps")
        _ = s.step(-1, modifiers: Self.held, order: Self.order, current: Self.ws(1))
        #expect(s.target == Self.ws(4), "back the other way")
        var back = WorkspaceStepping()
        _ = back.step(-1, modifiers: Self.held, order: Self.order, current: Self.ws(1))
        #expect(back.target == Self.ws(4), "Previous from the first wraps to the last")
    }

    /// Rule 2: while pending the window stays with the current workspace and nothing is sent to a hub.
    @Test func whilePendingTheWindowStaysAndNothingIsSent() {
        let c = Fixture.client()
        let m = AppModel(storage: MemoryStorage())
        m.attach(c)
        m.flushNow()
        m.select(rowId: "n-w1")
        let w1 = WorkspaceRef(machineId: "m1", workspaceId: "w1"), w2 = WorkspaceRef(machineId: "m1", workspaceId: "w2")
        m.stepWorkspace(1, modifiers: Self.held)
        #expect(m.workspaceStepping.target == w2)
        #expect(m.window.selectedWorkspace == w1 && m.window.selectedRowId == "n-w1")
        #expect(c.submits.isEmpty)
        m.workspaceStepModifiers([.option, .command, .shift])
        #expect(m.window.selectedWorkspace == w1, "more modifiers held: still pending")
    }

    /// Rule 3: the switch is made once the held modifiers no longer contain the last step's chord's; a target equal to
    /// the current workspace switches nothing.
    @Test func theSwitchIsMadeWhenTheModifiersAreLetGo() {
        var s = WorkspaceStepping()
        _ = s.step(1, modifiers: Self.held, order: Self.order, current: Self.ws(1))
        #expect(s.modifiersChanged([.option, .command], current: Self.ws(1)) == nil)
        #expect(s.modifiersChanged([.command], current: Self.ws(1)) == Self.ws(2), "⌥ let go")
        #expect(s.pending == nil)
        _ = s.step(1, modifiers: Self.held, order: Self.order, current: Self.ws(1))
        _ = s.step(-1, modifiers: Self.held, order: Self.order, current: Self.ws(1))
        #expect(s.modifiersChanged([], current: Self.ws(1)) == nil, "back on the current one: nothing to select")
        #expect(s.pending == nil)
        // The last step's chord counts (Next re-recorded on ⌃]): ⌥⌘ still held, ⌃ let go.
        _ = s.step(1, modifiers: Self.held, order: Self.order, current: Self.ws(1))
        _ = s.step(1, modifiers: [.control], order: Self.order, current: Self.ws(1))
        #expect(s.modifiersChanged([.control], current: Self.ws(1)) == nil)
        #expect(s.modifiersChanged([.option, .command], current: Self.ws(1)) == Self.ws(3))
    }

    /// Rule 4: Escape, the app or window inactive, a mouse down: cancelled, nothing switched.
    @Test func aCancelSwitchesNothing() {
        let m = NeedsYouListTests.model()
        m.select(rowId: "n-w1")
        m.stepWorkspace(1, modifiers: Self.held)
        #expect(m.cancelWorkspaceStep())
        #expect(m.workspaceStepping.pending == nil)
        m.workspaceStepModifiers([])
        #expect(m.window.selectedWorkspace?.workspaceId == "w1")
        #expect(!m.cancelWorkspaceStep(), "nothing pending")
    }

    /// Rule 5: another command's key while pending makes the switch first.
    @Test func anotherCommandMakesTheSwitchFirst() {
        let m = NeedsYouListTests.model()
        m.select(rowId: "n-w1")
        m.stepWorkspace(1, modifiers: Self.held)
        m.commitWorkspaceStep()
        #expect(m.window.selectedWorkspace?.workspaceId == "w2" && m.workspaceStepping.pending == nil)
    }

    /// Rule 6: a step with no modifier held switches at once.
    @Test func aStepWithoutModifiersSwitchesAtOnce() {
        var s = WorkspaceStepping()
        #expect(s.step(1, modifiers: [], order: Self.order, current: Self.ws(2)) == Self.ws(3))
        #expect(s.pending == nil)
        let m = NeedsYouListTests.model()
        m.select(rowId: "n-w1")
        m.stepWorkspace(1, modifiers: [])
        #expect(m.window.selectedWorkspace?.workspaceId == "w2")
    }

    /// Rule 7: the capsule lifts onto the target's line, else its nearest drawn ancestor's (a folded header); none in a
    /// list that draws neither (Needs You). Nothing is unfolded.
    @Test func theCapsuleLiftsOntoTheTargetOrItsFoldedHeader() {
        let m = NeedsYouListTests.model()
        let w2 = WorkspaceRef(machineId: "m1", workspaceId: "w2")
        let tree = m.sidebar.shape
        #expect(WorkspaceStepping.liftedLine(m.sidebarItems(filter: .all, search: ""), target: w2, tree: tree) == "n-w2")
        m.sidebar.setCollapsed("n-m1", true)
        #expect(WorkspaceStepping.liftedLine(m.sidebarItems(filter: .all, search: ""), target: w2, tree: tree) == "n-m1")
        #expect(m.sidebar.isCollapsed("n-m1"), "still folded")
        #expect(WorkspaceStepping.liftedLine(m.sidebarItems(filter: .needsYou, search: ""), target: w2, tree: tree) == nil)
    }

    /// Rule 8: the collapsed sidebar's panel shows while a switch is pending.
    @Test func theCollapsedSidebarsPanelShowsWhilePending() {
        #expect(SidebarPeek.panelShown(visible: false, stepping: true))
        #expect(!SidebarPeek.panelShown(visible: false, stepping: false))
        #expect(SidebarPeek.panelShown(visible: true, stepping: false))
    }

    /// Needs You's own list: the capsule is on the agent of the window's focused pane and moves with the focus to
    /// another pane, tab or workspace; none when that pane runs no agent. Other filters and a search: the selected row.
    /// Before: the selected row under every filter (none of Needs You's rows when a workspace was selected).
    @Test func underNeedsYouTheCapsuleFollowsTheFocusedPanesAgent() {
        let m = NeedsYouListTests.model()
        m.select(rowId: "n-w1")
        m.window.selectTab("t1", in: "w1")
        m.window.focusPane("p2", in: "t1")
        #expect(m.capsuleRowId(filter: .needsYou, searching: false) == "n-a2")
        m.window.focusPane("p1", in: "t1")
        #expect(m.capsuleRowId(filter: .needsYou, searching: false) == "n-a1", "another pane")
        m.window.selectTab("t2", in: "w1")
        #expect(m.capsuleRowId(filter: .needsYou, searching: false) == "n-a3", "another tab")
        m.select(rowId: "n-w2")
        #expect(m.capsuleRowId(filter: .needsYou, searching: false) == nil, "a pane without an agent")
        #expect(m.capsuleRowId(filter: .all, searching: false) == "n-w2")
        #expect(m.capsuleRowId(filter: .machines, searching: false) == "n-w2")
        #expect(m.capsuleRowId(filter: .needsYou, searching: true) == "n-w2", "a search's list")
    }
}
