import CoreGraphics
import Testing
@testable import ChatHost

@Suite("ZeroKit touch press")
struct ZeroKitTouchPressTests {
    /// A held finger's point read again after the content moved under it lands on the text it landed on; a point the
    /// finger moved to is read against the content as it is; with no finger down every point is read fresh.
    @Test func aHeldPointKeepsItsPlaceWhenTheContentMovesUnderIt() {
        var points = ZeroKitTouchHeldPoints<String>()
        var under = "word"
        let p = CGPoint(x: 100, y: 300)
        #expect(points.place(atScreen: p) { under } == "word", "no finger: read")
        points.finger(down: true)
        #expect(points.place(atScreen: p) { under } == "word")
        // The content moved up under the still finger: other text is drawn there now.
        under = "later text"
        #expect(points.place(atScreen: p) { under } == "word", "the lift at the same place keeps the word")
        #expect(points.place(atScreen: CGPoint(x: 100.1, y: 299.9)) { under } == "word")
        #expect(points.place(atScreen: CGPoint(x: 100, y: 340)) { under } == "later text", "a point the finger moved to")
        points.finger(down: false)
        #expect(points.place(atScreen: p) { under } == "later text", "the lift handled: read")
        points.finger(down: true)
        #expect(points.place(atScreen: p) { under } == "later text", "a new finger reads afresh")
    }

    /// A finger held still shows the pressed look after the delay, not at once (a scroll may be starting); its lift
    /// taps and the look goes with it.
    @Test func aStillFingerLooksPressedAfterTheDelayAndItsLiftTaps() {
        var p = ZeroKitTouchPress()
        p.down("copy", at: 10)
        #expect(p.pressed(at: 10) == nil)
        #expect(p.pressed(at: 10.09) == nil)
        #expect(p.changes(after: 10.05))
        #expect(p.pressed(at: 10.11) == "copy")
        #expect(p.pressed(at: 11) == "copy")
        #expect(!p.changes(after: 10.2))
        #expect(p.lift(over: "copy", at: 11) == "copy")
        #expect(p.pressed(at: 11) == nil)
        #expect(!p.changes(after: 11))
    }

    /// A quick tap flashes the look from its lift for a moment, then it goes.
    @Test func aQuickTapFlashesThePressedLook() {
        var p = ZeroKitTouchPress()
        p.down("copy", at: 10)
        #expect(p.lift(over: "copy", at: 10.04) == "copy")
        #expect(p.pressed(at: 10.04) == "copy")
        #expect(p.pressed(at: 10.13) == "copy")
        #expect(p.changes(after: 10.13))
        #expect(p.pressed(at: 10.15) == nil)
        #expect(!p.changes(after: 10.15))
    }

    /// A finger that moves (a scroll begins) or slides off the control loses the look at once and its lift taps
    /// nothing; a finger on nothing presses nothing.
    @Test func movingOrLeavingEndsThePressWithoutATap() {
        var moved = ZeroKitTouchPress()
        moved.down("copy", at: 10)
        #expect(moved.pressed(at: 10.3) == "copy")
        moved.cancel()
        #expect(moved.pressed(at: 10.3) == nil)
        #expect(moved.lift(over: "copy", at: 10.4) == nil)
        #expect(moved.pressed(at: 10.4) == nil)

        var early = ZeroKitTouchPress()
        early.down("copy", at: 10)
        early.cancel()
        #expect(early.lift(over: "copy", at: 10.03) == nil)
        #expect(early.pressed(at: 10.05) == nil, "no flash after a cancelled touch")

        var left = ZeroKitTouchPress()
        left.down("copy", at: 10)
        left.over("copy")
        #expect(left.pressed(at: 10.2) == "copy")
        left.over("other")
        #expect(left.pressed(at: 10.2) == nil)
        left.over("copy")
        #expect(left.pressed(at: 10.2) == nil, "back over it: still ended")
        #expect(left.lift(over: "copy", at: 10.3) == nil)

        var liftedElsewhere = ZeroKitTouchPress()
        liftedElsewhere.down("copy", at: 10)
        #expect(liftedElsewhere.lift(over: nil, at: 10.05) == nil)
        #expect(liftedElsewhere.pressed(at: 10.06) == nil)

        var nothing = ZeroKitTouchPress()
        nothing.down(nil, at: 10)
        #expect(nothing.pressed(at: 10.5) == nil)
        #expect(!nothing.changes(after: 10.01))
        #expect(nothing.lift(over: nil, at: 10.5) == nil)
    }

    /// A pointer over the chat draws the region under it hovered: a frame each time that region changes (onto a
    /// control, along it, onto nothing, the content moving another one under it at rest), none for a move within it;
    /// the pointer leaving draws nothing hovered.
    @Test func aPointerDrawsTheRegionUnderItHoveredAndAsksForAFrameOnlyWhenItChanges() {
        var h = ZeroKitPointerHover()
        func frame(_ point: CGPoint?, _ hit: String?) -> Bool { h.move(to: point, over: hit) }
        #expect(!frame(CGPoint(x: 10, y: 10), nil), "over nothing: nothing to draw")
        #expect(frame(CGPoint(x: 20, y: 10), "copy:a1"))
        #expect(h.hovered == "copy:a1")
        #expect(!frame(CGPoint(x: 24, y: 12), "copy:a1"), "a move along the same control")
        #expect(h.point == CGPoint(x: 24, y: 12))
        #expect(frame(CGPoint(x: 24, y: 12), "link:a2"), "the content moved another region under it")
        #expect(h.hovered == "link:a2")
        #expect(frame(CGPoint(x: 90, y: 40), nil))
        #expect(h.hovered == nil)
        #expect(frame(CGPoint(x: 20, y: 10), "copy:a1"))
        #expect(frame(nil, "copy:a1"), "the pointer left: nothing hovered, whatever was under it")
        #expect(h.hovered == nil && h.point == nil)
        #expect(!frame(nil, nil))
    }
}
