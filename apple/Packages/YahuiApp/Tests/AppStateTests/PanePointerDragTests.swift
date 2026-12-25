import CoreGraphics
import Foundation
import Testing
@testable import AppState

private typealias P = PanePointerDrag.Preview

/// A pane dragged by its header with a pointer: what a release where the pointer is does, or why it is
/// refused, a rest on a tab opening it, and the window going back to the tab the drag began in when it
/// sends nothing.
@Suite("Pane pointer drag") @MainActor
struct PanePointerDragTests {
    // The window's space: the tab row's capsules t1 and t2 and ＋; t1's plates p1 | p2, t2's plate p3.
    static let tabs: [String: CGRect] = ["t1": CGRect(x: 100, y: 10, width: 100, height: 30),
                                         "t2": CGRect(x: 200, y: 10, width: 100, height: 30)]
    static let newTab = CGRect(x: 310, y: 10, width: 30, height: 30)
    static let t1Plates: [String: CGRect] = ["p1": CGRect(x: 0, y: 50, width: 400, height: 300),
                                             "p2": CGRect(x: 400, y: 50, width: 400, height: 300)]
    static let t2Plates: [String: CGRect] = ["p3": CGRect(x: 0, y: 50, width: 800, height: 300)]
    static let onT1 = CGPoint(x: 150, y: 25), onT2 = CGPoint(x: 250, y: 25), onNewTab = CGPoint(x: 325, y: 25)

    /// The window shows t1 of w1, and a drag of `pane` began on its header.
    func dragging(_ c: FakeClient, _ pane: String = "p1", springs: Bool = true) async -> (AppModel, PanePointerDrag) {
        let m = await startedModel(c)
        m.select(rowId: "n-w1")
        m.window.selectTab("t1", in: "w1")
        let d = PanePointerDrag()
        d.tabFrames = { Self.tabs }
        d.newTabFrame = { Self.newTab }
        d.springDelay = .milliseconds(20)
        d.show(Self.t1Plates, of: "t1")
        d.begin(pane, model: m, at: CGPoint(x: 50, y: 60), springs: springs)
        return (m, d)
    }

    /// Rests on t2 until it opens (the grid then draws its plate).
    func springToT2(_ m: AppModel, _ d: PanePointerDrag) async {
        d.moved(to: Self.onT2)
        await settle { m.displayedTab?.id == "t2" }
        d.show(Self.t2Plates, of: "t2")
    }

    @Test func aRestOnAnotherTabOpensItAndADropOnItsPlateStaysThere() async {
        let c = managedClient()
        let (m, d) = await dragging(c)
        d.moved(to: Self.onT2)
        #expect(d.preview == P(outcome: .tab("t2"), rect: Self.tabs["t2"]!), "on its capsule: into that tab")
        await settle { m.displayedTab?.id == "t2" }
        #expect(m.displayedTab?.id == "t2" && m.window.sprangOpen && d.paneId == "p1", "opened; the drag goes on")
        d.show(Self.t2Plates, of: "t2")
        d.moved(to: CGPoint(x: 700, y: 200))
        #expect(d.preview == P(outcome: .beside(tabId: "t2", paneId: "p3", direction: .right), rect: CGRect(x: 400, y: 50, width: 400, height: 300)),
                "another tab on Herdr: right or below; the half the pane takes")
        #expect(d.release(at: CGPoint(x: 700, y: 200)))
        await settle { !c.submits.isEmpty }
        #expect(c.submits.map(\.input) == [#"{"destination":{"beside_pane_id":"p3","direction":"right","tab_id":"t2"},"pane_id":"p1"}"#])
        #expect(m.displayedTab?.id == "t2" && !m.window.sprangOpen, "a drop taken: the window stays")
        #expect(d.paneId == nil && d.preview == nil)
    }

    @Test func aReleaseOverNothingAfterASpringGoesBackAndSendsNothing() async {
        let c = managedClient()
        let (m, d) = await dragging(c)
        await springToT2(m, d)
        d.moved(to: CGPoint(x: 900, y: 600))
        #expect(d.preview == nil)
        #expect(!d.release(at: CGPoint(x: 900, y: 600)))
        #expect(m.displayedTab?.id == "t1" && !m.window.sprangOpen, "the tab the drag began in")
        try? await Task.sleep(for: .milliseconds(40))
        #expect(c.submits.isEmpty)
    }

    @Test func aCancelAfterASpringGoesBack() async {
        let c = managedClient()
        let (m, d) = await dragging(c)
        await springToT2(m, d)
        d.cancel()
        #expect(m.displayedTab?.id == "t1" && d.paneId == nil && d.preview == nil)
        try? await Task.sleep(for: .milliseconds(40))
        #expect(c.submits.isEmpty && m.displayedTab?.id == "t1")
    }

    @Test func afterASpringTheOpenTabTakesThePaneAndItsOwnTabOpensAgain() async {
        let c = managedClient()
        let (m, d) = await dragging(c)
        await springToT2(m, d)
        #expect(d.preview?.outcome == .tab("t2"), "the open tab's capsule: into it (not the pane's tab)")
        d.moved(to: Self.onT1)
        #expect(d.preview == nil, "its own tab: home")
        await settle { m.displayedTab?.id == "t1" }
        #expect(m.displayedTab?.id == "t1", "resting there opens it again")
        #expect(!d.release(at: Self.onT1))
        #expect(m.displayedTab?.id == "t1" && !m.window.sprangOpen)
    }

    @Test func onlyARestOnATabNotShownOpensIt() async {
        let (m, d) = await dragging(managedClient())
        d.moved(to: Self.onT1)
        try? await Task.sleep(for: .milliseconds(60))
        #expect(!m.window.sprangOpen, "a rest on the shown tab opens nothing")
        d.moved(to: Self.onT2)
        d.moved(to: CGPoint(x: 50, y: 60))
        try? await Task.sleep(for: .milliseconds(60))
        #expect(m.displayedTab?.id == "t1" && !m.window.sprangOpen, "t2 was left before the delay")
        d.cancel()
    }

    @Test func aDragTheWindowDoesNotTrackOpensNoTab() async {
        let c = managedClient()
        let (m, d) = await dragging(c, springs: false)
        d.moved(to: Self.onT2)
        try? await Task.sleep(for: .milliseconds(60))
        #expect(m.displayedTab?.id == "t1")
        #expect(d.release(at: Self.onT2), "let go on the capsule: into that tab")
        await settle { !c.submits.isEmpty }
        #expect(c.submits.map(\.input) == [#"{"destination":{"tab_id":"t2"},"pane_id":"p1"}"#])
    }

    @Test func platesOfATabNoLongerShownAreNoTarget() async {
        let c = managedClient()
        let (m, d) = await dragging(c)
        d.moved(to: Self.onT2)
        await settle { m.displayedTab?.id == "t2" }
        // t2 is shown, the grid has not drawn it yet: t1's plates are gone.
        d.moved(to: CGPoint(x: 600, y: 200))
        #expect(d.preview == nil)
        #expect(!d.release(at: CGPoint(x: 600, y: 200)))
        try? await Task.sleep(for: .milliseconds(40))
        #expect(c.submits.isEmpty)
    }

    @Test func overAPlateOfItsOwnTabOnlyWhatIsOfferedAndNotItsHome() async {
        let c = managedClient(extra: ["pane.move:composed_same_tab"])
        let (m, d) = await dragging(c)
        m.preferences.setPaneDrop(.sameTabRightDown, false)
        d.moved(to: CGPoint(x: 790, y: 200))
        #expect(d.preview == P(outcome: .swap("p2"), rect: Self.t1Plates["p2"]!), "Herdr, setting off: a swap takes the whole plate")
        d.moved(to: CGPoint(x: 200, y: 200))
        #expect(d.preview == nil, "its own plate")
        m.preferences.setPaneDrop(.sameTabRightDown, true)
        d.moved(to: CGPoint(x: 790, y: 200))
        #expect(d.preview == P(outcome: .beside(tabId: "t1", paneId: "p2", direction: .right), rect: CGRect(x: 600, y: 50, width: 200, height: 300)))
        d.moved(to: CGPoint(x: 410, y: 200))
        #expect(d.preview == P(outcome: .beside(tabId: "t1", paneId: "p2", direction: .down), rect: CGRect(x: 400, y: 200, width: 400, height: 150)),
                "left is not offered: the nearest offered side")
        d.cancel()

        let (m2, d2) = await dragging(managedClient(extra: ["pane.move:composed_same_tab"]), "p2")
        m2.preferences.setPaneDrop(.sameTabRightDown, true)
        d2.moved(to: CGPoint(x: 390, y: 200))
        #expect(d2.preview == nil, "p2 already sits right of p1: home")
        #expect(!d2.release(at: CGPoint(x: 390, y: 200)))
    }

    @Test func aReleaseSendsItsCommandOnce() async {
        let c = managedClient()
        let (m, d) = await dragging(c)
        #expect(d.release(at: CGPoint(x: 600, y: 200)))
        #expect(!d.release(at: CGPoint(x: 600, y: 200)), "the drag is over")
        await settle { !c.submits.isEmpty }
        try? await Task.sleep(for: .milliseconds(20))
        #expect(c.submits.map(\.input) == [#"{"pane_id":"p1","with_pane_id":"p2"}"#])
        #expect(m.displayedTab?.id == "t1")
    }

    @Test func newTabTakesThePaneIntoANewTabOfItsWorkspace() async {
        let c = managedClient()
        let (m, d) = await dragging(c)
        d.moved(to: Self.onNewTab)
        #expect(d.preview == P(outcome: .newTab, rect: Self.newTab), "drawn as a tab is")
        try? await Task.sleep(for: .milliseconds(60))
        #expect(m.displayedTab?.id == "t1" && !m.window.sprangOpen, "＋ opens nothing")
        #expect(d.release(at: Self.onNewTab))
        await settle { !c.submits.isEmpty }
        #expect(c.submits.map(\.input) == [#"{"destination":{"new_tab_in":"w1"},"pane_id":"p1"}"#])
    }

    @Test func withoutPaneMoveNeitherATabNorNewTabIsATarget() async {
        let c = managedClient { $0.runtimes[0].capabilities.removeAll { $0 == "pane.move" } }
        let (m, d) = await dragging(c, springs: false)
        d.moved(to: Self.onT2)
        #expect(d.preview == nil, "the runtime has no pane.move: nothing is drawn")
        d.moved(to: Self.onNewTab)
        #expect(d.preview == nil)
        d.moved(to: CGPoint(x: 600, y: 200))
        #expect(d.preview?.outcome == .swap("p2"), "a swap is still offered")
        #expect(!d.release(at: Self.onNewTab))
        try? await Task.sleep(for: .milliseconds(40))
        #expect(c.submits.isEmpty && m.displayedTab?.id == "t1")
    }

    @Test func outOfATabZoomedInHerdrEachMoveIsRefusedWithItsReason() async {
        // t1 (p1 | p2) zoomed on p1: Herdr moves no pane out of it.
        let c = managedClient(extra: ["pane.move:composed_same_tab"]) { $0.tabs[0].zoomedPaneId = "p1" }
        let (m, d) = await dragging(c, springs: false)
        m.preferences.setPaneDrop(.sameTabRightDown, true)
        let zoomed = TouchDrop.Outcome.refused(L10n.t("availability.zoomedTab"))
        d.moved(to: Self.onT2)
        #expect(d.preview == P(outcome: zoomed, rect: Self.tabs["t2"]!), "the reason under the tab")
        d.moved(to: Self.onNewTab)
        #expect(d.preview == P(outcome: zoomed, rect: Self.newTab), "and under ＋")
        d.moved(to: CGPoint(x: 790, y: 200))
        #expect(d.preview == P(outcome: zoomed, rect: CGRect(x: 400, y: 50, width: 400, height: 150)),
                "a side offered there: the reason at the plate's middle")
        #expect(!d.release(at: CGPoint(x: 790, y: 200)), "let go on a refusal: nothing")
        #expect(m.displayedTab?.id == "t1" && d.paneId == nil)
        try? await Task.sleep(for: .milliseconds(40))
        #expect(c.submits.isEmpty)
    }

    @Test func whileTheWindowShowsAnotherMachineItsTargetsAreRefusedWithTheReason() async {
        let c = managedClient()
        let (m, d) = await dragging(c, springs: false)
        m.window.select(row: nil, workspace: WorkspaceRef(machineId: "m2", workspaceId: "w9"))
        let other = TouchDrop.Outcome.refused(L10n.t("drop.otherMachine"))
        d.moved(to: Self.onT2)
        #expect(d.preview == P(outcome: other, rect: Self.tabs["t2"]!))
        d.moved(to: Self.onNewTab)
        #expect(d.preview == P(outcome: other, rect: Self.newTab))
        #expect(!d.release(at: Self.onNewTab))
        try? await Task.sleep(for: .milliseconds(40))
        #expect(c.submits.isEmpty)
    }

    @Test func aRestTakesAsLongAsByTouch() {
        #expect(PanePointerDrag().springDelay == WindowState.springDelay)
        #expect(WindowState.springDelay == .milliseconds(500))
    }
}
