import Foundation
import Testing
@testable import AppState

/// The touch rules of the multi-pane layout (iPad, a foldable iPhone laid flat).
@Suite("Touch layout")
struct TouchLayoutTests {
    typealias Rect = PaneGeometry.Rect
    let two: LayoutTree = .split(.horizontal, ratio: 0.5, first: .pane("a"), second: .pane("b"))
    let three: LayoutTree = .split(.horizontal, ratio: 0.6, first: .pane("a"),
                                   second: .split(.vertical, ratio: 0.25, first: .pane("b"), second: .pane("c")))

    // MARK: Gap hit areas

    @Test func gapIsGrabbedWideAlongTheBandAndNarrowElsewhere() {
        let gap = Rect(x: 500, y: 8, width: 8, height: 600)
        let hits = TouchLayout.gapHitRects(gap, axis: .horizontal, band: 44, bandLength: 120, edge: 24)
        #expect(hits[0] == Rect(x: 492, y: 8, width: 24, height: 600), "24 pt along the whole gap")
        #expect(hits[1] == Rect(x: 482, y: 248, width: 44, height: 120), "44 pt along the 120 pt band in the middle")
        let rows = TouchLayout.gapHitRects(Rect(x: 8, y: 300, width: 400, height: 8), axis: .vertical, band: 44, bandLength: 120, edge: 24)
        #expect(rows[0] == Rect(x: 8, y: 292, width: 400, height: 24))
        #expect(rows[1] == Rect(x: 148, y: 282, width: 120, height: 44))
        let short = TouchLayout.gapHitRects(Rect(x: 500, y: 8, width: 8, height: 80), axis: .horizontal, band: 44, bandLength: 120, edge: 24)
        #expect(short[1].height == 80 && short[1].y == 8, "a gap shorter than the band: the band is the gap")
    }

    // MARK: Snapping

    @Test func snapPointsCatchWithinTheirDistance() {
        var s = TouchLayout.GapSnap(catchDistance: 12)
        #expect(s.apply(0.51, extent: 600, time: 0) == 0.5, "6 pt from 1/2")
        #expect(s.caught == 0.5)
        #expect(s.apply(0.53, extent: 600, time: 0.1) == 0.53, "18 pt away: free")
        #expect(s.caught == nil)
        #expect(s.apply(0.34, extent: 600, time: 0.2) == 1.0 / 3)
        #expect(s.apply(0.66, extent: 600, time: 0.3) == 2.0 / 3)
        #expect(s.apply(0.4, extent: 0, time: 0.4) == 0.4, "no extent: nothing snaps")
    }

    @Test func holdingStillReleasesTheCatch() {
        var s = TouchLayout.GapSnap(catchDistance: 12, releaseAfter: 0.5)
        #expect(s.apply(0.505, extent: 600, time: 0) == 0.5)
        #expect(s.apply(0.506, extent: 600, time: 0.1) == 0.5, "moving on within the catch: still caught")
        #expect(s.apply(0.507, extent: 600, time: 0.7) == 0.507, "after holding still: a free value")
        #expect(s.apply(0.495, extent: 600, time: 0.75) == 0.495, "released until the gap leaves the catch")
        #expect(s.apply(0.6, extent: 600, time: 0.8) == 0.6)
        #expect(s.apply(0.501, extent: 600, time: 0.85) == 0.5, "caught again after leaving")
    }

    // MARK: Folding

    @Test func foldedPaneIsAHeaderLineAcrossItsSplit() {
        // A left/right split with the right pane folded stacks it below, as a line.
        let l = PaneGeometry.layout(two, width: 1008, height: 616, gap: 8, folded: ["b"], line: 44)
        #expect(l.panes.map(\.id) == ["a", "b"])
        #expect(l.panes[0].rect == Rect(x: 8, y: 8, width: 992, height: 548))
        #expect(l.panes[1] == PaneGeometry.Plate(id: "b", rect: Rect(x: 8, y: 564, width: 992, height: 44), folded: true))
        #expect(l.gaps.isEmpty, "no ratio to drag between a pane and a folded line")
        // Folded first: its line goes above.
        let up = PaneGeometry.layout(two, width: 1008, height: 616, gap: 8, folded: ["a"], line: 44)
        #expect(up.panes[0].rect == Rect(x: 8, y: 8, width: 992, height: 44))
        #expect(up.panes[1].rect == Rect(x: 8, y: 60, width: 992, height: 548))
    }

    @Test func foldInsideAColumnKeepsTheOtherSplits() {
        let l = PaneGeometry.layout(three, width: 1008, height: 616, gap: 8, folded: ["c"], line: 44)
        let a = l.panes[0].rect, b = l.panes[1].rect, c = l.panes[2]
        #expect(abs(a.width - 590.4) < 0.001 && a.height == 600)
        #expect(b.y == 8 && b.height == 548 && abs(b.x - 606.4) < 0.001)
        #expect(c.folded && c.rect.y == 564 && c.rect.height == 44 && c.rect.width == b.width)
        #expect(l.gaps.map(\.path) == [[]], "the left/right gap stays draggable")
    }

    @Test func foldedPanesConstrainNoTabSize() {
        let open = PaneGeometry.viewSize(three, areaWidth: 1008, areaHeight: 616, gap: 8, header: 44, inset: 6, cellWidth: 8, cellHeight: 16)
        let folded = PaneGeometry.viewSize(three, areaWidth: 1008, areaHeight: 616, gap: 8, header: 44, inset: 6, cellWidth: 8, cellHeight: 16,
                                           folded: ["b"])
        #expect(folded.rows >= open.rows && folded.cols == open.cols)
    }

    // MARK: The crease

    @Test func rootColumnsSplitAtTheCrease() {
        let skewed: LayoutTree = .split(.horizontal, ratio: 0.3, first: .pane("a"), second: .pane("b"))
        let l = PaneGeometry.layout(skewed, width: 1008, height: 616, gap: 8, crease: .init(at: 504))
        #expect(l.gaps[0].fixed && l.gaps[0].rect.x == 500, "the gap sits on the crease")
        #expect(l.panes[0].rect.width == 492 && l.panes[1].rect.x == 508)
        #expect(!PaneGeometry.layout(skewed, width: 1008, height: 616, gap: 8).gaps[0].fixed)
        let stacked: LayoutTree = .split(.vertical, ratio: 0.3, first: .pane("a"), second: .pane("b"))
        #expect(!PaneGeometry.layout(stacked, width: 1008, height: 616, gap: 8, crease: .init(at: 504)).gaps[0].fixed, "only columns")
        #expect(!PaneGeometry.layout(skewed, width: 1008, height: 616, gap: 8, crease: .init(at: 2000)).gaps[0].fixed, "a crease off the grid")
    }

    /// The fold's strip is wider than the gap between plates: the gap on it is the strip, and no plate lies in it.
    @Test func theGapOnTheFoldIsAsWideAsItsStrip() {
        let skewed: LayoutTree = .split(.horizontal, ratio: 0.3, first: .pane("a"), second: .pane("b"))
        // A window 951 pt wide whose fold is the strip from 455.5 to 495.5; the grid is the window.
        let l = PaneGeometry.layout(skewed, width: 951, height: 669, gap: 8, crease: .init(at: 475.5, width: 40))
        #expect(l.gaps[0].fixed && l.gaps[0].rect.x == 455.5 && l.gaps[0].rect.width == 40)
        #expect(l.panes[0].rect.x == 8 && l.panes[0].rect.maxX == 455.5, "the first side ends where the strip starts")
        #expect(l.panes[1].rect.x == 495.5 && l.panes[1].rect.maxX == 943, "the second starts where it ends")
        // The same fold seen from a grid that starts 100 pt into the window.
        let moved = PaneGeometry.Crease(at: 475.5, width: 40).from(x: 100, y: 50)
        #expect(moved == .init(at: 375.5, width: 40))
    }

    /// A fold across the window (the device held with its fold lying): rows divide on it, columns do not.
    @Test func rowsSplitAtAFoldAcross() {
        let rows: LayoutTree = .split(.vertical, ratio: 0.7, first: .pane("a"), second: .pane("b"))
        let fold = PaneGeometry.Crease(axis: .vertical, at: 475.5, width: 40)
        let l = PaneGeometry.layout(rows, width: 669, height: 951, gap: 8, crease: fold)
        #expect(l.gaps[0].fixed && l.gaps[0].rect.y == 455.5 && l.gaps[0].rect.height == 40)
        #expect(l.panes[0].rect.maxY == 455.5 && l.panes[1].rect.y == 495.5 && l.panes[1].rect.maxY == 943)
        let columns: LayoutTree = .split(.horizontal, ratio: 0.3, first: .pane("a"), second: .pane("b"))
        #expect(!PaneGeometry.layout(columns, width: 669, height: 951, gap: 8, crease: fold).gaps[0].fixed, "columns lie across it")
        #expect(fold.from(x: 0, y: 60) == .init(axis: .vertical, at: 415.5, width: 40))
    }

    /// The fold divides the split it crosses, wherever that is in the tree: both rows of columns here, and the
    /// columns inside one side of a split it already divides stay at their own ratio.
    @Test func everySplitTheFoldCrossesDividesOnIt() {
        let row = { (a: String, b: String) in LayoutTree.split(.horizontal, ratio: 0.3, first: .pane(a), second: .pane(b)) }
        let two: LayoutTree = .split(.vertical, ratio: 0.5, first: row("a", "b"), second: row("c", "d"))
        let fold = PaneGeometry.Crease(at: 475.5, width: 40)
        let l = PaneGeometry.layout(two, width: 951, height: 669, gap: 8, crease: fold)
        let columns = l.gaps.filter { $0.axis == .horizontal }
        #expect(columns.count == 2 && columns.allSatisfy { $0.fixed && $0.rect.x == 455.5 && $0.rect.width == 40 })
        #expect(l.gaps.first { $0.axis == .vertical }?.fixed == false, "the rows keep their ratio")
        let three: LayoutTree = .split(.horizontal, ratio: 0.3, first: .pane("a"), second: row("b", "c"))
        let t = PaneGeometry.layout(three, width: 951, height: 669, gap: 8, crease: fold)
        #expect(t.gaps[0].fixed && t.gaps[1].path == [.second] && !t.gaps[1].fixed && t.gaps[1].rect.width == 8)
    }

    /// A split the fold crosses near one of its edges keeps its ratio: neither side is squeezed against the fold.
    @Test func aFoldNearASplitsEdgeLeavesItAsItIs() {
        let skewed: LayoutTree = .split(.horizontal, ratio: 0.3, first: .pane("a"), second: .pane("b"))
        // The grid beside a column that takes the window's first 400 pt: the strip is 55.5 pt into it.
        let fold = PaneGeometry.Crease(at: 475.5, width: 40).from(x: 400, y: 0)
        let l = PaneGeometry.layout(skewed, width: 551, height: 669, gap: 8, crease: fold)
        #expect(!l.gaps[0].fixed && l.gaps[0].rect.width == 8 && l.gaps[0].ratio == 0.3)
    }

    // MARK: Flick

    @Test func flickFoldsTheSideItPointsTo() {
        #expect(TouchLayout.flick(translation: 30, velocity: 1200) == .second)
        #expect(TouchLayout.flick(translation: -30, velocity: -1200) == .first)
        #expect(TouchLayout.flick(translation: 200, velocity: 1200) == nil, "a long drag is a resize")
        #expect(TouchLayout.flick(translation: 30, velocity: 300) == nil, "slow")
        #expect(TouchLayout.flick(translation: 30, velocity: -1200) == nil, "turned back")
    }

    // MARK: The keyboard

    @Test func keyboardClipsOtherPlatesFromTheTopAndResizesTheFocusedChat() {
        let plate = Rect(x: 8, y: 8, width: 500, height: 600)
        #expect(TouchLayout.keyboardFit(plate: plate, keyboardTop: nil, gap: 8, header: 44, resizes: false)
                == .init(height: 600, clipTop: 0))
        #expect(TouchLayout.keyboardFit(plate: plate, keyboardTop: 400, gap: 8, header: 44, resizes: false)
                == .init(height: 384, clipTop: 216), "same size, the top 216 pt clipped")
        #expect(TouchLayout.keyboardFit(plate: plate, keyboardTop: 400, gap: 8, header: 44, resizes: true)
                == .init(height: 384, clipTop: 0), "resized to what is left")
        let above = Rect(x: 8, y: 8, width: 500, height: 300)
        #expect(TouchLayout.keyboardFit(plate: above, keyboardTop: 400, gap: 8, header: 44, resizes: false)
                == .init(height: 300, clipTop: 0), "clear of the keyboard: untouched")
        let below = Rect(x: 8, y: 380, width: 500, height: 228)
        #expect(TouchLayout.keyboardFit(plate: below, keyboardTop: 400, gap: 8, header: 44, resizes: false)
                == .init(height: 228, clipTop: 0), "no room for its header: left under the keyboard")
    }

    // MARK: Taps

    @Test func firstTapInAnUnfocusedPlateOnlyFocuses() {
        #expect(!TouchLayout.tapRaisesKeyboard(plateFocused: false, keyboardUp: false))
        #expect(TouchLayout.tapRaisesKeyboard(plateFocused: true, keyboardUp: false))
        #expect(TouchLayout.tapRaisesKeyboard(plateFocused: false, keyboardUp: true), "focus and keyboard move together")
    }

    @Test func swipeDownTakesTheKeyboardOnlyWhenItReachesIt() {
        let content = Rect(x: 8, y: 52, width: 492, height: 400)
        func takes(_ start: (Double, Double), _ y: Double, _ v: Double, _ top: Double? = 500) -> Bool {
            TouchLayout.swipeTakesKeyboardDown(start: start, y: y, velocityY: v, content: content, keyboardTop: top)
        }
        #expect(!takes((100, 200), 450, 600), "above the keyboard: the content scrolls")
        #expect(takes((100, 200), 505, 600))
        #expect(!takes((100, 200), 505, -300), "moving up")
        #expect(!takes((600, 200), 505, 600), "started outside the focused plate's content")
        #expect(!takes((100, 200), 505, 600, nil), "no docked keyboard")
    }

    // MARK: Trees

    @Test func subtreesAndRatios() {
        #expect(three.node(at: [.second, .first]) == .pane("b"))
        #expect(three.node(at: [.first, .first]) == nil)
        let set = three.setting(ratio: 0.5, at: [.second])
        #expect(set.split(at: [.second])?.ratio == 0.5 && set.split(at: [])?.ratio == 0.6)
    }
}

/// Folds are this window's own and never take the focused pane or every pane.
@Suite("Pane folds") @MainActor
struct PaneFoldTests {
    let tab = TabInfo(id: "t1", workspaceId: "w1", runtimeId: "r1", label: "one", paneIds: ["a", "b", "c"],
                      layout: .split(.horizontal, ratio: 0.5, first: .pane("a"),
                                     second: .split(.vertical, ratio: 0.5, first: .pane("b"), second: .pane("c"))))

    @Test func foldAndUnfold() {
        let w = WindowState(id: "folds", storage: MemoryStorage())
        w.focusPane("a", in: "t1")
        w.fold(["b"], in: tab)
        #expect(w.pinnedFolds(in: tab) == ["b"])
        w.fold(["a"], in: tab)
        #expect(w.pinnedFolds(in: tab) == ["b"], "the focused pane never folds")
        w.fold(["c"], in: tab)
        #expect(w.pinnedFolds(in: tab) == ["b", "c"])
        w.focusPane("c", in: "t1")
        #expect(w.pinnedFolds(in: tab) == ["b"], "focusing a folded pane opens it")
        w.unfold("b", in: "t1")
        #expect(w.pinnedFolds(in: tab).isEmpty)
    }

    @Test func neverEveryPane() {
        let w = WindowState(id: "folds-all", storage: MemoryStorage())
        let two = TabInfo(id: "t2", workspaceId: "w1", runtimeId: "r1", label: "two", paneIds: ["a", "b"],
                          layout: .split(.horizontal, ratio: 0.5, first: .pane("a"), second: .pane("b")))
        w.focusPane("a", in: "t2")
        w.fold(["b"], in: two)
        #expect(w.pinnedFolds(in: two) == ["b"])
        var gone = two
        gone.paneIds = ["b"]
        #expect(w.pinnedFolds(in: gone).isEmpty, "a tab left with its folded pane alone shows it")
    }
}
