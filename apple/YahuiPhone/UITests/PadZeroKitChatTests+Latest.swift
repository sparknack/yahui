import UIKit
import XCTest

/// A finger's tap on the Latest pill of a chat plate at rest.
extension PadZeroKitChatTests {
    /// Each plate read back from its end by a slow drag (at rest after it, the Latest pill drawn); then one tap on the
    /// pill, by its element and by a finger's short press at its middle: the conversation goes to its end and follows
    /// it, the pill gone, the tap acted on once. One plate, then two side by side with the pill of the focused plate
    /// and of the other one. Picture: zk-pad-latest-at-rest.
    func testATapOnLatestAtRestGoesToTheEnd() throws {
        continueAfterFailure = true
        app.launchEnvironment["YAHUI_UITEST_DEMO_LONG"] = "1"
        for n in [1, 2] {
            open(dark: false, plates: n)
            if n == 2, app.buttons["Hide Sidebar"].exists { app.buttons["Hide Sidebar"].tap(); sleep(2) }
            for i in 0..<n {
                for finger in [false, true] {
                    let label = "\(n) plate(s), plate \(i), \(finger ? "press" : "tap")"
                    guard let c = chats().dropFirst(i).first else { XCTFail("\(label): the plate"); continue }
                    func at(_ dx: CGFloat, _ dy: CGFloat) -> XCUICoordinate { c.coordinate(withNormalizedOffset: CGVector(dx: dx, dy: dy)) }
                    at(0.5, 0.3).press(forDuration: 0.05, thenDragTo: at(0.5, 0.75), withVelocity: .slow, thenHoldForDuration: 0.3)
                    XCTAssertTrue(waitFor(8) { self.reading(c, "dec") == "0" && self.reading(c, "moving") == "0" && self.reading(c, "pill") == "1" },
                                  "\(label): at rest, read back, the pill drawn")
                    let pills = app.descendants(matching: .any).matching(identifier: "latest-pill").allElementsBoundByIndex
                    guard let pill = pills.first(where: { c.frame.contains(CGPoint(x: $0.frame.midX, y: $0.frame.midY)) }) else {
                        XCTFail("\(label): the plate's Latest pill: \(pills.map { $0.frame })"); continue
                    }
                    let downs = Int(reading(c, "downs") ?? "") ?? -1, taps = Int(reading(c, "taps") ?? "") ?? -1
                    if finger {
                        let origin = app.windows.firstMatch.coordinate(withNormalizedOffset: .zero)
                        origin.withOffset(CGVector(dx: pill.frame.midX - win.minX, dy: pill.frame.midY - win.minY)).press(forDuration: 0.12)
                    } else {
                        pill.tap()
                    }
                    let ended = waitFor(5) { self.reading(c, "follow") == "1" && self.reading(c, "pill") == "0" }
                    XCTAssertTrue(ended, "\(label): at the end, following, the pill gone: downs \(downs)->\(reading(c, "downs") ?? "-") "
                                  + "taps \(taps)->\(reading(c, "taps") ?? "-") lastTap=\(reading(c, "lastTap") ?? "-") "
                                  + "follow=\(reading(c, "follow") ?? "-") pill=\(reading(c, "pill") ?? "-") y=\(reading(c, "y") ?? "-") max=\(reading(c, "max") ?? "-")")
                    XCTAssertEqual(Int(reading(c, "taps") ?? ""), taps + 1, "\(label): the tap acted once (lastTap=\(reading(c, "lastTap") ?? "-"))")
                    if n == 2, i == 1, finger { shot("zk-pad-latest-at-rest") }
                }
            }
            app.terminate()
        }
    }
}
