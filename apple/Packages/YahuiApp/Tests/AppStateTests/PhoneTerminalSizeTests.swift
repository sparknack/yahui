import Foundation
import Testing
@testable import AppState

/// The tab size a phone pane screen reports: the shown pane fills the screen.
@Suite struct PhoneTerminalSizeTests {
    let cw = 8.0, ch = 17.0

    @Test func onePaneIsTheScreen() {
        let s = PaneGeometry.phoneViewSize(.pane("a"), paneId: "a", width: 400, height: 680, cellWidth: cw, cellHeight: ch)
        #expect(s.cols == 50 && s.rows == 40)
        let none = PaneGeometry.phoneViewSize(nil, paneId: "a", width: 400, height: 680, cellWidth: cw, cellHeight: ch)
        #expect(none.cols == 50 && none.rows == 40)
    }

    @Test(arguments: ["a", "b", "c"])
    func theShownPaneGetsAtLeastTheScreen(_ pane: String) {
        let tree: LayoutTree = .split(.horizontal, ratio: 0.6, first: .pane("a"),
                                      second: .split(.vertical, ratio: 0.5, first: .pane("b"), second: .pane("c")))
        let s = PaneGeometry.phoneViewSize(tree, paneId: pane, width: 400, height: 680, cellWidth: cw, cellHeight: ch)
        let got = PaneGeometry.cellSizes(tree, cols: s.cols, rows: s.rows)[pane]!
        #expect(got.cols >= 50 && got.rows >= 40, "\(pane): \(got) in \(s)")
        // Not much more than needed (one or two cells of rounding).
        #expect(got.cols <= 52 && got.rows <= 42, "\(pane): \(got) in \(s)")
    }

    @Test func noCellNoSize() {
        let s = PaneGeometry.phoneViewSize(.pane("a"), paneId: "a", width: 400, height: 680, cellWidth: 0, cellHeight: 0)
        #expect(s.cols == 80 && s.rows == 24)
    }
}
