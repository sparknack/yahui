import Foundation
import Testing
@testable import AppState

/// Moving panes and tabs by touch: targets, reasons, the result layout, the capsule swipe, the overview grid.
@Suite("Touch drop")
struct TouchDropTests {
    let two: LayoutTree = .split(.horizontal, ratio: 0.5, first: .pane("a"), second: .pane("b"))
    let three: LayoutTree = .split(.horizontal, ratio: 0.6, first: .pane("a"),
                                   second: .split(.vertical, ratio: 0.25, first: .pane("b"), second: .pane("c")))

    func pane(move: Availability = .enabled) -> TouchDrop.Pane {
        TouchDrop.Pane(machineId: "m", paneId: "a", tabId: "t1", move: move)
    }

    /// A plate's offer with the swap and the move enabled.
    func target(swap: Bool = false, _ sides: Set<PaneDirection> = [], swapping: Availability = .enabled,
                moving: Availability = .enabled) -> PaneDropTarget {
        PaneDropTarget(offer: PaneDropOffer(swap: swap, sides: sides), swap: swapping, move: moving)
    }

    func over(_ plate: String, _ tab: String, _ x: Double, _ y: Double, _ t: PaneDropTarget, layout: LayoutTree? = nil,
              machine: String = "m", fits: @escaping (PaneDirection) -> Bool = { _ in true }) -> TouchDrop.Outcome? {
        TouchDrop.overPlate(pane(), plate: plate, tab: tab, layout: layout, machineId: machine, x: x, y: y, target: t, fits: fits)
    }

    // MARK: Targets

    /// Where only the swap is offered in its own tab (Herdr with every setting off) the whole plate
    /// swaps; its own plate is home.
    @Test func inItsOwnTabAPlateOfferingOnlyTheSwapSwapsWhole() {
        let swapOnly = target(swap: true)
        #expect(over("a", "t1", 0.5, 0.5, swapOnly, layout: two) == .home)
        #expect(over("b", "t1", 0.05, 0.5, swapOnly, layout: two) == .swap("b"), "the edge swaps too: no side is offered")
        #expect(over("b", "t1", 0.5, 0.5, swapOnly, layout: two) == .swap("b"))
        #expect(over("b", "t1", 0.5, 0.5, target(swap: true, swapping: .disabled("No other panes in this tab")), layout: two)
                == .refused("No other panes in this tab"))
        #expect(over("b", "t1", 0.5, 0.5, target(), layout: two) == nil, "nothing offered: not a target")
    }

    /// Where its own tab offers sides (`pane.move:same_tab`, or a composed entry with its setting),
    /// they dock outside the centre; a side it already sits on as the plate's sibling is home.
    @Test func inItsOwnTabOfferedSidesDockAndItsSiblingSideIsHome() {
        let rightDown = target(swap: true, [.right, .down])
        #expect(over("b", "t1", 0.9, 0.5, rightDown, layout: two) == .beside(tabId: "t1", paneId: "b", direction: .right))
        #expect(over("b", "t1", 0.05, 0.5, rightDown, layout: two) == .beside(tabId: "t1", paneId: "b", direction: .down),
                "left is not offered: below is the nearest offered side")
        #expect(over("b", "t1", 0.5, 0.5, rightDown, layout: two) == .swap("b"))
        let all = target(swap: true, [.left, .right, .up, .down])
        #expect(over("b", "t1", 0.05, 0.5, all, layout: two) == .home, "a is left of b already: nothing to send")
        #expect(over("c", "t1", 0.5, 0.05, all, layout: .split(.horizontal, ratio: 0.5, first: .pane("a"), second: .pane("c")))
                == .beside(tabId: "t1", paneId: "c", direction: .up))
        #expect(over("b", "t1", 0.9, 0.5, target(swap: true, [.right], moving: .disabled("zoomed")), layout: two) == .refused("zoomed"))
    }

    /// Over another tab's plate: only what is offered. Herdr with every setting off: right and below,
    /// the whole plate to the nearer of them; nothing is refused for a swap that does not exist.
    @Test func overAnotherTabsPlateOnlyTheOfferedSides() {
        let rightDown = target([.right, .down])
        #expect(over("x", "t2", 0.9, 0.5, rightDown) == .beside(tabId: "t2", paneId: "x", direction: .right))
        #expect(over("x", "t2", 0.05, 0.5, rightDown) == .beside(tabId: "t2", paneId: "x", direction: .down), "never left")
        #expect(over("x", "t2", 0.5, 0.05, rightDown) == .beside(tabId: "t2", paneId: "x", direction: .right), "never above")
        #expect(over("x", "t2", 0.5, 0.5, rightDown) == .beside(tabId: "t2", paneId: "x", direction: .right), "no swap: no centre")
        // Its setting on (or `pane.move:left_up`): left and above too.
        let four = target([.left, .right, .up, .down])
        #expect(over("x", "t2", 0.05, 0.5, four) == .beside(tabId: "t2", paneId: "x", direction: .left))
        #expect(over("x", "t2", 0.5, 0.05, four) == .beside(tabId: "t2", paneId: "x", direction: .up))
        // `pane.swap:cross_tab`: the centre swaps.
        #expect(over("x", "t2", 0.5, 0.5, target(swap: true, [.right, .down])) == .swap("x"))
        #expect(over("x", "t2", 0.5, 0.5, target(swap: true, swapping: .disabled("offline"))) == .refused("offline"))
        #expect(over("x", "t2", 0.5, 0.5, target()) == nil)
    }

    /// What cannot be done here and now though the runtime has it keeps its reason.
    @Test func situationalRefusalsKeepTheirReason() {
        let rightDown = target([.right, .down], moving: .disabled(L10n.t("availability.zoomedTab")))
        #expect(over("x", "t2", 0.9, 0.5, rightDown) == .refused(L10n.t("availability.zoomedTab")))
        #expect(over("x", "t2", 0.9, 0.5, target([.right, .down]), fits: { $0 != .right }) == .refused(L10n.t("drop.tooSmall")))
        #expect(over("x", "t2", 0.9, 0.5, target([.right, .down]), machine: "n") == .refused(L10n.t("drop.otherMachine")))
    }

    @Test func tabsAndNewTab() {
        let p = pane()
        #expect(TouchDrop.overTab(p, tab: "t1", machineId: "m", moveTo: .enabled) == .home)
        #expect(TouchDrop.overTab(p, tab: "t2", machineId: "m", moveTo: .enabled) == .tab("t2"))
        #expect(TouchDrop.overTab(p, tab: "t2", machineId: "m", moveTo: .disabled("zoomed")) == .refused("zoomed"))
        #expect(TouchDrop.overTab(p, tab: "t2", machineId: "n", moveTo: .enabled) == .refused(L10n.t("drop.otherMachine")))
        #expect(TouchDrop.overNewTab(p, machineId: "m") == .newTab)
        #expect(TouchDrop.overNewTab(pane(move: .disabled("zoomed")), machineId: "m") == .refused("zoomed"))
        #expect(!TouchDrop.Outcome.refused("x").accepted && TouchDrop.Outcome.home.accepted)
    }

    @Test func aTabCarriedOntoAnotherTakesItsPlace() {
        let ids = ["t1", "t2", "t3", "t4"]
        #expect(TouchDrop.overTab(carrying: "t1", onto: "t3", ids: ids, move: .enabled) == .reorder(tabId: "t1", before: "t4"))
        #expect(TouchDrop.overTab(carrying: "t1", onto: "t4", ids: ids, move: .enabled) == .reorder(tabId: "t1", before: nil))
        #expect(TouchDrop.overTab(carrying: "t4", onto: "t2", ids: ids, move: .enabled) == .reorder(tabId: "t4", before: "t2"))
        #expect(TouchDrop.overTab(carrying: "t2", onto: "t2", ids: ids, move: .enabled) == .home)
        #expect(TouchDrop.overTab(carrying: "t2", onto: "t3", ids: ids, move: .disabled("offline")) == .refused("offline"))
    }

    @Test func aDockedPaneMustLeaveBothHalvesAboveTheFoldThreshold() {
        // 10 × 20 pt cells, header 44, inset 6, gap 8: a half needs 44 cols (440 + 12 pt) and 10 rows (200 + 50 pt).
        func fits(_ w: Double, _ h: Double, _ d: PaneDirection) -> Bool {
            TouchDrop.fits(width: w, height: h, direction: d, gap: 8, header: 44, inset: 6, cellWidth: 10, cellHeight: 20)
        }
        #expect(fits(2 * 452 + 8, 400, .right))
        #expect(!fits(2 * 452 + 6, 400, .left))
        #expect(fits(500, 2 * 250 + 8, .down))
        #expect(!fits(500, 2 * 249 + 8, .up))
    }

    // MARK: The result layout

    @Test func layoutOperations() {
        #expect(two.swapping("a", "b") == .split(.horizontal, ratio: 0.5, first: .pane("b"), second: .pane("a")))
        #expect(three.removing("a") == .split(.vertical, ratio: 0.25, first: .pane("b"), second: .pane("c")))
        #expect(three.removing("b") == .split(.horizontal, ratio: 0.6, first: .pane("a"), second: .pane("c")))
        #expect(LayoutTree.pane("a").removing("a") == nil)
        #expect(LayoutTree.pane("x").inserting("a", beside: "x", .left) == .split(.horizontal, ratio: 0.5, first: .pane("a"), second: .pane("x")))
        #expect(LayoutTree.pane("x").inserting("a", beside: "x", .down) == .split(.vertical, ratio: 0.5, first: .pane("x"), second: .pane("a")))
    }

    @Test func thePreviewShowsTheResult() {
        #expect(TouchDrop.preview(two, tabId: "t1", carrying: "a", sourceTab: "t1", outcome: .swap("b")) == two.swapping("a", "b"))
        // Over another tab's plate (that tab shown): the pane appears beside it.
        let other: LayoutTree = .pane("x")
        #expect(TouchDrop.preview(other, tabId: "t2", carrying: "a", sourceTab: "t1", outcome: .beside(tabId: "t2", paneId: "x", direction: .up))
                == .split(.vertical, ratio: 0.5, first: .pane("a"), second: .pane("x")))
        // Beside a plate of its own tab: it leaves its place, the others take its room, then it docks.
        #expect(TouchDrop.preview(three, tabId: "t1", carrying: "a", sourceTab: "t1", outcome: .beside(tabId: "t1", paneId: "c", direction: .down))
                == .split(.vertical, ratio: 0.25, first: .pane("b"), second: .split(.vertical, ratio: 0.5, first: .pane("c"), second: .pane("a"))))
        // Swapped with a plate of another tab (that tab shown): it takes that plate's place.
        #expect(TouchDrop.preview(.split(.horizontal, ratio: 0.5, first: .pane("x"), second: .pane("y")), tabId: "t2", carrying: "a",
                                  sourceTab: "t1", outcome: .swap("x"))
                == .split(.horizontal, ratio: 0.5, first: .pane("a"), second: .pane("y")))
        #expect(TouchDrop.preview(other, tabId: "t3", carrying: "a", sourceTab: "t1", outcome: .swap("z")) == nil, "neither is shown")
        // Over a tab or ＋ with the source tab shown: the pane leaves it.
        #expect(TouchDrop.preview(three, tabId: "t1", carrying: "a", sourceTab: "t1", outcome: .tab("t2")) == three.removing("a"))
        #expect(TouchDrop.preview(three, tabId: "t1", carrying: "a", sourceTab: "t1", outcome: .newTab) == three.removing("a"))
        #expect(TouchDrop.preview(three, tabId: "t1", carrying: "a", sourceTab: "t1", outcome: .home) == nil)
        #expect(TouchDrop.preview(three, tabId: "t1", carrying: "a", sourceTab: "t1", outcome: .refused("no")) == nil)
    }

    @Test func splitPreviewHalvesThePane() {
        let p = TouchDrop.splitPreview(two, paneId: "b", down: true)
        #expect(p == .split(.horizontal, ratio: 0.5, first: .pane("a"),
                            second: .split(.vertical, ratio: 0.5, first: .pane("b"), second: .pane(TouchDrop.newPaneId))))
        let right = TouchDrop.splitPreview(.pane("a"), paneId: "a", down: false)
        #expect(right == .split(.horizontal, ratio: 0.5, first: .pane("a"), second: .pane(TouchDrop.newPaneId)))
    }

    // MARK: Capsule and overview

    /// The capsule decides at 10 pt whether a drag goes along the strip or is the pull, as the iPhone's does; a
    /// finger that rested until the tab menu came drags nothing.
    @Test func capsuleLock() {
        #expect(CapsuleSwipe.lock(dx: 6, dy: 6) == nil, "short: not yet")
        #expect(CapsuleSwipe.lock(dx: -12, dy: 3) == .sideways)
        #expect(CapsuleSwipe.lock(dx: 2, dy: 11) == .vertical)
        #expect(CapsuleSwipe.lock(dx: 2, dy: -11) == .vertical, "a push up too (it closes the overview)")
        #expect(CapsuleSwipe.lock(dx: -12, dy: 3, after: 0.3) == .sideways, "moved before the menu")
        #expect(CapsuleSwipe.lock(dx: -40, dy: 3, after: 0.5) == .menu, "after the menu came: nothing moves")
        #expect(CapsuleSwipe.lock(dx: 2, dy: 1, after: 1.2) == .menu)
    }

    // MARK: A list under a carried pane

    /// Still away from its edges and outside it; near an edge slow, faster the nearer, toward that edge's side.
    @Test func carriedListScrollsOnlyNearItsEdgesAndSlowly() {
        #expect(CarryEdgeScroll.speed(fromTop: 300, fromBottom: 300) == 0, "the middle")
        #expect(CarryEdgeScroll.speed(fromTop: 64, fromBottom: 500) == 0, "a band's width from the top")
        #expect(CarryEdgeScroll.speed(fromTop: -10, fromBottom: 600) == 0, "above the list")
        #expect(CarryEdgeScroll.speed(fromTop: 600, fromBottom: -10) == 0, "below the list")
        let nearTop = CarryEdgeScroll.speed(fromTop: 16, fromBottom: 500), atTop = CarryEdgeScroll.speed(fromTop: 0, fromBottom: 500)
        #expect(nearTop < 0 && atTop < nearTop, "toward the start, faster at the edge: \(nearTop), \(atTop)")
        let nearFoot = CarryEdgeScroll.speed(fromTop: 500, fromBottom: 16)
        #expect(nearFoot > 0 && nearFoot == -nearTop, "toward the end at the foot: \(nearFoot)")
        #expect(-atTop <= CarryEdgeScroll.fastest && CarryEdgeScroll.fastest <= 400, "slow")
    }

    // MARK: Pull down the overview

    /// The overview follows the pull from its first movement; let go before half its travel it goes
    /// back, past half (or flicked down) it opens.
    @Test func pullFollowsTheFingerAndReversesWhenShort() {
        var m = PullMotion(travel: 110)
        #expect(!m.shown)
        m.begin(picks: true)
        m.change(dy: 11)
        #expect(m.shown && m.progress == 0.1, "shown from the first movement: \(m.progress)")
        m.change(dy: 40)
        #expect(abs(m.progress - 40.0 / 110) < 0.0001)
        #expect(m.end(velocity: 60) == .close, "short and slow: back")
        #expect(!m.isOpen && m.settling)
        #expect(Self.settle(&m))
        #expect(m.offset == 0 && !m.shown)

        m.begin(picks: true)
        m.change(dy: 70)
        #expect(m.end(velocity: 0) == .open, "past half")
        #expect(Self.settle(&m) && m.offset == 110 && m.isOpen && m.shown)
        #expect(m.opens == 1)
    }

    @Test func pullFlicks() {
        var m = PullMotion(travel: 110)
        m.begin(picks: true)
        m.change(dy: 20)
        #expect(m.end(velocity: 900) == .open, "a short flick down opens")
        _ = Self.settle(&m)
        // Pushed up from open (the capsule or the panel's top edge): a flick up shuts it from anywhere.
        m.begin()
        m.change(dy: -12)
        #expect(m.offset == 98)
        #expect(m.end(velocity: -900) == .close)
        _ = Self.settle(&m)
        #expect(!m.shown)
        // A pull that came back up (velocity against it) shuts even past half... unless the projection keeps it there.
        m.begin(picks: true)
        m.change(dy: 80)
        #expect(m.end(velocity: -300) == .close, "80 - 60 projected: under half")
    }

    /// A touch during the spring catches it where it is, and the drag goes on from there.
    @Test func aTouchCatchesTheSpring() {
        var m = PullMotion(travel: 110)
        m.begin(picks: true)
        m.change(dy: 70)
        _ = m.end(velocity: 0)
        for _ in 0..<3 { _ = m.step(dt: 1.0 / 60) }
        let caught = m.offset
        #expect(caught > 70 && caught < 110, "on its way: \(caught)")
        m.begin(picks: true)
        #expect(m.catches == 1 && !m.settling && m.offset == caught, "held where it was")
        m.change(dy: -60)
        #expect(abs(m.offset - (caught - 60)) < 0.0001, "and pushed back from there")
        #expect(m.end(velocity: 0) == .close)
    }

    /// Pulled fully open and moved on, a release picks; a release right where it opened, or a flick, does not.
    @Test func pullFullyOpenThenPick() {
        var m = PullMotion(travel: 110)
        m.begin(picks: true)
        m.change(dy: 110)
        m.change(dy: 125)
        #expect(m.offset == 110 && !m.armed, "open, not yet moved on")
        #expect(m.end(velocity: 0) == .open)
        _ = Self.settle(&m)

        m.set(open: false)
        _ = Self.settle(&m)
        m.begin(picks: true)
        m.change(dy: 120)
        m.change(dx: 30, dy: 60)
        #expect(m.armed, "moved on")
        #expect(m.offset == 110, "it stays open while the finger goes back up to a card")
        #expect(m.end(velocity: 100) == .pick)
        #expect(m.isOpen, "open until the pick closes it")
        #expect(m.opens == 1, "a pick is not an open: its one selection tick is the pick's")

        m.set(open: false)
        _ = Self.settle(&m)
        m.begin(picks: true)
        m.change(dy: 200)
        #expect(m.armed, "a fast move past the full pull: moved on from where it crossed it")
        #expect(m.end(velocity: 1200) == .open, "a fast release is a flick, not a pick")
        // A push (no picks) never arms.
        _ = Self.settle(&m)
        m.begin()
        m.change(dy: 300)
        #expect(!m.armed && m.offset == 110)
    }

    @Test func pullReduceMotion() {
        var m = PullMotion(travel: 110)
        m.reduceMotion = true
        m.begin(picks: true)
        m.change(dy: 30)
        #expect(m.progress > 0.2, "still follows (the view fades it)")
        #expect(m.end(velocity: 0) == .close)
        #expect(!m.settling && !m.moving && m.offset == 0 && !m.shown, "no spring")
        m.set(open: true)
        #expect(m.offset == 110 && m.isOpen && !m.settling)
    }

    /// Frames of the spring until it rests (at most 10 s).
    static func settle(_ m: inout PullMotion) -> Bool {
        for _ in 0..<600 where m.settling { if m.step(dt: 1.0 / 60) { return true } }
        return !m.settling
    }

    /// A point in the overview picks a pane's tile before its card, a card outside its tiles, ＋, or nothing between cards.
    @Test func whatAPointPicks() {
        typealias T = TabOverviewGrid.Target
        let frames: [T: PaneGeometry.Rect] = [
            .card("t1"): PaneGeometry.Rect(x: 0, y: 0, width: 300, height: 200),
            .tile(tab: "t1", pane: "a"): PaneGeometry.Rect(x: 8, y: 44, width: 140, height: 148),
            .tile(tab: "t1", pane: "b"): PaneGeometry.Rect(x: 152, y: 44, width: 140, height: 148),
            .card("t2"): PaneGeometry.Rect(x: 316, y: 0, width: 300, height: 200),
            .newTab: PaneGeometry.Rect(x: 0, y: 216, width: 300, height: 200),
        ]
        #expect(TabOverviewGrid.target(at: 50, 100, in: frames) == .tile(tab: "t1", pane: "a"))
        #expect(TabOverviewGrid.target(at: 200, 100, in: frames) == .tile(tab: "t1", pane: "b"))
        #expect(TabOverviewGrid.target(at: 150, 20, in: frames) == .card("t1"), "the header")
        #expect(TabOverviewGrid.target(at: 150, 196, in: frames) == .card("t1"), "below the tiles")
        #expect(TabOverviewGrid.target(at: 400, 100, in: frames) == .card("t2"))
        #expect(TabOverviewGrid.target(at: 308, 100, in: frames) == nil, "between cards")
        #expect(TabOverviewGrid.target(at: 100, 300, in: frames) == .newTab)
        #expect(TabOverviewGrid.target(at: 400, 300, in: frames) == nil, "below the cards")
    }

    /// Pane thumbnails: bounded, the least recently used goes first, panes that went away are dropped.
    @Test func recentStore() {
        var s = RecentStore<Int>(limit: 2)
        s.put("a", 1)
        s.put("b", 2)
        #expect(s.take("a") == 1, "a used again")
        s.put("c", 3)
        #expect(s["b"] == nil && s["a"] == 1 && s["c"] == 3, "b, used least recently, went: \(s.order)")
        s.put("a", 4)
        #expect(s.values.count == 2 && s["a"] == 4)
        s.keep { $0 != "a" }
        #expect(s["a"] == nil && s.order == ["c"])
    }

    @Test func overviewGrid() {
        #expect(TabOverviewGrid.columns(width: 1000, minCard: 300, spacing: 16, cards: 6) == 3)
        #expect(TabOverviewGrid.columns(width: 1000, minCard: 300, spacing: 16, cards: 2) == 2, "no empty columns")
        #expect(TabOverviewGrid.columns(width: 200, minCard: 300, spacing: 16, cards: 6) == 1)
        let card = TabOverviewGrid.card(width: 1000, columns: 3, spacing: 20, area: (1000, 500))
        #expect(card.width == 320 && card.height == 160)
        #expect(TabOverviewGrid.card(width: 400, columns: 1, spacing: 20, area: (300, 900)).height == 400, "clamped to square")
    }

    // MARK: Carrying

    /// What letting go does, as the target says it.
    @Test func theTargetSaysWhatLettingGoDoes() {
        #expect(TouchDrop.Outcome.swap("b").label == "Swap")
        #expect(TouchDrop.Outcome.beside(tabId: "t2", paneId: "x", direction: .left).label == "Move here")
        #expect(TouchDrop.Outcome.tab("t2").label == "Move here")
        #expect(TouchDrop.Outcome.newTab.label == "New tab")
        #expect(TouchDrop.Outcome.refused("Too small to split").label == "Too small to split")
        #expect(TouchDrop.Outcome.home.label == nil)
        #expect(TouchDrop.Outcome.reorder(tabId: "t1", before: nil).label == nil)
    }

    /// One command per outcome; none for home, a refusal, or an outcome that does not fit what is carried.
    @Test func eachOutcomeRunsOneCommand() {
        let p = TouchDrop.Carried.pane(pane())
        #expect(TouchDrop.command(p, .swap("b")) == .swap(machineId: "m", paneId: "a", with: "b"))
        #expect(TouchDrop.command(p, .beside(tabId: "t2", paneId: "x", direction: .up))
                == .move(machineId: "m", paneId: "a", to: .beside(tabId: "t2", paneId: "x", direction: .up)))
        #expect(TouchDrop.command(p, .tab("t2")) == .move(machineId: "m", paneId: "a", to: .tab("t2")))
        #expect(TouchDrop.command(p, .newTab) == .move(machineId: "m", paneId: "a", to: .newTab))
        #expect(TouchDrop.command(.tab(machineId: "m", tabId: "t1"), .reorder(tabId: "t1", before: "t3"))
                == .moveTab(machineId: "m", tabId: "t1", before: "t3"))
        #expect(TouchDrop.command(p, .home) == nil)
        #expect(TouchDrop.command(p, .refused("no")) == nil)
        #expect(TouchDrop.command(p, .reorder(tabId: "t1", before: nil)) == nil)
        #expect(TouchDrop.command(.tab(machineId: "m", tabId: "t1"), .swap("b")) == nil)
    }

    /// A selection tick on entering each target that takes what is carried, none while moving inside it,
    /// none over a refusal or home.
    @Test func aTickOnEnteringEachTarget() {
        var c = TouchCarry()
        c.lift(.pane(pane()), confirmed: true)
        let r1 = c.over("grid", at: CGPoint(x: 10, y: 10), outcome: .home)
        #expect(r1 == nil, "its own place")
        let r2 = c.over("grid", at: CGPoint(x: 500, y: 10), outcome: .swap("b"))
        #expect(r2 == .selection)
        let r3 = c.over("grid", at: CGPoint(x: 520, y: 30), outcome: .swap("b"))
        #expect(r3 == nil, "moving inside the same target")
        #expect(c.hover?.at == CGPoint(x: 520, y: 30))
        let r4 = c.over("grid", at: CGPoint(x: 900, y: 30), outcome: .refused("no"))
        #expect(r4 == nil)
        let r5 = c.over("tab:t2", at: CGPoint(x: 5, y: 5), outcome: .tab("t2"))
        #expect(r5 == .selection)
        let r6 = c.over("tab:t2", at: CGPoint(x: 5, y: 5), outcome: nil)
        #expect(r6 == nil)
        #expect(c.hover == nil, "not a target for it: nothing under the finger")
    }

    /// Dropped on a target that takes it: the command once and a medium tick; the session's end leaves nothing.
    @Test func aDropRunsItsCommandOnceAndTheEndLeavesNothing() {
        var c = TouchCarry()
        c.lift(.pane(pane()), confirmed: false)
        #expect(!c.confirmed)
        c.confirm()
        _ = c.over("grid", at: .zero, outcome: .swap("b"))
        let first = c.drop("grid", outcome: .swap("b"))
        #expect(first.command == .swap(machineId: "m", paneId: "a", with: "b") && first.feedback == .drop)
        #expect(c.taken, "a command ran: the drag took something")
        let r7 = c.drop("grid", outcome: .swap("b"))
        #expect(r7.command == nil, "one command per drop")
        #expect(c.carried != nil, "carried until the session ends (the landing)")
        let r8 = c.end(now: 10)
        #expect(r8 == nil)
        #expect(c == TouchCarry(), "nothing left: \(c)")
    }

    /// Let go over nothing: no command, no haptic, nothing left; the next lift starts like the first.
    @Test func letGoOverNothingLeavesNothing() {
        var c = TouchCarry()
        for _ in 0..<3 {
            c.lift(.pane(pane()), confirmed: true)
            _ = c.over("grid", at: .zero, outcome: .swap("b"))
            c.leave("grid", now: 1)
            let r9 = c.end(now: 3)
            #expect(r9 == nil, "left the plate well before letting go")
            #expect(c == TouchCarry())
        }
        c.lift(.pane(pane()), confirmed: true)
        let r10 = c.over("grid", at: .zero, outcome: .swap("b"))
        #expect(r10 == .selection, "the next carry ticks as the first did")
    }

    /// Let go over a target that refuses it (the system reports the exit and then the end): the error pattern.
    @Test func letGoOverARefusalPlaysTheError() {
        var c = TouchCarry()
        c.lift(.pane(pane()), confirmed: true)
        _ = c.over("grid", at: .zero, outcome: .refused("no"))
        c.leave("grid", now: 5)
        let r11 = c.end(now: 5.05)
        #expect(r11 == .refused)
        #expect(c == TouchCarry())
        // Still over it when the session ends.
        c.lift(.pane(pane()), confirmed: true)
        _ = c.over("tab:t1", at: .zero, outcome: .refused("no"))
        let r12 = c.end(now: 1)
        #expect(r12 == .refused)
        // A refused drop said so itself: one error, not two.
        c.lift(.pane(pane()), confirmed: true)
        _ = c.over("grid", at: .zero, outcome: .refused("no"))
        let r13 = c.drop("grid", outcome: .refused("no"))
        #expect(r13.command == nil && r13.feedback == .refused)
        let r14 = c.end(now: 1)
        #expect(r14 == nil)
        // Home: nothing to run, no haptic, nothing taken.
        c.lift(.pane(pane()), confirmed: true)
        let r15 = c.drop("grid", outcome: .home)
        #expect(r15.command == nil && r15.feedback == nil)
        #expect(!c.taken)
        let r16 = c.end(now: 1)
        #expect(r16 == nil)
    }

    /// A plate carried onto a tab that springs open, then let go outside the window (the system cancels the
    /// drag): the drag took nothing, so the window goes back to the tab it began in; nothing is left of the
    /// carry at its end, and nothing is refused.
    @Test @MainActor func aCancelAfterASpringOpenGoesBackToTheTabItBeganIn() {
        let w = WindowState(id: "carry-spring", storage: MemoryStorage())
        w.selectTab("t1", in: "w1")
        var c = TouchCarry()
        c.lift(.pane(pane()), confirmed: false)
        c.confirm()
        _ = c.over("tab:t2", at: .zero, outcome: .tab("t2"))
        w.springOpen("t2", in: "w1")
        c.leave("tab:t2", now: 4)
        let taken = c.taken
        let feedback = c.end(now: 6)
        w.endSpringOpen(taken: taken)
        #expect(feedback == nil)
        #expect(c == TouchCarry(), "no carry left: \(c)")
        #expect(w.selectedTabs["w1"] == "t1", "back on the tab the drag began in")
        // Dropped on the sprung tab's capsule: the move ran, the window stays there.
        c.lift(.pane(pane()), confirmed: true)
        w.springOpen("t2", in: "w1")
        _ = c.drop("tab:t2", outcome: .tab("t2"))
        w.endSpringOpen(taken: c.taken)
        _ = c.end(now: 7)
        #expect(w.selectedTabs["w1"] == "t2")
    }

    /// Drop targets over the chat page or a terminal take a drag's hit-tests only while something is
    /// carried, never a touch's; a touch ends a lift no session reached, not a drag under way.
    @Test func dropTargetsTakeDragsOnlyWhileCarrying() {
        var c = TouchCarry()
        let idle = c.takesHitTest(touch: false)
        #expect(!idle, "nothing carried: the page takes its own drops")
        c.lift(.tab(machineId: "m", tabId: "t1"), confirmed: false)
        let drag = c.takesHitTest(touch: false)
        #expect(drag)
        let touched = c.takesHitTest(touch: true)
        #expect(!touched, "a touch is never taken")
        #expect(c.carried == nil, "the long press was a menu: the touch after it ends the lift")
        c.lift(.pane(pane()), confirmed: true)
        let second = c.takesHitTest(touch: true)
        #expect(!second)
        #expect(c.carried != nil, "a touch does not end a drag under way")
        let during = c.takesHitTest(touch: false)
        #expect(during)
        _ = c.end(now: 0)
        let after = c.takesHitTest(touch: false)
        #expect(!after, "the session ended: the page takes its drops again")
    }

    /// Where the plates go when a drop lands: a swap exchanges places, a pane leaving gives its room.
    @Test func thePlatesLandWhereTheOutcomePutsThem() {
        let a = PaneGeometry.Rect(x: 0, y: 0, width: 496, height: 800), b = PaneGeometry.Rect(x: 504, y: 0, width: 496, height: 800)
        let swapped = TouchDrop.landing(two, tabId: "t1", plates: ["a": a, "b": b], carrying: "a", sourceTab: "t1",
                                        outcome: .swap("b"), width: 1000, height: 800, gap: 8)
        #expect(swapped == ["a": b, "b": a])
        let left = TouchDrop.landing(two, tabId: "t1", plates: ["a": a, "b": b], carrying: "a", sourceTab: "t1",
                                     outcome: .tab("t2"), width: 1000, height: 800, gap: 8)
        #expect(left == ["b": PaneGeometry.Rect(x: 8, y: 8, width: 984, height: 784)], "b takes the whole area inside the gap")
        #expect(TouchDrop.landing(two, tabId: "t1", plates: ["a": a, "b": b], carrying: "a", sourceTab: "t1",
                                  outcome: .home, width: 1000, height: 800, gap: 8) == nil)
        #expect(TouchDrop.landing(two, tabId: "t3", plates: ["a": a, "b": b], carrying: "x", sourceTab: "t1",
                                  outcome: .swap("y"), width: 1000, height: 800, gap: 8) == nil, "a swap of two other plates moves nothing here")
        // A pane of another tab swapped with b: it lands where b is laid out, b leaves.
        let across = TouchDrop.landing(two, tabId: "t3", plates: ["a": a, "b": b], carrying: "x", sourceTab: "t1",
                                       outcome: .swap("b"), width: 1000, height: 800, gap: 8)
        let laid = PaneGeometry.layout(two, width: 1000, height: 800, gap: 8).panes
        #expect(across?["x"] == laid.first { $0.id == "b" }?.rect && across?["b"] == nil)
        // Docked below b in its own tab: b takes the whole width above it.
        let below = TouchDrop.landing(two, tabId: "t1", plates: ["a": a, "b": b], carrying: "a", sourceTab: "t1",
                                      outcome: .beside(tabId: "t1", paneId: "b", direction: .down), width: 1000, height: 800, gap: 8)
        #expect(below?["b"]?.width == 984 && below?["a"]?.width == 984 && (below?["a"]?.y ?? 0) > (below?["b"]?.y ?? 0),
                "\(String(describing: below))")
    }

    /// Only a release that runs a command has a landing (the carried picture travels to its place): over its own
    /// place, over no target and over a refusal nothing changes, so nothing travels and nothing else moves.
    @Test func onlyAReleaseThatChangesSomethingLands() {
        let c = TouchDrop.Carried.pane(pane())
        #expect(!TouchDrop.changes(c, .home), "its own place")
        #expect(!TouchDrop.changes(c, nil), "no target")
        #expect(!TouchDrop.changes(c, .refused("Too small to split")), "a refusal")
        #expect(!TouchDrop.changes(c, .reorder(tabId: "t1", before: nil)), "a tab's reorder does not fit a pane")
        #expect(TouchDrop.changes(c, .swap("b")))
        #expect(TouchDrop.changes(c, .beside(tabId: "t2", paneId: "b", direction: .down)))
        #expect(TouchDrop.changes(c, .tab("t2")) && TouchDrop.changes(c, .newTab) && TouchDrop.changes(c, .newTabIn("w2")))
    }

    /// A plate's picture covers its new place at one scale from its top leading corner: a plate halved in height keeps
    /// its scale (its upper half shows), one that grows is enlarged evenly; never squashed.
    @Test func aPlatesPictureIsNeverSquashedIntoItsPlace() {
        #expect(TouchDrop.pictureScale(CGSize(width: 1000, height: 800), covering: CGSize(width: 1000, height: 396)) == 1)
        #expect(TouchDrop.pictureScale(CGSize(width: 496, height: 800), covering: CGSize(width: 992, height: 800)) == 2)
        #expect(TouchDrop.pictureScale(CGSize(width: 1000, height: 800), covering: CGSize(width: 500, height: 200)) == 0.5)
        #expect(TouchDrop.pictureScale(.zero, covering: CGSize(width: 10, height: 10)) == 1)
    }
}

/// A pane picked in the tab overview: its tab selected and the pane focused, nothing more.
@Suite("Overview pick") @MainActor
struct OverviewPickTests {
    let one = TabInfo(id: "t1", workspaceId: "w1", runtimeId: "r1", label: "one", paneIds: ["a"], layout: .pane("a"))
    let three = TabInfo(id: "t2", workspaceId: "w1", runtimeId: "r1", label: "two", paneIds: ["b", "c", "d"],
                        layout: .split(.horizontal, ratio: 0.3, first: .pane("b"),
                                       second: .split(.vertical, ratio: 0.7, first: .pane("c"), second: .pane("d"))))

    @Test func selectsTheTabAndFocusesThePane() {
        let w = WindowState(id: "pick", storage: MemoryStorage())
        w.selectTab(one.id, in: "w1")
        w.pick(pane: "c", in: three)
        #expect(w.selectedTabs["w1"] == "t2")
        #expect(w.focusedPane(in: three) == "c")
        #expect(w.maximizedPane(in: three) == nil, "nothing is maximized by a pick")
        #expect(w.pinnedFolds(in: three).isEmpty)
    }

    /// A folded pane opens: the only change to how the tab is laid out.
    @Test func aFoldedPaneOpens() {
        let w = WindowState(id: "pick-fold", storage: MemoryStorage())
        w.focusPane("b", in: "t2")
        w.fold(["c", "d"], in: three)
        #expect(w.pinnedFolds(in: three) == ["c", "d"])
        w.selectTab("t1", in: "w1")
        w.pick(pane: "d", in: three)
        #expect(w.selectedTabs["w1"] == "t2" && w.focusedPane(in: three) == "d")
        #expect(w.pinnedFolds(in: three) == ["c"], "d opens; c stays folded")
        #expect(w.maximizedPane(in: three) == nil)
    }

    /// Another pane maximized in this window: the normal layout comes back so the picked pane is seen;
    /// the maximize does not move to it. A picked pane that is the maximized one stays so.
    @Test func anotherPanesMaximizeEnds() {
        let w = WindowState(id: "pick-max", storage: MemoryStorage())
        w.focusPane("b", in: "t2")
        w.setMaximized("b", in: "t2")
        w.pick(pane: "c", in: three)
        #expect(w.maximizedPane(in: three) == nil, "restored, not moved to c")
        #expect(w.focusedPane(in: three) == "c")
        w.setMaximized("c", in: "t2")
        w.pick(pane: "c", in: three)
        #expect(w.maximizedPane(in: three) == "c", "the maximized pane picked: it stays maximized")
    }

    @Test func aPaneOfAnotherTabIsNotPicked() {
        let w = WindowState(id: "pick-none", storage: MemoryStorage())
        w.selectTab(one.id, in: "w1")
        w.pick(pane: "a", in: three)
        #expect(w.selectedTabs["w1"] == one.id)
        #expect(w.focusedPane(in: three) == "b")
    }
}
