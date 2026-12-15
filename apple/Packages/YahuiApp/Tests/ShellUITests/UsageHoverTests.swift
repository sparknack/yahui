#if os(macOS)
import AppState
import CoreGraphics
import Testing
@testable import ShellUI

/// The usage slot is one hover region: the card is the one of the meter or the ring the pointer is
/// on, and it goes when the pointer leaves the slot or when that view goes away while the pointer
/// rests on it (such a view reports no leave). It does not come back with the view.
@Suite("Usage hover")
struct UsageHoverTests {
    /// Two meters side by side, and the ring, in the window (the pointer's space).
    private let a = CGRect(x: 100, y: 600, width: 40, height: 22)
    private let b = CGRect(x: 146, y: 600, width: 40, height: 22)
    private let ring = CGRect(x: 170, y: 603, width: 16, height: 16)
    private let shown = [ProviderUsageInfo(machineId: "machine-a", agentKind: "codex", account: "first@example.com", windows: []),
                         ProviderUsageInfo(machineId: "machine-a", agentKind: "codex", account: "second@example.com", windows: [])]

    private func on(_ r: CGRect) -> CGPoint { CGPoint(x: r.midX, y: r.midY) }

    /// The two meters drawn, the pointer on the first.
    private func onFirstMeter() -> UsageHover {
        var h = UsageHover()
        h.drawn([shown[0].id: a, shown[1].id: b])
        h.pointer(on(a))
        return h
    }

    @Test func theCardIsTheOneOfTheMeterThePointerIsOn() {
        var h = onFirstMeter()
        #expect(h.card(shown) == [shown[0]])
        h.pointer(on(b))
        #expect(h.card(shown) == [shown[1]])
        h.pointer(CGPoint(x: 143, y: 611))
        #expect(h.card(shown).isEmpty, "between the meters")
        h.pointer(on(a))
        h.pointer(nil)
        #expect(h.card(shown).isEmpty, "out of the slot")
    }

    @Test func theRingsCardIsEveryShownProvider() {
        var h = UsageHover()
        h.drawn([UsageHover.ring: ring])
        h.pointer(on(ring))
        #expect(h.card(shown) == shown)
    }

    @Test func aMeterThatLeavesTheListTakesItsCardAlong() {
        var h = onFirstMeter()
        h.drawn([shown[1].id: b])
        #expect(h.card(shown).isEmpty, "gone while the pointer rests on it")
        h.drawn([shown[0].id: a, shown[1].id: b])
        #expect(h.card(shown).isEmpty, "back, the pointer elsewhere")
    }

    @Test func theSlotSwitchingToTheRingAndBackLeavesNoCard() {
        var h = onFirstMeter()
        h.drawn([UsageHover.ring: ring])
        #expect(h.card(shown).isEmpty, "the ring, the pointer not on it")
        h.drawn([shown[0].id: a, shown[1].id: b])
        #expect(h.card(shown).isEmpty, "the meters again")
    }

    @Test func theRingThatGoesTakesItsCardAlong() {
        var h = UsageHover()
        h.drawn([UsageHover.ring: ring])
        h.pointer(on(ring))
        h.drawn([:])
        #expect(h.card(shown).isEmpty, "the ring's last window reset")
        h.drawn([UsageHover.ring: ring])
        #expect(h.card(shown).isEmpty, "a new reading draws it again")
    }

    @Test func theSlotThatHidesLeavesNoCard() {
        var h = onFirstMeter()
        h.pointer(nil)
        h.drawn([shown[0].id: a, shown[1].id: b])
        #expect(h.card(shown).isEmpty)
    }

    @Test func aMeterThatMovesKeepsItsCard() {
        var h = onFirstMeter()
        h.drawn([shown[0].id: a.offsetBy(dx: -30, dy: 0), shown[1].id: b])
        #expect(h.card(shown) == [shown[0]], "its percent appeared and it grew")
    }
}
#endif
