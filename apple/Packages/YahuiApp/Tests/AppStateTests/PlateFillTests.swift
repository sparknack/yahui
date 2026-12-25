import Foundation
import Testing
@testable import AppState

/// The tab size a view reports makes every shown terminal fill its plate, also where the grid draws the
/// panes otherwise than Herdr has them (stacked, folded, on the crease). 8 × 16 pt cells, a 44 pt header,
/// 8 pt gaps, 6 pt at the bottom; terminals keep 14 pt at each side where `side` is given.
@Suite("Plate fill")
struct PlateFillTests {
    typealias Rect = PaneGeometry.Rect
    let two: LayoutTree = .split(.horizontal, ratio: 0.5, first: .pane("a"), second: .pane("b"))

    /// The size each shown pane gets at the reported tab size, and the cells its plate holds.
    func fill(_ tree: LayoutTree, _ width: Double, _ height: Double, side: Double? = nil, folded: Set<String> = [],
              stacked: Set<[SplitStep]> = [], crease: PaneGeometry.Crease? = nil)
        -> (tab: (cols: Int, rows: Int), panes: [String: (got: (cols: Int, rows: Int), room: (cols: Int, rows: Int))]) {
        let tab = PaneGeometry.viewSize(tree, areaWidth: width, areaHeight: height, gap: 8, header: 44, inset: 6, side: side,
                                        cellWidth: 8, cellHeight: 16, folded: folded, stacked: stacked, crease: crease)
        let sizes = PaneGeometry.cellSizes(tree, cols: tab.cols, rows: tab.rows)
        var out: [String: (got: (cols: Int, rows: Int), room: (cols: Int, rows: Int))] = [:]
        for p in PaneGeometry.layout(tree, width: width, height: height, gap: 8, folded: folded, line: 44, stacked: stacked,
                                     crease: crease).panes where !p.folded {
            out[p.id] = (sizes[p.id]!, TouchLayout.cells(plate: p.rect, header: 44, inset: 6, side: side, cellWidth: 8, cellHeight: 16))
        }
        return (tab, out)
    }

    /// A left/right split drawn stacked (a narrow window): Herdr gives each side half the columns and all
    /// the rows, so the tab is twice as wide as one plate and as high as one; both terminals fill.
    @Test func aStackedSplitsTerminalsFillTheirPlates() {
        let f = fill(two, 420, 900, side: 14, stacked: [[]])
        for id in ["a", "b"] {
            let p = f.panes[id]!
            #expect(p.got == p.room, "\(id): \(p.got) in a plate of \(p.room)")
        }
        #expect(f.panes["a"]!.room == (cols: 47, rows: 24))
        #expect(f.tab == (cols: 95, rows: 24))
    }

    /// A view that sizes each terminal gets each shown pane's plate content (`paneCells`, the same
    /// parameters as `viewSize`): both sides of a stacked split as wide as their plates, not half a tab
    /// size each; a folded pane is not listed; a plate too small for 2 × 2 still asks for 2 × 2.
    @Test func eachTerminalsOwnSizeIsItsPlate() {
        func cells(_ tree: LayoutTree, _ width: Double, _ height: Double, folded: Set<String> = [],
                   stacked: Set<[SplitStep]> = []) -> [String: TerminalCells] {
            PaneGeometry.paneCells(tree, areaWidth: width, areaHeight: height, gap: 8, header: 44, inset: 6, side: 14,
                                   cellWidth: 8, cellHeight: 16, folded: folded, stacked: stacked)
        }
        let stacked = cells(two, 420, 900, stacked: [[]])
        #expect(stacked == ["a": TerminalCells(cols: 47, rows: 24), "b": TerminalCells(cols: 47, rows: 24)])
        let side = cells(two, 1000, 900)
        for p in PaneGeometry.layout(two, width: 1000, height: 900, gap: 8, line: 44).panes {
            let room = TouchLayout.cells(plate: p.rect, header: 44, inset: 6, side: 14, cellWidth: 8, cellHeight: 16)
            #expect(side[p.id] == TerminalCells(cols: room.cols, rows: room.rows), "\(p.id)")
        }
        let three: LayoutTree = .split(.vertical, ratio: 0.5, first: two, second: .pane("c"))
        #expect(Set(cells(three, 1000, 900, folded: ["c"]).keys) == ["a", "b"])
        #expect(cells(.pane("a"), 30, 60)["a"] == TerminalCells(cols: 2, rows: 2))
    }

    /// A maximized pane's terminal gets the whole plate area it is drawn in; the panes hidden behind it are
    /// not listed (they keep their sizes). Restored, every pane is its own plate again.
    @Test func aMaximizedPanesTerminalIsThePlateArea() {
        let left: LayoutTree = .split(.vertical, ratio: 0.5, first: .pane("d"), second: .pane("i"))
        let right: LayoutTree = .split(.vertical, ratio: 0.5, first: .pane("e"), second: .pane("f"))
        let five: LayoutTree = .split(.horizontal, ratio: 0.25, first: left,
                                      second: .split(.horizontal, ratio: 0.33, first: .pane("h"), second: right))
        func cells(_ maximized: String?) -> [String: TerminalCells] {
            PaneGeometry.paneCells(five, areaWidth: 1012, areaHeight: 752, gap: 8, header: 44, inset: 6, side: 6,
                                   cellWidth: 8, cellHeight: 16, maximized: maximized)
        }
        let whole = TouchLayout.cells(plate: PaneGeometry.plateArea(1012, 752, gap: 8), header: 44, inset: 6, side: 6,
                                      cellWidth: 8, cellHeight: 16)
        let tiled = cells(nil)
        #expect(Set(tiled.keys) == ["d", "i", "h", "e", "f"])
        #expect(tiled["h"]!.cols < whole.cols / 2)
        #expect(cells("h") == ["h": TerminalCells(cols: whole.cols, rows: whole.rows)], "only h, at the plate area's size")
        #expect(cells("q") == tiled, "a pane not in the tab maximizes nothing")
    }

    /// Drawn stacked, both sides of a skewed split get the same height (Herdr gives them the same rows);
    /// the side with the larger share fills its width, the other shows its share of the columns.
    @Test func aSkewedStackedSplitKeepsEqualHeights() {
        let skewed: LayoutTree = .split(.horizontal, ratio: 0.7, first: .pane("a"), second: .pane("b"))
        let l = PaneGeometry.layout(skewed, width: 420, height: 900, gap: 8, line: 44, stacked: [[]])
        #expect(l.panes[0].rect.height == l.panes[1].rect.height)
        let f = fill(skewed, 420, 900, side: 14, stacked: [[]])
        #expect(f.panes["a"]!.got == f.panes["a"]!.room)
        #expect(f.panes["b"]!.got.rows == f.panes["b"]!.room.rows)
        #expect(f.panes["b"]!.got.cols == 20 && f.panes["b"]!.room.cols == 47, "b's share: 3/7 of a's columns")
    }

    /// A pane above a stacked split: the split's side is drawn twice as high as Herdr's ratio says (each of
    /// its panes needs all of its rows), its gap is Yahui's own, and all three terminals fill their plates'
    /// height. In width only the pane above fills: Herdr gives it all the tab's columns and each stacked
    /// pane half of them, all drawn as wide as the grid (no one tab size fills all three).
    @Test func aPaneAboveAStackedSplitGetsTheRowsItNeeds() {
        let tree: LayoutTree = .split(.vertical, ratio: 0.5, first: .pane("top"), second: two)
        let l = PaneGeometry.layout(tree, width: 600, height: 1000, gap: 8, line: 44, stacked: [[.second]])
        let fixed = l.gaps.filter(\.fixed).count
        #expect(fixed == 2 && l.gaps.count == 2, "both gaps are Yahui's display")
        let top = l.panes.first { $0.id == "top" }!.rect
        #expect(abs(top.height - (984 - 8) / 3) < 0.001, "a third of the height: the stacked side needs twice its rows")
        let f = fill(tree, 600, 1000, stacked: [[.second]])
        for (id, p) in f.panes {
            #expect(p.got.rows == p.room.rows, "\(id): \(p.got.rows) rows in a plate of \(p.room.rows)")
            #expect(p.got.cols <= p.room.cols, "\(id): \(p.got.cols) columns in a plate of \(p.room.cols)")
        }
        #expect(f.panes["top"]!.got.cols == f.panes["top"]!.room.cols)
        #expect(f.panes["a"]!.got.cols == (f.tab.cols - 1) / 2, "a stacked pane: its share of the columns")
        // Without a stacked split the gap stays Herdr's and can be dragged.
        let herdrs = PaneGeometry.layout(tree, width: 600, height: 1000, gap: 8, line: 44).gaps.filter(\.fixed).count
        #expect(herdrs == 0)
    }

    /// A pane beside a folded one is drawn as high as both: the tab reports more rows than the area holds,
    /// so the shown terminal (half of them, in Herdr) fills its plate.
    @Test func aPaneBesideAFoldedOneFillsItsPlate() {
        let column: LayoutTree = .split(.vertical, ratio: 0.5, first: .pane("a"), second: .pane("b"))
        let f = fill(column, 1008, 616, folded: ["b"])
        #expect(f.panes["b"] == nil)
        #expect(f.panes["a"]!.got.rows == f.panes["a"]!.room.rows && f.panes["a"]!.room.rows == 31)
        #expect(f.tab.rows > 34, "more than the plate area's 34 rows")
    }

    /// Columns split on a foldable screen's crease (not at Herdr's ratio): no terminal is wider than its
    /// plate, and the side with the larger share fills it.
    @Test func columnsOnTheCreaseNeverOverflow() {
        let skewed: LayoutTree = .split(.horizontal, ratio: 0.3, first: .pane("a"), second: .pane("b"))
        let f = fill(skewed, 1008, 616, crease: .init(at: 504))
        for (id, p) in f.panes { #expect(p.got.cols <= p.room.cols, "\(id): \(p.got.cols) columns in \(p.room.cols)") }
        #expect(f.panes["b"]!.got.cols == f.panes["b"]!.room.cols)
    }

    /// Laid out as Herdr has it, the size is as before: the plate area less the gaps.
    @Test func herdrsOwnArrangementIsUnchanged() {
        let f = fill(two, 1008, 616)
        #expect(f.tab == (cols: 121, rows: 34))
        let single = fill(.pane("a"), 1008, 616)
        #expect(single.tab == (cols: 122, rows: 34))
    }

    /// Terminals keep `side` at each side and the bottom inset below: the header's leading line.
    @Test func theSideInsetCountsAtBothSides() {
        let r = Rect(x: 0, y: 0, width: 400, height: 300)
        #expect(TouchLayout.cells(plate: r, header: 44, inset: 6, side: 14, cellWidth: 8, cellHeight: 16) == (cols: 46, rows: 15))
        #expect(TouchLayout.cells(plate: r, header: 44, inset: 6, cellWidth: 8, cellHeight: 16) == (cols: 48, rows: 15))
        // A dock that fits with 6 pt sides may not with 14 pt sides.
        #expect(TouchDrop.fits(width: 740, height: 600, direction: .left, gap: 8, header: 44, inset: 6, cellWidth: 8, cellHeight: 16))
        #expect(!TouchDrop.fits(width: 740, height: 600, direction: .left, gap: 8, header: 44, inset: 6, side: 14,
                                cellWidth: 8, cellHeight: 16))
    }
}
