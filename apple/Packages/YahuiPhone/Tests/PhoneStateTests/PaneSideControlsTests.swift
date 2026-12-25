import Foundation
import Testing
@testable import PhoneState

// The pane screen's back circle and pane button on a device whose system keeps its bar on a side of the screen.

@Suite struct PaneSideControlsTests {
    /// The bar's room beside a 382 pt wide content on a 466 × 678 pt screen: 48 wide, under the status marks.
    static let bar = CGRect(x: 394, y: 174, width: 48, height: 470)

    /// No bar on a side: the buttons stay in the top row.
    @Test func withoutABarOnTheSideTheButtonsStayInTheTopRow() {
        #expect(PaneSideControls(bar: nil, showsBack: true) == nil)
    }

    /// The back circle at the top of the bar's room, in the middle of its width (where the system stands a pushed
    /// screen's back button), the pane button one pitch under it; both whole in the room.
    @Test func backAtTheTopOfTheBarsRoomAndThePaneButtonUnderIt() throws {
        let c = try #require(PaneSideControls(bar: Self.bar, showsBack: true))
        #expect(c.back == CGPoint(x: 418, y: 198))
        #expect(c.paneButton == CGPoint(x: 418, y: 250))
        #expect(Self.bar.contains(c.paneButtonFrame))
        #expect(c.paneButtonFrame == CGRect(x: 396, y: 228, width: 44, height: 44))
    }

    /// A screen without a back circle: the pane button takes the first place.
    @Test func withoutBackThePaneButtonIsFirst() throws {
        let c = try #require(PaneSideControls(bar: Self.bar, showsBack: false))
        #expect(c.back == nil && c.paneButton == CGPoint(x: 418, y: 198))
    }

    /// A room too small for the buttons: they stay in the top row.
    @Test func aRoomTooSmallKeepsTheTopRow() {
        #expect(PaneSideControls(bar: CGRect(x: 394, y: 174, width: 48, height: 90), showsBack: true) == nil)
        #expect(PaneSideControls(bar: CGRect(x: 394, y: 174, width: 48, height: 90), showsBack: false) != nil)
        #expect(PaneSideControls(bar: CGRect(x: 394, y: 174, width: 30, height: 470), showsBack: true) == nil)
    }
}
