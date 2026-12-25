import Foundation
import Testing
@testable import AppState

/// Pane folding: which panes a pane area shows at the fold threshold.
/// 8 × 16 pt cells, a 44 pt header line, 6 pt inset, 8 pt gaps: a plate needs
/// 364 pt of width and 210 pt of height for 44 × 10 cells (396 × 242 for 48 × 12).
@Suite("Pane fit") @MainActor
struct PaneFitTests {
    typealias Rect = PaneGeometry.Rect
    let two: LayoutTree = .split(.horizontal, ratio: 0.5, first: .pane("a"), second: .pane("b"))
    /// Three panes stacked, a third each.
    let column: LayoutTree = .split(.vertical, ratio: 1.0 / 3, first: .pane("a"),
                                    second: .split(.vertical, ratio: 0.5, first: .pane("b"), second: .pane("c")))

    func close(_ a: Rect, _ b: Rect) -> Bool {
        abs(a.x - b.x) < 0.001 && abs(a.y - b.y) < 0.001 && abs(a.width - b.width) < 0.001 && abs(a.height - b.height) < 0.001
    }

    func fit(_ tree: LayoutTree, _ width: Double, _ height: Double, focused: String?, recent: [String] = [],
             pinned: Set<String> = [], previous: PaneFit? = nil,
             threshold: TouchLayout.FoldThreshold = .touch) -> PaneFit {
        PaneFit.fit(tree, width: width, height: height, gap: 8, line: 44, inset: 6, cellWidth: 8, cellHeight: 16,
                    threshold: threshold, focused: focused, recent: recent, pinned: pinned, previous: previous)
    }

    /// A fold that divides the area left and right (a foldable screen partly open, held as a book): two columns
    /// stay side by side, one on each side of it, though neither side has the threshold's columns; without the
    /// fold the same area draws them one over the other. Columns inside one side still stack.
    @Test func columnsDividedByAFoldStaySideBySide() {
        // 951 × 600 pt, the fold's strip from 455.5 to 495.5: 447.5 pt of plate on each side, 54 columns of 8 pt
        // less the plate's sides; with 10.5 pt cells it is 41, under the threshold's 44.
        func fit(_ tree: LayoutTree, crease: PaneGeometry.Crease?, previous: PaneFit? = nil) -> PaneFit {
            PaneFit.fit(tree, width: 951, height: 600, gap: 8, line: 44, inset: 6, cellWidth: 10.5, cellHeight: 16,
                        threshold: .touch, focused: "a", previous: previous, crease: crease)
        }
        let fold = PaneGeometry.Crease(at: 475.5, width: 40)
        #expect(fit(two, crease: nil) == PaneFit(stacked: [[]]), "no fold: too narrow, one over the other")
        #expect(fit(two, crease: fold) == .none, "one on each side of the fold")
        #expect(fit(two, crease: fold, previous: PaneFit(stacked: [[]])) == .none, "back side by side as the fold starts to divide")
        let three: LayoutTree = .split(.horizontal, ratio: 0.5, first: .pane("a"), second: .split(.horizontal, ratio: 0.5, first: .pane("b"), second: .pane("c")))
        #expect(fit(three, crease: fold) == PaneFit(stacked: [[.second]]), "the columns inside one side stack there")
        // A fold across divides above and below: columns are as without it.
        #expect(fit(two, crease: .init(axis: .vertical, at: 300, width: 40)) == PaneFit(stacked: [[]]))
    }

    @Test func aLayoutThatFitsShowsAsHerdrHasIt() {
        #expect(fit(two, 1008, 616, focused: "a") == .none)
        #expect(fit(column, 600, 1000, focused: "a") == .none)
    }

    @Test func aColumnShowsTheFocusedThenTheMostRecentlyUsed() {
        // 500 pt of plate height: three plates of 161 pt do not fit, two of 220 pt and a line do.
        let f = fit(column, 600, 516, focused: "a", recent: ["a", "c"])
        #expect(f == PaneFit(folded: ["b"]))
        let l = PaneGeometry.layout(column, width: 600, height: 516, gap: 8, folded: f.folded, line: 44)
        #expect(l.panes.map(\.id) == ["a", "b", "c"], "Herdr's order")
        #expect(close(l.panes[0].rect, Rect(x: 8, y: 8, width: 584, height: 220)))
        #expect(l.panes[1].folded && close(l.panes[1].rect, Rect(x: 8, y: 236, width: 584, height: 44)))
        #expect(close(l.panes[2].rect, Rect(x: 8, y: 288, width: 584, height: 220)), "the shown panes share the rest in their ratios")
        #expect(l.gaps.isEmpty)
    }

    @Test func openingAFoldedPaneFoldsTheOneUsedLongestAgo() {
        // b was folded; tapped, it is focused and most recent: c, used before a, folds in its place.
        #expect(fit(column, 600, 516, focused: "b", recent: ["b", "a", "c"], previous: PaneFit(folded: ["b"])) == PaneFit(folded: ["c"]))
    }

    @Test func theFocusedPaneNeverFolds() {
        // 284 pt wide: under 44 columns even alone.
        let f = fit(two, 300, 616, focused: "b")
        #expect(f.folded == ["a"])
        #expect(fit(column, 600, 300, focused: "c").folded == ["a", "b"])
    }

    @Test func aTooNarrowRowSplitBecomesAColumn() {
        // Two sides of 198 pt (23 columns) side by side; stacked, each is 404 pt wide and 438 pt high.
        let f = fit(two, 420, 900, focused: "a")
        #expect(f == PaneFit(stacked: [[]]))
        let l = PaneGeometry.layout(two, width: 420, height: 900, gap: 8, stacked: f.stacked)
        #expect(l.panes[0].rect == Rect(x: 8, y: 8, width: 404, height: 438))
        #expect(l.panes[1].rect == Rect(x: 8, y: 454, width: 404, height: 438))
        #expect(l.gaps.count == 1 && l.gaps[0].axis == .vertical && l.gaps[0].fixed, "Yahui's display: not dragged")
        // Too short for both stacked: the one not focused folds to its line.
        #expect(fit(two, 420, 400, focused: "b") == PaneFit(folded: ["a"], stacked: [[]]))
    }

    @Test func foldsComeBackOnlyWithRoomToSpare() {
        // 664 pt of plate height: three plates of 216 pt pass 10 rows but not 12.
        #expect(fit(column, 600, 680, focused: "a") == .none)
        #expect(fit(column, 600, 680, focused: "a", recent: ["c"], previous: PaneFit(folded: ["b"])) == PaneFit(folded: ["b"]))
        // 744 pt: 242 pt each, 12 rows.
        #expect(fit(column, 600, 760, focused: "a", previous: PaneFit(folded: ["b"])) == .none)
        // Sides of 380 pt (46 columns): side by side, unless stacked before (48 needed to go back).
        #expect(fit(two, 784, 900, focused: "a") == .none)
        #expect(fit(two, 784, 900, focused: "a", previous: PaneFit(stacked: [[]])) == PaneFit(stacked: [[]]))
        #expect(fit(two, 840, 900, focused: "a", previous: PaneFit(stacked: [[]])) == .none)
    }

    @Test func theMacThresholdIsLower() {
        #expect(fit(column, 600, 516, focused: "a", threshold: .mac) == .none)
        #expect(fit(column, 600, 516, focused: "a", threshold: .touch) != .none)
    }

    @Test func panesFoldedByHandStayFolded() {
        #expect(fit(column, 600, 1000, focused: "a", pinned: ["c"]) == PaneFit(folded: ["c"]))
        #expect(fit(column, 600, 1000, focused: "a", pinned: ["a"]) == .none, "not the focused pane")
    }

    @Test func noCellSizeFoldsOnlyByHand() {
        let f = PaneFit.fit(column, width: 600, height: 300, gap: 8, line: 44, inset: 6, cellWidth: 0, cellHeight: 0,
                            threshold: .touch, focused: "a", pinned: ["b"])
        #expect(f == PaneFit(folded: ["b"]))
    }

    @Test func aFoldedSideOfARowRunGoesAboveTheShownSides() {
        let row: LayoutTree = .split(.horizontal, ratio: 1.0 / 3, first: .pane("a"),
                                     second: .split(.horizontal, ratio: 0.5, first: .pane("b"), second: .pane("c")))
        let l = PaneGeometry.layout(row, width: 1008, height: 616, gap: 8, folded: ["a"], line: 44)
        #expect(l.panes[0] == PaneGeometry.Plate(id: "a", rect: Rect(x: 8, y: 8, width: 992, height: 44), folded: true))
        #expect(close(l.panes[1].rect, Rect(x: 8, y: 60, width: 492, height: 548)))
        #expect(close(l.panes[2].rect, Rect(x: 508, y: 60, width: 492, height: 548)))
    }

    @Test func focusingRecordsRecency() {
        let w = WindowState(id: "recent", storage: MemoryStorage())
        w.focusPane("a", in: "t1")
        w.focusPane("c", in: "t1")
        w.focusPane("a", in: "t1")
        #expect(w.recentPanes(in: "t1") == ["a", "c"])
        w.setPaneFit(PaneFit(folded: ["b"]), in: "t1")
        #expect(w.paneFit(in: "t1") == PaneFit(folded: ["b"]))
    }
}
