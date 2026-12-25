import UIKit
import XCTest

/// A tap while a chat plate's conversation still moves after a flick.
extension PadZeroKitChatTests {
    /// One plate on the long demo, read back from the end so the Latest pill shows; a fast flick toward the start and,
    /// while it decelerates, one tap on the pill: the motion runs on under the finger, the tap turns it into the
    /// motion to the end, and within a second of the finger's down the conversation is at its end with the pill gone.
    /// One tap in all. Picture: zk-pad-latest-while-moving.
    func testOneTapOnLatestWhileItDeceleratesGoesToTheEnd() throws {
        app.launchEnvironment["YAHUI_UITEST_DEMO_LONG"] = "1"
        open(dark: false, plates: 1)
        guard let c = chats().first else { return XCTFail("the plate's chat") }
        func at(_ dx: CGFloat, _ dy: CGFloat) -> XCUICoordinate { c.coordinate(withNormalizedOffset: CGVector(dx: dx, dy: dy)) }
        at(0.5, 0.3).press(forDuration: 0.05, thenDragTo: at(0.5, 0.75), withVelocity: .slow, thenHoldForDuration: 0.3)
        XCTAssertTrue(waitFor(8) { self.reading(c, "dec") == "0" && self.reading(c, "moving") == "0" }, "at rest, read back")
        let pill = wait(el("latest-pill"), 5, "the Latest pill").frame
        let taps = Int(reading(c, "taps") ?? "") ?? -1
        let origin = app.windows.firstMatch.coordinate(withNormalizedOffset: .zero)
        let onPill = origin.withOffset(CGVector(dx: pill.midX - win.minX, dy: pill.midY - win.minY))
        var flick = "-"
        withoutIdleWait {
            at(0.5, 0.2).press(forDuration: 0.02, thenDragTo: at(0.5, 0.5), withVelocity: .fast, thenHoldForDuration: 0)
            onPill.tap()
            Thread.sleep(forTimeInterval: 1.2)
            flick = reading(c, "flick") ?? "-"
        }
        print("flick: \(flick)")
        shot("zk-pad-latest-while-moving")
        let steps = FlickStep.all(flick)
        guard let down = steps.firstIndex(where: { $0.mark == "D" }) else {
            return XCTFail("the tap never reached the pill (the scroll view took it to stop the flick): \(flick)")
        }
        let moving = steps[..<down].filter { $0.mark == nil }
        XCTAssertGreaterThan(moving.count, 2, "the flick decelerated before the tap")
        XCTAssertTrue(moving.allSatisfy { $0.motion == "d" && $0.pill }, "decelerating, the pill drawn, until the tap")
        let end = steps[down...].firstIndex { $0.mark == nil && abs($0.gap) < 1 && !$0.pill }
        guard let end else { return XCTFail("at the end with the pill gone after the tap: \(flick)") }
        print("lift to down: \(steps[down].ms) ms, down to the end: \(steps[end].ms - steps[down].ms) ms")
        XCTAssertLessThan(steps[end].ms - steps[down].ms, 1000, "within a second of the finger's down")
        XCTAssertEqual(steps[down...].filter { $0.mark == "T" }.count, 1, "the tap acted once")
        XCTAssertTrue(waitFor(5) { self.reading(c, "follow") == "1" && self.reading(c, "pill") == "0" }, "at the end, following")
        XCTAssertEqual(Int(reading(c, "taps") ?? ""), taps + 1, "one tap in all")
    }
}
