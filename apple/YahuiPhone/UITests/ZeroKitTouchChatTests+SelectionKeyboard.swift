import UIKit
import XCTest

/// Selecting by touch while a text field has the keyboard (the message box's, the file viewer's find bar's): the long
/// press, the handle's drag and the edit menu leave the keyboard, the field's focus and its text where they are, and
/// the content does not move under the finger. Typing then goes to the field and ends the selection.
extension ZeroKitTouchChatTests {
    func hasFocus(_ e: XCUIElement) -> Bool { (e.value(forKey: "hasKeyboardFocus") as? Bool) ?? false }

    /// The keyboard is up, `field` has its focus and reads `text`.
    func expectTyping(in field: XCUIElement, _ text: String, _ what: String, file: StaticString = #filePath, line: UInt = #line) {
        XCTAssertGreaterThan(app.keyboards.count, 0, "\(what): the keyboard is up", file: file, line: line)
        XCTAssertTrue(hasFocus(field), "\(what): the field has the focus", file: file, line: line)
        XCTAssertEqual(field.value as? String, text, "\(what): the field's text", file: file, line: line)
    }

    /// The edit menu's Copy lies above the keyboard.
    func expectMenuAboveKeyboard(_ what: String, file: StaticString = #filePath, line: UInt = #line) -> XCUIElement {
        let copy = editMenuCopy
        XCTAssertTrue(copy.waitForExistence(timeout: 4), "\(what): the edit menu offers Copy", file: file, line: line)
        let kb = app.keyboards.firstMatch.frame
        XCTAssertLessThanOrEqual(copy.frame.maxY, kb.minY, "\(what): the menu \(copy.frame) above the keyboard \(kb)", file: file, line: line)
        return copy
    }

    /// The chat's reading once its offset and bottom inset stop changing (the message box's caret blinks, so the
    /// pictures never rest).
    func settled(_ timeout: TimeInterval = 8) -> [String: String] {
        var last = state()
        let end = Date().addingTimeInterval(timeout)
        while Date() < end {
            Thread.sleep(forTimeInterval: 0.3)
            let now = state()
            if now["y"] == last["y"], now["insetBottom"] == last["insetBottom"], now["moving"] == "0" { return now }
            last = now
        }
        XCTFail("the chat did not settle within \(timeout) s")
        return last
    }

    func testSelectingWithTheKeyboardUpKeepsTheMessageBox() throws {
        let chat = openChat()
        atRest(chat)
        var s = state()
        // An answer of the notes in the upper half, which the keyboard leaves uncovered.
        var answer = noteAnswer(chat, s)
        for _ in 0..<6 where answer == nil {
            point(chat.frame.midX, chat.frame.minY + chat.frame.height * 0.3)
                .press(forDuration: 0.05, thenDragTo: point(chat.frame.midX, chat.frame.minY + chat.frame.height * 0.42),
                       withVelocity: .slow, thenHoldForDuration: 0.3)
            atRest(chat)
            s = state()
            answer = noteAnswer(chat, s)
        }
        XCTAssertNotNil(answer, "an answer of the notes in the upper half: \(s["fl"] ?? "")")
        let field = el("composer.field")
        field.tap()
        field.typeText("draft")
        XCTAssertTrue(app.keyboards.firstMatch.waitForExistence(timeout: 3), "the software keyboard")
        s = settled()
        let first = try XCTUnwrap(noteAnswer(chat, s), "the answer still in the upper half: \(s["fl"] ?? "")")
        let y0 = num(s, "y")
        expectTyping(in: field, "draft", "before")

        // The long press on "Watch".
        point(first.rect.minX + 14, first.rect.midY).press(forDuration: 1.0)
        s = state()
        print("selection with the keyboard: after the long press kfr=\(s["kfr"] ?? "") fr=\(s["fr"] ?? "") keyboards=\(app.keyboards.count)")
        XCTAssertEqual(s["sel"], "\(first.row):0-\(first.row):5", "the long press selected the word")
        expectTyping(in: field, "draft", "after the long press")
        XCTAssertEqual(num(s, "y"), y0, accuracy: 0.5, "the chat did not move")
        let copy = expectMenuAboveKeyboard("after the long press")
        shot("selkb-01-word-menu")
        let word = try XCTUnwrap(selectionRects(s).last, "the word's rect")
        copy.tap()
        XCTAssertTrue(waitFor(2) { self.copiedText(self.state()) == "Watch" }, "Copy copied the word: \(state()["copied"] ?? "")")
        expectTyping(in: field, "draft", "after Copy")

        // The end handle down over the next lines.
        point(word.maxX, word.midY).press(forDuration: 0.2, thenDragTo: point(word.maxX + 60, word.midY + 44),
                                          withVelocity: .slow, thenHoldForDuration: 0.6)
        s = state()
        let ends = try XCTUnwrap(selectionEnds(s), "a selection after the drag")
        XCTAssertEqual(ends.start, "\(first.row):0", "the start stayed")
        XCTAssertNotEqual(ends.end, "\(first.row):5", "the end moved")
        expectTyping(in: field, "draft", "after the handle's drag")
        XCTAssertEqual(num(s, "y"), y0, accuracy: 0.5, "the chat did not move")
        let copyAgain = expectMenuAboveKeyboard("after the handle's drag")
        shot("selkb-02-handle-menu")
        copyAgain.tap()
        var copied = ""
        XCTAssertTrue(waitFor(2) { copied = self.copiedText(self.state()) ?? ""; return copied.count > 5 }, "the longer copy: \(copied)")
        XCTAssertTrue(copied.hasPrefix("Watch the "), copied)

        // Typing goes to the message box and ends the selection.
        field.typeText("s")
        XCTAssertTrue(waitFor(2) { self.state()["sel"] == "none" }, "typing ended the selection: \(state()["sel"] ?? "")")
        expectTyping(in: field, "drafts", "after typing")
        shot("selkb-03-typed")

        // A tap on the conversation still puts the keyboard away.
        let line = try XCTUnwrap(firstLines(state()).first { $0.rect.minY > chat.frame.minY + 90 }, "a line on screen")
        point(chat.frame.maxX - 8, line.rect.midY).tap()
        XCTAssertTrue(waitFor(3) { self.app.keyboards.count == 0 }, "a tap on the conversation put the keyboard away")
    }

    func testSelectingInTheViewerKeepsTheFindBar() throws {
        openFiles()
        let viewer = openLink("/Users/example/src/meadow/Sources/Meadow/Table.swift#L60")
        XCTAssertTrue(waitFor(8) { self.viewerState()["kind"] == "text" })
        viewerAtRest()
        wait(el("fileSheet.menu"), 5, "the sheet's menu").tap()
        wait(app.buttons["Find"], 5, "Find in the menu").tap()
        wait(el("find.bar"), 4, "the find bar")
        typeFind("merged")
        XCTAssertTrue(waitFor(3) { self.findCount.hasPrefix("1 of ") }, "the first match: \(findCount)")
        let field = el("find.field")
        XCTAssertTrue(app.keyboards.firstMatch.waitForExistence(timeout: 3), "the software keyboard")
        var s = viewerAtRest()
        let y0 = num(s, "y")
        expectTyping(in: field, "merged", "before")
        let f = viewer.frame

        // A long press on a word of a row in the upper part.
        point(CGPoint(x: f.minX + 150, y: f.minY + f.height * 0.25)).press(forDuration: 1.0)
        s = viewerState()
        print("viewer selection with the keyboard: kfr=\(s["kfr"] ?? "") fr=\(s["fr"] ?? "") keyboards=\(app.keyboards.count)")
        XCTAssertNotEqual(s["sel"] ?? "none", "none", "the long press selected")
        expectTyping(in: field, "merged", "after the long press")
        XCTAssertEqual(num(s, "y"), y0, accuracy: 0.5, "the viewer did not move")
        let copy = expectMenuAboveKeyboard("after the long press")
        shot("selkb-v1-word-menu")
        let word = try XCTUnwrap(selectionRects(s).last, "the word's rect")
        copy.tap()
        var copied = ""
        XCTAssertTrue(waitFor(2) { copied = self.copiedText(self.viewerState()) ?? ""; return !copied.isEmpty }, "Copy copied")
        XCTAssertFalse(copied.contains(" "), "a word: \(copied)")
        expectTyping(in: field, "merged", "after Copy")

        // The end handle down two lines.
        point(CGPoint(x: word.maxX, y: word.midY)).press(forDuration: 0.2, thenDragTo: point(CGPoint(x: word.maxX + 30, y: word.maxY + 44)),
                                                          withVelocity: .slow, thenHoldForDuration: 0.6)
        s = viewerState()
        XCTAssertGreaterThanOrEqual(selectionRects(s).count, 2, "the selection is over lines: \(s["selRects"] ?? "")")
        expectTyping(in: field, "merged", "after the handle's drag")
        XCTAssertEqual(num(s, "y"), y0, accuracy: 0.5, "the viewer did not move")
        _ = expectMenuAboveKeyboard("after the handle's drag")
        shot("selkb-v2-handle-menu")
    }

    /// A word long-pressed in a message that streams while the chat follows its end: the content moves up under the
    /// still finger, and the lift leaves the word selected, not the text that moved under the finger.
    func testAHeldPressKeepsItsWordWhileTheContentMoves() throws {
        let chat = openChat(["YAHUI_UITEST_DEMO_STREAM": "1"])
        XCTAssertTrue(waitFor(5) { self.atEnd(self.state()) }, "at the end")
        let a = state()
        let line = try XCTUnwrap(firstLines(a).first { $0.row == "streamed" }?.rect, "the streaming message")
        point(line.minX + 12, line.midY).press(forDuration: 3.0)
        let b = state()
        print("held press while streaming: y \(a["y"] ?? "") -> \(b["y"] ?? "") sel=\(b["sel"] ?? "")")
        try XCTSkipIf(abs(num(b, "y") - num(a, "y")) < 4, "the content did not move under the held finger")
        let ends = try XCTUnwrap(selectionEnds(b), "a word selected")
        XCTAssertTrue(ends.start.hasPrefix("streamed:") && ends.end.hasPrefix("streamed:"), "in the streaming message: \(b["sel"] ?? "")")
        // The word under the finger when it came down (its row's text has moved off screen with the end).
        let offsets = [ends.start, ends.end].compactMap { Int($0.split(separator: ":").last ?? "") }
        XCTAssertEqual(offsets.count, 2)
        XCTAssertLessThan((offsets.last ?? 0) - (offsets.first ?? 0), 15, "one word, not the text that moved under the finger: \(b["sel"] ?? "")")
    }
}
