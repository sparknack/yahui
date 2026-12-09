#if os(macOS)
import CoreGraphics
import Testing
@testable import ShellUI

/// The usage card opens above the sidebar footer's slot and stays inside the window: in a tall
/// window its bottom sits just above the slot; in a short one it moves down over the slot, its top
/// below the window's top; taller than the whole window it is cut to it.
@Suite("Usage card placement")
struct UsageCardPlacementTests {
    /// A slot 20 pt tall whose bottom is 10 pt above the bottom of a window `height` tall.
    private func place(card: CGFloat, window height: CGFloat) -> (top: CGFloat, bottom: CGFloat, max: CGFloat) {
        let slotBottom = height - 10, slotTop = slotBottom - 20
        let p = UsageCardPlacement(cardHeight: card, slotTop: slotTop, slotBottom: slotBottom)
        let top = slotTop + p.offset
        return (top, top + min(card, p.maxHeight), p.maxHeight)
    }

    @Test func aboveTheSlotWhenThereIsRoom() {
        let p = place(card: 240, window: 800)
        #expect(p.bottom == 800 - 10 - 20 - UsageCardPlacement.gap, "its bottom just above the slot")
        #expect(p.top == p.bottom - 240)
        #expect(p.max >= 240, "not cut")
    }

    @Test func aShortWindowKeepsItsTopInside() {
        let p = place(card: 240, window: 260)
        #expect(p.top == UsageCardPlacement.margin, "its top inside the window")
        #expect(p.bottom <= 260 - 10 + UsageCardPlacement.gap, "never below the slot")
        #expect(p.bottom - p.top == 240, "the whole card shows")
    }

    @Test func aWindowShorterThanTheCardCutsIt() {
        let p = place(card: 400, window: 200)
        #expect(p.top == UsageCardPlacement.margin)
        #expect(p.max == 200 - 10 + UsageCardPlacement.gap - UsageCardPlacement.margin, "cut to the window")
        #expect(p.bottom == 200 - 10 + UsageCardPlacement.gap)
    }

    @Test func beforeTheSlotIsMeasuredNothingIsAboveTheWindow() {
        let p = UsageCardPlacement(cardHeight: 0, slotTop: 0, slotBottom: 0)
        #expect(p.maxHeight >= 0)
    }
}
#endif
