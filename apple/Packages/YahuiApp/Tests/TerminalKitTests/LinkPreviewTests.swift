import CoreGraphics
import Testing
import TerminalSession
@testable import TerminalKit

/// The cells the touch link menu lifts: one rectangle per row of the link, in the view's points.
@Suite("Link preview")
struct LinkPreviewTests {
    let cell = CGSize(width: 8, height: 17)

    @Test func aLinkOnOneRow() {
        let r = LinkPreview.rects(start: ViewportCell(col: 4, row: 2), end: ViewportCell(col: 7, row: 2), cols: 40, cell: cell)
        #expect(r == [CGRect(x: 32, y: 34, width: 32, height: 17)])
    }

    @Test func aLinkOfOneCell() {
        let r = LinkPreview.rects(start: ViewportCell(col: 0, row: 0), end: ViewportCell(col: 0, row: 0), cols: 40, cell: cell)
        #expect(r == [CGRect(x: 0, y: 0, width: 8, height: 17)])
    }

    @Test func aLinkOnTwoRows() {
        // From column 30 of row 5 to the row's end, then the next row up to column 9.
        let r = LinkPreview.rects(start: ViewportCell(col: 30, row: 5), end: ViewportCell(col: 9, row: 6), cols: 40, cell: cell)
        #expect(r == [CGRect(x: 240, y: 85, width: 80, height: 17), CGRect(x: 0, y: 102, width: 80, height: 17)])
    }

    @Test func theRowsBetweenAreWhole() {
        let r = LinkPreview.rects(start: ViewportCell(col: 38, row: 0), end: ViewportCell(col: 1, row: 2), cols: 40, cell: cell)
        #expect(r == [CGRect(x: 304, y: 0, width: 16, height: 17), CGRect(x: 0, y: 17, width: 320, height: 17),
                      CGRect(x: 0, y: 34, width: 16, height: 17)])
    }

    @Test func cellsPastTheGridAreClamped() {
        let r = LinkPreview.rects(start: ViewportCell(col: 45, row: 1), end: ViewportCell(col: 50, row: 1), cols: 40, cell: cell)
        #expect(r == [CGRect(x: 312, y: 17, width: 8, height: 17)])
    }

    @Test func anEndBeforeTheStartIsNothing() {
        #expect(LinkPreview.rects(start: ViewportCell(col: 5, row: 3), end: ViewportCell(col: 2, row: 3), cols: 40, cell: cell).isEmpty)
        #expect(LinkPreview.rects(start: ViewportCell(col: 5, row: 3), end: ViewportCell(col: 9, row: 2), cols: 40, cell: cell).isEmpty)
        #expect(LinkPreview.rects(start: ViewportCell(col: 0, row: 0), end: ViewportCell(col: 3, row: 0), cols: 0, cell: cell).isEmpty)
    }
}
