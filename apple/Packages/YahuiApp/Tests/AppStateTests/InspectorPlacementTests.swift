import Foundation
import Testing
@testable import AppState

@Suite("Inspector placement")
struct InspectorPlacementTests {
    /// What the iPad passes (`InspectorPlacementTracker`): the default 13 pt pane font's cell (about
    /// 10.5 pt), a terminal's 14 pt inset on touch, the 8 pt gap, and the panel's room (290 pt and its
    /// 8 pt inset from the window's edge).
    private let fit = InspectorFit(cellWidth: 10.5, plateInset: 14, gap: 8, inspectorWidth: 298)
    /// The sidebar card's room beside the plates (320 pt and its gap).
    private let sidebar = 328.0

    /// Opening it: no current placement.
    private func opened(_ window: Double, sidebar shown: Bool) -> InspectorPlacement {
        fit.placement(window: window, sidebar: shown ? sidebar : 0, current: nil)
    }

    @Test func theLines() {
        // 2 × (44 × 10.5 + 28) + 24 = 1004 for two plates at the threshold; 1088 at 48 columns.
        #expect(fit.foldColumns == 44)
        #expect(fit.paneArea(columns: 44) == 1004)
        #expect(fit.paneArea(columns: 48) == 1088)
    }

    /// 1376 − 298 = 1078 ≥ 1004: a column with the sidebar hidden (each plate 47 columns); 1376 − 328 −
    /// 298 = 750 with it: over the plates. (Before: opening needed 1088 and it slid over at 1078.)
    @Test func thirteenInchLandscape() {
        #expect(opened(1376, sidebar: false) == .column)
        #expect(opened(1376, sidebar: true) == .slideOver)
    }

    /// 1210 − 298 = 912, 1133 − 298 = 835 and 951 − 298 = 653 are short of 1004, with the sidebar or
    /// without it.
    @Test func narrowerLandscapeWindowsSlideOver() {
        for w in [1210.0, 1194, 1133, 951] {
            #expect(opened(w, sidebar: false) == .slideOver, "\(w) without the sidebar")
            #expect(opened(w, sidebar: true) == .slideOver, "\(w) with the sidebar")
        }
    }

    @Test func portraitSlidesOver() {
        for w in [1032.0, 834, 820] {
            #expect(opened(w, sidebar: false) == .slideOver)
            #expect(opened(w, sidebar: true) == .slideOver)
        }
    }

    @Test func duoFlatSlidesOver() {
        // The inner screen held wide (951 pt, 867 beside the system's bar on the side) and held tall.
        for w in [951.0, 867, 669] {
            #expect(opened(w, sidebar: false) == .slideOver)
            #expect(opened(w, sidebar: true) == .slideOver)
        }
    }

    /// Opening it and keeping a column take the threshold itself: two plates of exactly 44 columns.
    @Test func aColumnNeedsTwoPlatesAtTheFoldThreshold() {
        for current in [nil, InspectorPlacement.column] {
            #expect(fit.placement(window: 298 + 1004, sidebar: 0, current: current) == .column)
            #expect(fit.placement(window: 298 + 1003, sidebar: 0, current: current) == .slideOver)
        }
    }

    /// While the window is being resized, a slide-over needs 4 more columns per plate to be a column again.
    @Test func aSlideOverNeedsFourMoreColumnsPerPlate() {
        #expect(fit.placement(window: 298 + 1087, sidebar: 0, current: .slideOver) == .slideOver)
        #expect(fit.placement(window: 298 + 1088, sidebar: 0, current: .slideOver) == .column)
    }

    @Test func aWidthBetweenTheLinesKeepsThePlacementAndOpensAsAColumn() {
        let w = 298.0 + 1040
        #expect(fit.placement(window: w, sidebar: 0, current: .column) == .column)
        #expect(fit.placement(window: w, sidebar: 0, current: .slideOver) == .slideOver)
        #expect(fit.placement(window: w, sidebar: 0, current: nil) == .column)
    }

    /// 13" landscape, a column with the sidebar hidden; the sidebar comes in (decided afresh: not a
    /// resize), then goes again: a column again.
    @Test func theSidebarComingAndGoing() {
        #expect(opened(1376, sidebar: false) == .column)
        #expect(fit.placement(window: 1376, sidebar: sidebar, current: nil) == .slideOver)
        #expect(fit.placement(window: 1376, sidebar: 0, current: nil) == .column)
    }

    /// The cell decides: a larger font needs more room, a smaller one less.
    @Test func theFontMovesTheLine() {
        var big = fit
        big.cellWidth = 12
        #expect(big.placement(window: 1376, sidebar: 0, current: nil) == .slideOver, "1078 < 2 × (528 + 28) + 24 = 1136")
        var small = fit
        small.cellWidth = 9
        #expect(small.placement(window: 1210, sidebar: 0, current: nil) == .column, "912 ≥ 2 × (396 + 28) + 24 = 872")
    }

    /// A file opened in the viewer closes a slide-over (it would lie over the file) and leaves a column.
    @MainActor @Test func aFileOpenedClosesASlideOverOnly() {
        let w = WindowState(id: "inspector-file-opened", storage: MemoryStorage())
        w.inspectorVisible = true
        w.fileOpened(inspector: .column)
        #expect(w.inspectorVisible, "a column stays")
        w.fileOpened(inspector: nil)
        #expect(w.inspectorVisible)
        w.fileOpened(inspector: .slideOver)
        #expect(!w.inspectorVisible, "a slide-over closes")
    }
}
