import CoreGraphics
import Testing
@testable import PaneLayout

/// A disabled control's reason (`hoverTip`) opens just below the control, centred on it, and stays
/// inside the area it is drawn over: pushed in from either side, and above the control when it does
/// not fit below.
@Suite("Hover tip placement")
struct HoverTipPlacementTests {
    private let area = CGSize(width: 1000, height: 700)
    private let tip = CGSize(width: 200, height: 40)
    private let gap = HoverTipPlacement.gap, margin = HoverTipPlacement.margin

    @Test func belowTheControlCentredOnIt() {
        let control = CGRect(x: 400, y: 50, width: 20, height: 20)
        let o = HoverTipPlacement.origin(anchor: control, tip: tip, container: area)
        #expect(o.y == control.maxY + gap, "its top just below the control")
        #expect(o.x + tip.width / 2 == control.midX, "centred on the control")
    }

    @Test func aControlAtTheRightEdgeKeepsTheTipInside() {
        // A pane header's mode button at the window's right edge.
        let control = CGRect(x: 975, y: 50, width: 20, height: 20)
        let o = HoverTipPlacement.origin(anchor: control, tip: tip, container: area)
        #expect(o.x + tip.width == area.width - margin, "its right side inside")
        #expect(o.y == control.maxY + gap)
    }

    @Test func aControlAtTheLeftEdgeKeepsTheTipInside() {
        let control = CGRect(x: 2, y: 50, width: 20, height: 20)
        let o = HoverTipPlacement.origin(anchor: control, tip: tip, container: area)
        #expect(o.x == margin, "its left side inside")
    }

    @Test func noRoomBelowGoesAbove() {
        let control = CGRect(x: 400, y: 670, width: 20, height: 20)
        let o = HoverTipPlacement.origin(anchor: control, tip: tip, container: area)
        #expect(o.y + tip.height == control.minY - gap, "its bottom just above the control")
    }

    @Test func noRoomEitherWayStaysBelow() {
        let short = CGSize(width: 1000, height: 60)
        let control = CGRect(x: 400, y: 20, width: 20, height: 20)
        let o = HoverTipPlacement.origin(anchor: control, tip: tip, container: short)
        #expect(o.y == control.maxY + gap)
    }
}
