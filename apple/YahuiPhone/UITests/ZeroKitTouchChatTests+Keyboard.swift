import UIKit
import XCTest

/// The keyboard coming and going over the ZeroKit chat, read while it moves (`ch` the canvas's height, `insetBottom`
/// the conversation's bottom inset, `frames`).
extension ZeroKitTouchChatTests {
    /// The readings for `seconds` after `action`, taken without waiting for the app to be idle; the first `shots`
    /// of them with a screenshot named `name-<n>`.
    func readingsWhileMoving(_ name: String, shots: Int = 2, _ seconds: TimeInterval = 1.0, _ action: () -> Void) -> [[String: String]] {
        var all: [[String: String]] = []
        withoutIdleWait {
            action()
            let end = Date().addingTimeInterval(seconds)
            repeat {
                all.append(state())
                if all.count <= shots { shot("\(name)-\(all.count)") }
            } while Date() < end
        }
        return all
    }

    /// The keyboard rising for the message box and falling again: the canvas keeps the pane's height in every frame
    /// built from the keyboard's first move on (so nothing it draws is scaled to a height in between; the frames of
    /// the pane's opening are laid out for the heights the pane has then, a tab bar still under it at first, and no
    /// frame before the keyboard draws the end above the message box), the conversation's bottom inset follows the keyboard
    /// through heights in between, frame by frame (read from the chat's counts: a reading takes longer than the
    /// keyboard's motion), the reader at the end stays at the end, just above the message box, the scroll
    /// indicator's inset is the conversation's, and frames are drawn while the keyboard moves and stop after it.
    func testTheKeyboardMovesTheInsetNotTheCanvas() {
        let chat = openChat()
        atRest(chat)
        let rest = state()
        XCTAssertTrue(atEnd(rest), "at the end, following")
        let box = el("composer.box")
        let boxAtRest = box.frame

        record("start")
        let rising = readingsWhileMoving("kb-rise") { box.tap() }
        XCTAssertTrue(app.keyboards.firstMatch.waitForExistence(timeout: 3), "the keyboard")
        atRest(chat)
        let up = state()
        let boxUp = box.frame
        shot("kb-up")
        let falling = readingsWhileMoving("kb-fall") { point(chat.frame.midX, chat.frame.minY + 140).tap() }
        XCTAssertTrue(waitFor(3) { self.app.keyboards.count == 0 }, "the keyboard went")
        atRest(chat)
        let down = state()
        record("stop")
        shot("kb-down")
        let samples = rising + [up] + falling + [down]
        print("keyboard: chMin=\(down["chMin"] ?? "") chMax=\(down["chMax"] ?? "") insetBefore=\(rest["insetBefore"] ?? "") insetChanges=\(rest["insetChanges"] ?? "")/\(up["insetChanges"] ?? "")/\(down["insetChanges"] ?? "") kbFrames=\(down["kbFrames"] ?? "") endGap=\(down["endGap"] ?? "")")
        print("keyboard: rest ch=\(rest["ch"] ?? "") inset=\(rest["insetBottom"] ?? "") up ch=\(up["ch"] ?? "") inset=\(up["insetBottom"] ?? "") box \(boxAtRest) -> \(boxUp)")

        // The canvas never changed its height (no frame was drawn for a height in between and scaled), at any frame
        // built from the keyboard's first move on, nor its place: it kept the pane's height.
        XCTAssertEqual(num(down, "chMin"), num(down, "chMax"), accuracy: 0.5, "the canvas kept its height in every frame")
        XCTAssertEqual(num(down, "chMin"), num(rest, "ch"), accuracy: 0.5, "the canvas kept the pane's height")
        // Before the keyboard came, no frame left room under the end beyond the message box.
        XCTAssertEqual(num(rest, "insetBefore"), num(rest, "insetBottom"), accuracy: 0.5, "no frame before the keyboard drew the end above the box")
        for s in samples { XCTAssertEqual(num(s, "cTop"), num(rest, "cTop"), accuracy: 0.5, "the canvas kept its place") }
        // The inset is the message box's top over the canvas, at rest without and with the keyboard.
        let canvasBottom = num(rest, "cTop") + num(rest, "ch")
        XCTAssertEqual(num(rest, "insetBottom"), canvasBottom - Double(boxAtRest.minY), accuracy: 12, "the inset reaches the message box")
        XCTAssertEqual(num(up, "insetBottom"), canvasBottom - Double(boxUp.minY), accuracy: 12, "the inset reaches the message box over the keyboard")
        XCTAssertGreaterThan(num(up, "insetBottom"), num(rest, "insetBottom") + 150, "the keyboard's height went into the inset")
        XCTAssertEqual(num(down, "insetBottom"), num(rest, "insetBottom"), accuracy: 0.5, "back after the keyboard went")
        // The inset went through heights in between, frame by frame, while the keyboard rose and fell.
        XCTAssertGreaterThan(int(up["insetChanges"]) - int(rest["insetChanges"]), 4, "the inset followed the keyboard up")
        XCTAssertGreaterThan(int(down["insetChanges"]) - int(up["insetChanges"]), 4, "the inset followed the keyboard down")
        XCTAssertGreaterThan(int(down["kbFrames"]), 8, "frames drawn while the keyboard moved")
        // The reader at the end stayed at the end in every one of those frames, and the indicator's inset is the
        // conversation's.
        XCTAssertLessThan(num(down, "endGap"), 1, "at the end in every frame")
        for s in samples {
            XCTAssertEqual(num(s, "y"), num(s, "max"), accuracy: 1, "at the end: y=\(s["y"] ?? "") max=\(s["max"] ?? "")")
            XCTAssertEqual(num(s, "indBottom"), num(s, "insetBottom"), accuracy: 0.5, "the indicator's inset")
        }
        // At rest, no frames.
        let a = state()
        Thread.sleep(forTimeInterval: 1.0)
        XCTAssertEqual(state()["frames"], a["frames"], "no frames at rest")
    }
}
