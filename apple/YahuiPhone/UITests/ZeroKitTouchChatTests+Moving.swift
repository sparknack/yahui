import UIKit
import XCTest

/// One step of the chat's flick reading (`flick=`): ms since the flick's lift, then an offset the scroll view took (its
/// distance from the end, `d` decelerating, `a` its own animation, `t` a finger on it, `r` at rest, the Latest pill)
/// or a mark (`D` a finger's down, its lift that tapped `T` or tapped nothing `U`, `C` the system took it, `S` it
/// selected, `F` a find step applied).
struct FlickStep {
    let ms: Int
    let mark: String?
    let y: Double, gap: Double, motion: String, pill: Bool

    static func all(_ reading: String?) -> [FlickStep] {
        (reading ?? "-").split(separator: ";").compactMap { part in
            let p = part.split(separator: ":", maxSplits: 1)
            guard p.count == 2, let ms = Int(p[0]) else { return nil }
            let f = p[1].split(separator: ",").map(String.init)
            if f.count == 1 { return FlickStep(ms: ms, mark: f[0], y: .nan, gap: .nan, motion: "", pill: false) }
            guard f.count == 4 else { return nil }
            return FlickStep(ms: ms, mark: nil, y: Double(f[0]) ?? .nan, gap: Double(f[1]) ?? .nan, motion: f[2], pill: f[3] == "1")
        }
    }
}

/// Taps while the conversation still moves after a flick: one tap on the Latest pill goes to the end from where the
/// motion is, with no stop between; a tap beside it catches the motion as on any scroll view; a find step ends the
/// motion and shows its match.
extension ZeroKitTouchChatTests {
    func flickSteps(_ s: [String: String]) -> [FlickStep] { FlickStep.all(s["flick"]) }

    /// Away from the end by a slow drag, so the Latest pill shows: its frame.
    func awayWithThePill(_ chat: XCUIElement) -> CGRect {
        atRest(chat)
        let upper = chat.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.3))
        let lower = chat.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.75))
        upper.press(forDuration: 0.05, thenDragTo: lower, withVelocity: .slow, thenHoldForDuration: 0.3)
        atRest(chat)
        return wait(el("latest-pill"), 5, "the Latest pill").frame
    }

    /// A fast flick toward the start, and `touch` right after its lift, with no idle wait between: the reading then.
    func flickThen(_ chat: XCUIElement, _ touch: XCUICoordinate) -> [String: String] {
        var s: [String: String] = [:]
        withoutIdleWait {
            chat.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.2))
                .press(forDuration: 0.02, thenDragTo: chat.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5)),
                       withVelocity: .fast, thenHoldForDuration: 0)
            touch.tap()
            Thread.sleep(forTimeInterval: 1.2)
            s = state()
        }
        print("flick: \(s["flick"] ?? "-")")
        return s
    }

    /// The flick decelerates; a tap on the pill about 150 ms after the lift: the motion runs on under the finger, the
    /// tap turns it into the motion to the end with no stop between, and within a second of the finger's down the
    /// conversation is at its end with the pill gone. One tap in all.
    func testOneTapOnLatestWhileItDeceleratesGoesToTheEnd() {
        let chat = openChat()
        let pill = awayWithThePill(chat)
        let before = state()
        let s = flickThen(chat, point(pill.midX, pill.midY))
        shot("zk-m1-latest-while-moving")
        let steps = flickSteps(s)
        // At the end with the pill gone after the tap. Before the pill took its touch, the scroll view took it to stop
        // the flick and passed it on to nothing (no `D`, no `T`): the conversation stayed where it stopped.
        guard let down = steps.firstIndex(where: { $0.mark == "D" }) else {
            return XCTFail("the tap never reached the pill (the scroll view took it to stop the flick): \(s["flick"] ?? "-")")
        }
        let end = steps[down...].firstIndex { $0.mark == nil && abs($0.gap) < 1 && !$0.pill }
        XCTAssertNotNil(end, "at the end with the pill gone after the tap: \(s["flick"] ?? "-")")
        guard let end else { return }
        let downMs = steps[down].ms
        print("lift to down: \(downMs) ms, down to the end: \(steps[end].ms - downMs) ms")
        XCTAssertLessThan(downMs, 400, "the tap came while the flick moved")
        let decelerating = steps[..<down].filter { $0.mark == nil }
        XCTAssertGreaterThan(decelerating.count, 2, "the flick decelerated before the tap")
        XCTAssertTrue(decelerating.allSatisfy { $0.motion == "d" && $0.pill }, "decelerating, the pill drawn, until the tap")
        XCTAssertLessThan(steps[end].ms - downMs, 1000, "within a second of the finger's down")
        XCTAssertEqual(steps[down...].filter { $0.mark == "T" }.count, 1, "the tap acted once")
        // No stop between: the offset changes in every frame from the flick's lift to the end, and from the tap on it
        // only comes nearer the end.
        let offsets = steps[..<end].filter { $0.mark == nil } + [steps[end]]
        let pauses = zip(offsets, offsets.dropFirst()).map { $1.ms - $0.ms }
        XCTAssertLessThan(pauses.max() ?? 0, 80, "no pause in the motion: \(pauses)")
        XCTAssertFalse(offsets.contains { $0.motion == "r" || $0.motion == "t" }, "never at rest or held between")
        let tap = min(steps.firstIndex { $0.mark == "T" } ?? end, end)
        let toEnd = steps[tap...end].filter { $0.mark == nil }
        XCTAssertTrue(zip(toEnd, toEnd.dropFirst()).allSatisfy { $1.gap <= $0.gap + 0.5 }, "from the tap only toward the end")
        atRest(chat)
        let after = state()
        XCTAssertTrue(atEnd(after), "at the end, following: \(after)")
        XCTAssertEqual(after["pill"], "0", "the pill is gone")
        XCTAssertEqual(int(after["taps"]), int(before["taps"]) + 1, "one tap in all")
        XCTAssertEqual(int(after["downs"]), int(before["downs"]) + 2, "the flick and one tap")
    }

    /// The flick decelerates; a tap beside the pill: it catches the motion where it is, taps nothing, and the
    /// conversation stays there, away from the end.
    func testATapBesideLatestWhileItDeceleratesStopsThere() {
        let chat = openChat()
        let pill = awayWithThePill(chat)
        let before = state()
        let s = flickThen(chat, point(min(pill.maxX + 50, chat.frame.maxX - 30), pill.midY))
        // The scroll view takes the touch to stop the flick (it passes it on to nothing): the offsets end soon after
        // the lift, long before the flick would have ended.
        let offsets = flickSteps(s).filter { $0.mark == nil }
        print("lift to the last offset: \(offsets.last?.ms ?? -1) ms")
        XCTAssertGreaterThan(offsets.count, 2, "the flick decelerated before the tap")
        XCTAssertTrue(offsets.allSatisfy { $0.motion == "d" }, "decelerating until the tap")
        XCTAssertLessThan(offsets.last?.ms ?? .max, 600, "stopped by the tap")
        XCTAssertFalse(flickSteps(s).contains { $0.mark != nil }, "the touch reached nothing in the chat")
        XCTAssertEqual(s["moving"], "0", "at rest after the tap")
        let caught = state()
        Thread.sleep(forTimeInterval: 0.6)
        let later = state()
        XCTAssertEqual(num(later, "y"), num(caught, "y"), accuracy: 0.01, "it stays where the tap caught it")
        XCTAssertGreaterThan(num(later, "max") - num(later, "y"), 100, "away from the end")
        XCTAssertEqual(later["pill"], "1", "the pill still drawn")
        XCTAssertEqual(later["taps"], before["taps"], "the tap acted on nothing")
        XCTAssertEqual(int(later["downs"]), int(before["downs"]) + 1, "only the flick's finger reached the chat")
    }

    /// With find open, the flick decelerates; a tap on Next: the motion ends there and the next match is shown
    /// between the top bar and the find bar, where it stays.
    func testFindNextWhileItDeceleratesShowsTheMatch() {
        let chat = openChat()
        atRest(chat)
        openFind()
        typeFind("stuck on a lock")
        expectMatch("1 of 6", "typed")
        let next = wait(el("find.next"), 3, "Next").frame
        let s = flickThen(chat, point(next.midX, next.midY))
        let steps = flickSteps(s)
        guard let step = steps.firstIndex(where: { $0.mark == "F" }) else {
            return XCTFail("the find step never reached the chat while it moved: \(s["flick"] ?? "-")")
        }
        let moving = steps[..<step].filter { $0.mark == nil }
        XCTAssertGreaterThan(moving.count, 2, "the flick decelerated before the step")
        XCTAssertTrue(moving.allSatisfy { $0.motion == "d" }, "decelerating until the step")
        // From the step on the offset stays where the step showed the match. Before, the deceleration ran on from the
        // match and could carry it off the screen.
        let after = steps[step...].filter { $0.mark == nil }
        print("lift to the step: \(steps[step].ms) ms, offsets after it: \(after.map { $0.y })")
        XCTAssertLessThanOrEqual(Set(after.map { $0.y }).count, 1, "no motion after the step: \(after.map { $0.y })")
        XCTAssertEqual(s["moving"], "0", "at rest after the step")
        atRest(chat)
        XCTAssertEqual(num(state(), "y"), num(s, "y"), accuracy: 0.5, "it stays where the step showed the match")
        shot("zk-m3-find-while-moving")
        expectMatch("2 of 6", "Next while the flick moved")
    }
}
