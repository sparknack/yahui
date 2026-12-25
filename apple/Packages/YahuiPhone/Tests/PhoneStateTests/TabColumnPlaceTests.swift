import Foundation
import Testing
@testable import PhoneState

// A tab's column over its tab bar item: the item's estimated centre until the bar is read; the column centred on
// the item while it fits inside the edges by the bar's margin, else moved in to the nearer edge's margin.

@Suite struct TabColumnPlaceTests {
    typealias Place = TabColumnPlace

    /// A 402 pt wide iPhone: the bar's capsule from 21 to 307 (the Settings circle and its gap after it); Needs you
    /// the first of four slots, Groups the fourth.
    @Test func theItemsEstimatedCentre() {
        #expect(Place.tabCenter(width: 402, slot: 0.5 / 4) == 21 + 286 * 0.125)
        #expect(Place.tabCenter(width: 402, slot: 3.5 / 4) == 21 + 286 * 0.875)
    }

    /// Room on both sides: centred on the item.
    @Test func centredWhenItFits() {
        #expect(Place.center(item: 257, width: 120, container: 402, margin: 21) == 257)
        // Exactly at the margin on either side still fits.
        #expect(Place.center(item: 81, width: 120, container: 402, margin: 21) == 81)
        #expect(Place.center(item: 321, width: 120, container: 402, margin: 21) == 321)
    }

    /// An item near the leading edge (Needs you, the first item): the column's leading edge at the margin.
    @Test func clampedAtTheLeadingEdge() {
        let c = Place.center(item: 74, width: 124, container: 402, margin: 21)
        #expect(c == 21 + 62)
        #expect(c - 124 / 2 == 21, "the leading edge at the bar's margin")
        // The iPad's sidebar: its bar's margin of 12.
        #expect(Place.center(item: 50, width: 160, container: 320, margin: 12) == 12 + 80)
    }

    /// An item near the trailing edge (Groups, with long names): the column's trailing edge at the margin.
    @Test func clampedAtTheTrailingEdge() {
        let c = Place.center(item: 300, width: 240, container: 402, margin: 21)
        #expect(c == 402 - 21 - 120)
        #expect(c + 240 / 2 == 402 - 21, "the trailing edge at the bar's margin")
        #expect(Place.center(item: 290, width: 160, container: 320, margin: 12) == 320 - 12 - 80)
    }

    /// A bar on a side of the screen (taller than wide): the column stands beside the item at its height, moved up
    /// only as far as keeps it inside the content (a 644 pt high content beside a bar 69 pt wide at the right edge
    /// of a 466 pt screen; Groups the lowest item).
    @Test func besideAnItemOfABarOnTheSide() {
        let bar = CGRect(x: 397, y: 0, width: 69, height: 678)
        let needs = Place.Item(frame: CGRect(x: 396, y: 494, width: 44, height: 58), bar: bar)
        let groups = Place.Item(frame: CGRect(x: 396, y: 594, width: 44, height: 58), bar: bar)
        #expect(needs.onSide && groups.onSide)
        #expect(!Place.Item(frame: CGRect(x: 30, y: 800, width: 70, height: 50), bar: CGRect(x: 21, y: 790, width: 286, height: 62)).onSide)
        // Needs you's two capsules (104 pt): centred on the item.
        #expect(Place.center(item: needs.frame.midY, width: 104, container: 644, margin: Place.sideMargin) == 523)
        // Groups' four capsules (220 pt) at the lowest item: its bottom edge at the margin.
        let c = Place.center(item: groups.frame.midY, width: 220, container: 644, margin: Place.sideMargin)
        #expect(c + 110 == 644 - 8)
    }

    /// Wider than the room between the margins: centred in the container, whatever the item.
    @Test func tooWideIsCentred() {
        #expect(Place.center(item: 40, width: 380, container: 402, margin: 21) == 201)
        #expect(Place.center(item: 380, width: 380, container: 402, margin: 21) == 201)
    }
}
