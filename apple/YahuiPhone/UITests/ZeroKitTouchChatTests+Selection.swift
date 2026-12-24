import UIKit
import XCTest

/// Text selection in the ZeroKit chat by touch: the system's text interaction over the drawn conversation (a long press
/// selects a word; its handles, loupe and edit menu are the system's), copy, scrolling and taps while a selection is
/// there. Read from the chat's state (`sel`, `fr`, `copied`, `selRects`, `fl`).
extension ZeroKitTouchChatTests {
    func rect(_ s: Substring) -> CGRect {
        let v = s.split(separator: ",").compactMap { Double($0) }
        return v.count == 4 ? CGRect(x: v[0], y: v[1], width: v[2], height: v[3]) : .null
    }

    /// The first drawn line of each row (`fl=row@x,y,w,h;…`, window points).
    func firstLines(_ s: [String: String]) -> [(row: String, rect: CGRect)] {
        (s["fl"] ?? "").split(separator: ";").compactMap { part in
            guard let at = part.firstIndex(of: "@") else { return nil }
            return (String(part[..<at]), rect(part[part.index(after: at)...]))
        }
    }

    /// The bottom of the conversation as it shows: the message box (and the keyboard under it) lie over the chat's bottom.
    func transcriptBottom(_ chat: XCUIElement) -> CGFloat {
        let box = el("composer.box")
        return min(chat.frame.maxY, box.exists ? box.frame.minY : chat.frame.maxY)
    }

    /// The selection's drawn rects (window points).
    func selectionRects(_ s: [String: String]) -> [CGRect] {
        let v = s["selRects"] ?? "-"
        return v == "-" ? [] : v.split(separator: ";").map { rect($0) }
    }

    /// The selection's ends (`row:offset`), nil: none.
    func selectionEnds(_ s: [String: String]) -> (start: String, end: String)? {
        let parts = (s["sel"] ?? "none").split(separator: "-").map(String.init)
        return parts.count == 2 ? (parts[0], parts[1]) : nil
    }

    func copiedText(_ s: [String: String]) -> String? {
        guard let v = s["copied"], v != "-", let d = Data(base64Encoded: v) else { return nil }
        return String(decoding: d, as: UTF8.self)
    }

    /// The edit menu's Copy (not a code block's Copy button on the canvas).
    var editMenuCopy: XCUIElement {
        app.descendants(matching: .any).matching(NSPredicate(
            format: "label == 'Copy' AND (elementType == %d OR (elementType == %d AND NOT (identifier BEGINSWITH 'copy-')))",
            XCUIElement.ElementType.menuItem.rawValue, XCUIElement.ElementType.button.rawValue)).firstMatch
    }

    /// Asks the run's script to start or stop a recording of the screen (`YAHUI_CTL/record-start`, `record-stop`).
    func record(_ what: String) {
        guard let dir = env["YAHUI_CTL"] else { return }
        FileManager.default.createFile(atPath: dir + "/record-" + what, contents: Data())
        Thread.sleep(forTimeInterval: 1.5)
    }

    /// The topmost answer of the long demo's notes ("Watch the queue …") whose first line is on screen in the upper
    /// half, below the top bar.
    func noteAnswer(_ chat: XCUIElement, _ s: [String: String]) -> (row: String, rect: CGRect)? {
        firstLines(s).first { l in
            guard l.row.hasPrefix("la"), let n = Int(l.row.dropFirst(2)), n >= 4 else { return false }
            return l.rect.minY > chat.frame.minY + 90 && l.rect.maxY < chat.frame.midY
        }
    }

    /// A long press on a word selects it, with the system's handles and edit menu and no keyboard; Copy copies the word; dragging the end handle extends the selection over lines, paragraphs and into the
    /// next messages without scrolling; Copy copies the longer text. With the selection, a drag scrolls and the
    /// selection moves with the content; a tap on other text clears it. With the message box's keyboard up, a long
    /// press selects and the keyboard stays.
    func testLongPressSelectsAWordAndAHandleExtendsItAcrossMessages() throws {
        let chat = openChat()
        atRest(chat)
        var s = state()
        XCTAssertEqual(s["sel"], "none", "nothing selected yet")
        // Away from the end a little, so the notes' answers are on screen in the upper half.
        var answer = noteAnswer(chat, s)
        for _ in 0..<6 where answer == nil {
            point(chat.frame.midX, chat.frame.minY + chat.frame.height * 0.3)
                .press(forDuration: 0.05, thenDragTo: point(chat.frame.midX, chat.frame.minY + chat.frame.height * 0.42),
                       withVelocity: .slow, thenHoldForDuration: 0.3)
            atRest(chat)
            s = state()
            answer = noteAnswer(chat, s)
        }
        let first = try XCTUnwrap(answer, "an answer of the notes in the upper half: \(s["fl"] ?? "")")

        // The long press on "Watch".
        point(first.rect.minX + 14, first.rect.midY).press(forDuration: 1.0)
        s = state()
        XCTAssertEqual(s["sel"], "\(first.row):0-\(first.row):5", "the long press selected the word")
        XCTAssertEqual(s["fr"], "1", "the text is first responder")
        XCTAssertEqual(s["hl"], "1", "the system's highlight is replaced")
        XCTAssertEqual(app.keyboards.count, 0, "no keyboard")
        let copy = editMenuCopy
        XCTAssertTrue(copy.waitForExistence(timeout: 4), "the edit menu offers Copy")
        print("selection: edit menu items \(app.menuItems.allElementsBoundByIndex.map { $0.label })")
        shot("sel-01-word-menu")
        let word = try XCTUnwrap(selectionRects(s).last, "the word's rect")
        copy.tap()
        XCTAssertTrue(waitFor(2) { self.copiedText(self.state()) == "Watch" }, "Copy copied the word: \(state()["copied"] ?? "")")

        // The end handle down into the next answer.
        s = state()
        let target = try XCTUnwrap(firstLines(s).first { $0.row.hasPrefix("la") && $0.row != first.row && $0.rect.minY > first.rect.maxY },
                                   "the next answer on screen: \(s["fl"] ?? "")")
        let y0 = num(s, "y")
        record("start")
        // The system keeps the selection's end a little above the finger: the finger goes to the answer's second line.
        point(word.maxX, word.midY).press(forDuration: 0.2, thenDragTo: point(target.rect.minX + 40, target.rect.maxY + 14),
                                          withVelocity: .slow, thenHoldForDuration: 0.6)
        s = state()
        let ends = try XCTUnwrap(selectionEnds(s), "a selection after the drag")
        XCTAssertEqual(ends.start, "\(first.row):0", "the start stayed")
        XCTAssertTrue(ends.end.hasPrefix(target.row + ":"), "the end is in the next answer: \(ends.end)")
        XCTAssertEqual(num(s, "y"), y0, accuracy: 0.5, "dragging the handle did not scroll")
        shot("sel-02-across-messages")
        let copyAgain = editMenuCopy
        XCTAssertTrue(copyAgain.waitForExistence(timeout: 4), "the edit menu after the drag")
        copyAgain.tap()
        var copied = ""
        XCTAssertTrue(waitFor(2) { copied = self.copiedText(self.state()) ?? ""; return copied.count > 40 }, "the longer copy: \(copied)")
        XCTAssertTrue(copied.hasPrefix("Watch the queue of pending groups"), copied)
        XCTAssertTrue(copied.contains("If either happens, pause the job"), "the second paragraph: \(copied)")
        XCTAssertTrue(copied.contains("Note "), "the user's message between: \(copied)")

        // A drag down scrolls toward earlier messages with the selection; the selection moves with the content.
        s = state()
        let before = try XCTUnwrap(selectionRects(s).first)
        point(chat.frame.maxX - 30, chat.frame.minY + chat.frame.height * 0.3)
            .press(forDuration: 0.05, thenDragTo: point(chat.frame.maxX - 30, chat.frame.minY + chat.frame.height * 0.55),
                   withVelocity: .slow, thenHoldForDuration: 0.3)
        atRest(chat)
        let scrolled = state()
        record("stop")
        let dy = num(s, "y") - num(scrolled, "y")
        XCTAssertGreaterThan(dy, 60, "it scrolled")
        XCTAssertEqual(scrolled["sel"], s["sel"], "the selection stayed")
        let after = try XCTUnwrap(selectionRects(scrolled).first, "the selection's start drawn")
        XCTAssertEqual(Double(after.minY - before.minY), dy, accuracy: 1, "the highlight moved with the content")
        XCTAssertEqual(after.minX, before.minX, accuracy: 0.5)
        shot("sel-03-scrolled")

        // A tap on other text clears it.
        let other = try XCTUnwrap(firstLines(scrolled).last { $0.row.hasPrefix("la") && $0.rect.minY > chat.frame.minY + 90 && $0.rect.maxY < transcriptBottom(chat) - 120 && !(s["sel"] ?? "").contains($0.row + ":") }
                                  ?? firstLines(scrolled).first { $0.rect.minY > chat.frame.minY + 90 && !(s["sel"] ?? "").contains($0.row + ":") },
                                  "other text on screen")
        point(other.rect.minX + 20, other.rect.midY).tap()
        XCTAssertTrue(waitFor(2) { self.state()["sel"] == "none" }, "a tap elsewhere cleared the selection: \(state()["sel"] ?? "")")
        XCTAssertEqual(state()["fr"], "0", "no longer first responder")
        shot("sel-04-cleared")

        // With the message box's keyboard up, a long press selects and the keyboard stays
        // (`testSelectingWithTheKeyboardUpKeepsTheMessageBox`).
        el("composer.box").tap()
        XCTAssertTrue(app.keyboards.firstMatch.waitForExistence(timeout: 3), "the message box's keyboard")
        atRest(chat)
        s = state()
        let visible = try XCTUnwrap(firstLines(s).last { $0.rect.minY > chat.frame.minY + 10 && $0.rect.maxY < transcriptBottom(chat) - 10 },
                                    "a line above the keyboard: \(s["fl"] ?? "")")
        point(visible.rect.minX + 14, visible.rect.midY).press(forDuration: 1.0)
        XCTAssertNotNil(selectionEnds(state()), "selected with the keyboard up")
        XCTAssertGreaterThan(app.keyboards.count, 0, "the keyboard stayed")
        shot("sel-07-keyboard-kept")
    }

    /// With a word selected, a tap on a Herdr address in a message still acts on it (the jump's question).
    func testATapOnALinkWithASelectionStillActs() throws {
        let chat = openChat(["YAHUI_UITEST_DEMO_LINKS": "1"])
        for _ in 0..<6 { chat.swipeDown(velocity: .fast) }
        atRest(chat)
        var s = state()
        let a1 = try XCTUnwrap(firstLines(s).first { $0.row == "a1" }, "the first answer: \(s["fl"] ?? "")")
        point(a1.rect.minX + 12, a1.rect.midY).press(forDuration: 1.0)
        s = state()
        XCTAssertEqual(s["sel"], "a1:0-a1:3", "the long press selected \"The\"")
        let link = region("herdr:")
        XCTAssertTrue(link.waitForExistence(timeout: 5), "a Herdr address drawn")
        let taps = int(s["taps"])
        shot("sel-05-before-link")
        link.tap()
        let asked = el("confirm.primary").waitForExistence(timeout: 5)
        s = state()
        shot("sel-06-link-tapped")
        XCTAssertTrue(asked, "the tap on the address asks to jump")
        // The question's Cancel where it draws one.
        XCTAssertEqual(int(s["taps"]), taps + 1, "one tap acted")
        XCTAssertTrue((s["lastTap"] ?? "").hasPrefix("herdr:"), "on the address: \(s["lastTap"] ?? "")")
        print("selection: after the link tap sel=\(s["sel"] ?? "")")
        if el("confirm.cancel").exists { el("confirm.cancel").tap() }
    }

    /// The first line of row `row` on screen, scrolled to from the end if needed (nil: not found).
    func lineOnScreen(_ chat: XCUIElement, _ row: String) -> CGRect? {
        for _ in 0..<12 {
            let s = state()
            // Below the top bar and above the message box.
            let bottom = transcriptBottom(chat) - 8
            if let l = firstLines(s).first(where: { $0.row == row }), l.rect.minY > chat.frame.minY + 90, l.rect.maxY < bottom {
                return l.rect
            }
            let above = firstLines(s).first { $0.row == row }.map { $0.rect.minY < chat.frame.midY } ?? true
            point(chat.frame.midX, chat.frame.minY + chat.frame.height * (above ? 0.3 : 0.6))
                .press(forDuration: 0.05, thenDragTo: point(chat.frame.midX, chat.frame.minY + chat.frame.height * (above ? 0.55 : 0.35)),
                       withVelocity: .slow, thenHoldForDuration: 0.3)
            atRest(chat)
        }
        return nil
    }

    /// A long press near the start of row `row`'s first line selects in that row; Copy copies `expected` (with the
    /// block's Markdown marks where the Mac's Markdown copy keeps them).
    func selectAndCopy(_ chat: XCUIElement, _ row: String, dx: CGFloat = 12, _ expected: String, shot name: String) throws {
        let line = try XCTUnwrap(lineOnScreen(chat, row), "\(row) on screen")
        point(line.minX + dx, line.midY).press(forDuration: 1.0)
        let s = state()
        let ends = try XCTUnwrap(selectionEnds(s), "a selection in \(row)")
        XCTAssertTrue(ends.start.hasPrefix(row + ":") && ends.end.hasPrefix(row + ":"), "selected in \(row): \(s["sel"] ?? "")")
        let copy = editMenuCopy
        XCTAssertTrue(copy.waitForExistence(timeout: 4), "the edit menu in \(row)")
        shot(name)
        copy.tap()
        var copied = ""
        XCTAssertTrue(waitFor(2) { copied = self.copiedText(self.state()) ?? ""; return copied.contains(expected) }, "\(row) copied \(copied), not \(expected)")
        print("selection: \(row) copied \(copied.debugDescription)")
        // Cleared again by a tap on blank space at the right edge of the row's line.
        point(chat.frame.maxX - 8, line.midY).tap()
        _ = waitFor(2) { self.state()["sel"] == "none" }
    }

    /// Every kind of text the chat draws selects by a long press and copies what the Mac copies for it: a user's
    /// bubble, a heading, a quote, inline code, a list, a table cell, a wide code block in its sideways scroll view,
    /// Chinese, and a line that begins in Arabic.
    func testEveryKindOfTextSelects() throws {
        let chat = openChat(["YAHUI_UITEST_DEMO_KINDS": "1"])
        atRest(chat)
        try selectAndCopy(chat, "ku1", "Bubble", shot: "sel-k1-bubble")
        try selectAndCopy(chat, "kh", "Heading", shot: "sel-k2-heading")
        try selectAndCopy(chat, "kq", "Quoted", shot: "sel-k3-quote")
        try selectAndCopy(chat, "kc", "Inline", shot: "sel-k4-inline")
        try selectAndCopy(chat, "kl", "Listed", shot: "sel-k5-list")
        try selectAndCopy(chat, "kt", "Tabled", shot: "sel-k6-table")
        // The wide code block lies under its sideways scroll view (its long press: `testALongPressInTheWideCodeBlockSelectsAWord`):
        // what a long press near its start selects is reported; the end handle of a selection before it is dragged into it.
        let code = try XCTUnwrap(lineOnScreen(chat, "kw"), "the code block on screen")
        point(code.minX + 12, code.midY).press(forDuration: 1.0)
        print("selection: long press in the wide code block: sel=\(state()["sel"] ?? "")")
        point(chat.frame.maxX - 8, code.midY).tap()
        _ = waitFor(2) { self.state()["sel"] == "none" }
        let table = try XCTUnwrap(lineOnScreen(chat, "kt"), "the table on screen")
        let codeNow = try XCTUnwrap(firstLines(state()).first { $0.row == "kw" }?.rect, "the code block on screen")
        point(table.minX + 12, table.midY).press(forDuration: 1.0)
        let word = try XCTUnwrap(selectionRects(state()).last, "the table's word selected")
        point(word.maxX, word.midY).press(forDuration: 0.2, thenDragTo: point(codeNow.minX + 60, codeNow.maxY + 14),
                                          withVelocity: .slow, thenHoldForDuration: 0.6)
        let ends = try XCTUnwrap(selectionEnds(state()), "a selection after the drag")
        XCTAssertTrue(ends.end.hasPrefix("kw:"), "the end in the code block: \(ends.end)")
        XCTAssertTrue(editMenuCopy.waitForExistence(timeout: 4), "the edit menu")
        shot("sel-k7-code")
        editMenuCopy.tap()
        var copied = ""
        XCTAssertTrue(waitFor(2) { copied = self.copiedText(self.state()) ?? ""; return copied.contains("widecode") }, "into the code: \(copied)")
        print("selection: table into code copied \(copied.debugDescription)")
        point(chat.frame.maxX - 8, table.midY).tap()
        _ = waitFor(2) { self.state()["sel"] == "none" }
        try selectAndCopy(chat, "kz", dx: 6, "压缩", shot: "sel-k8-cjk")
        // A line that begins right to left: what the long press selects is reported, not prescribed.
        let line = try XCTUnwrap(lineOnScreen(chat, "ka"), "ka on screen")
        point(line.maxX - 12, line.midY).press(forDuration: 1.0)
        print("selection: right to left line long-pressed at its right end: sel=\(state()["sel"] ?? "")")
        shot("sel-k9-rtl")
    }

    /// The wide code block lies under its sideways scroll view, and its text selects as any other: a long press on a
    /// word selects that word with the handles and the edit menu, and Copy copies it. With the word selected, the block
    /// still scrolls sideways under the finger, the highlight moving with the code, and a drag up or down that begins in
    /// it scrolls the conversation; the block's Copy button still copies.
    func testALongPressInTheWideCodeBlockSelectsAWord() throws {
        let chat = openChat(["YAHUI_UITEST_DEMO_KINDS": "1"])
        atRest(chat)
        let code = try XCTUnwrap(lineOnScreen(chat, "kw"), "the code block on screen")
        var s = state()
        let zone = try XCTUnwrap(zones(s).keys.first { $0.hasPrefix("code:") }, "the code block's sideways scroll view: \(s["hx"] ?? "")")
        let taps = int(s["taps"])
        // "column2", the third word of the block's first line ("widecode column1 column2 …").
        point(code.minX + 145, code.midY).press(forDuration: 1.0)
        s = state()
        let ends = try XCTUnwrap(selectionEnds(s), "the long press selected: \(s["sel"] ?? "")")
        XCTAssertTrue(ends.start.hasPrefix("kw:") && ends.end.hasPrefix("kw:"), "in the code block: \(s["sel"] ?? "")")
        XCTAssertEqual(s["fr"], "1", "the text is first responder")
        XCTAssertEqual(int(s["taps"]), taps, "the long press tapped nothing")
        let copy = editMenuCopy
        XCTAssertTrue(copy.waitForExistence(timeout: 4), "the edit menu offers Copy")
        shot("sel-c1-code-word")
        copy.tap()
        XCTAssertTrue(waitFor(2) { self.copiedText(self.state()) == "column2" }, "Copy copied the word: \(state()["copied"] ?? "")")

        // Sideways under the finger, from the right part of the block's line: the highlight moves with the code.
        s = state()
        let before = try XCTUnwrap(selectionRects(s).first, "the word's rect")
        let x0 = zones(s)[zone] ?? -1
        point(chat.frame.width * 0.8, code.midY).press(forDuration: 0.05, thenDragTo: point(chat.frame.width * 0.62, code.midY),
                                                       withVelocity: .slow, thenHoldForDuration: 0.3)
        atRest(chat)
        let slid = state()
        let dx = (zones(slid)[zone] ?? -1) - x0
        XCTAssertGreaterThan(dx, 20, "the code moved sideways: \(slid["hx"] ?? "")")
        XCTAssertEqual(num(slid, "y"), num(s, "y"), accuracy: 0.5, "the conversation stayed")
        XCTAssertEqual(slid["sel"], s["sel"], "the selection stayed")
        let after = try XCTUnwrap(selectionRects(slid).first, "the word still drawn")
        XCTAssertEqual(Double(before.minX - after.minX), dx, accuracy: 1, "the highlight moved with the code")
        XCTAssertEqual(after.minY, before.minY, accuracy: 0.5)
        shot("sel-c2-code-sideways")

        // Up and down from inside the block: the conversation scrolls, the code stays where it was.
        point(chat.frame.width * 0.5, code.midY).press(forDuration: 0.05, thenDragTo: point(chat.frame.width * 0.5, code.midY + 120),
                                                       withVelocity: .slow, thenHoldForDuration: 0.3)
        atRest(chat)
        let down = state()
        XCTAssertLessThan(num(down, "y"), num(slid, "y") - 60, "the conversation scrolled")
        XCTAssertEqual(zones(down)[zone] ?? -1, zones(slid)[zone] ?? -2, accuracy: 0.5, "the code stayed: \(down["hx"] ?? "")")
        point(chat.frame.width * 0.5, code.midY + 120).press(forDuration: 0.05, thenDragTo: point(chat.frame.width * 0.5, code.midY),
                                                             withVelocity: .slow, thenHoldForDuration: 0.3)
        atRest(chat)

        // The block's Copy button.
        let button = region("copy-code:")
        XCTAssertTrue(button.waitForExistence(timeout: 4), "the code block's Copy button")
        let tapsBefore = int(state()["taps"])
        button.tap()
        let copied = state()
        XCTAssertEqual(int(copied["taps"]), tapsBefore + 1, "one tap acted")
        XCTAssertTrue((copied["lastTap"] ?? "").hasPrefix("copy-code:"), "the Copy button: \(copied["lastTap"] ?? "")")
    }

    /// With a word of a link selected, its handles lie over the link: a drag that begins on the end handle moves the
    /// selection's end and taps nothing.
    func testADragOnAHandleOverALinkMovesIt() throws {
        let chat = openChat(["YAHUI_UITEST_DEMO_LINKS": "1"])
        for _ in 0..<6 { chat.swipeDown(velocity: .fast) }
        atRest(chat)
        let link = region("herdr:")
        XCTAssertTrue(link.waitForExistence(timeout: 5), "a Herdr address drawn")
        let f = link.frame
        point(f.midX, f.midY).press(forDuration: 1.0)
        var s = state()
        let ends = try XCTUnwrap(selectionEnds(s), "the long press on the link selected: \(s["sel"] ?? "")")
        let word = try XCTUnwrap(selectionRects(s).last, "the selected word's rect")
        XCTAssertTrue(f.insetBy(dx: -2, dy: -2).contains(CGPoint(x: word.maxX - 1, y: word.midY)), "the end handle lies over the link: \(word) in \(f)")
        let taps = int(s["taps"])
        shot("sel-h1-handle-on-link")
        point(word.maxX, word.midY).press(forDuration: 0.2, thenDragTo: point(chat.frame.maxX - 24, word.midY + 44),
                                          withVelocity: .slow, thenHoldForDuration: 0.6)
        s = state()
        shot("sel-h2-handle-dragged")
        let moved = try XCTUnwrap(selectionEnds(s), "a selection after the drag")
        XCTAssertEqual(moved.start, ends.start, "the start stayed")
        XCTAssertNotEqual(moved.end, ends.end, "the end moved")
        let word2 = try XCTUnwrap(selectionRects(s).last, "the selection drawn")
        XCTAssertGreaterThan(word2.maxX, word.maxX + 30, "the end handle went with the finger: \(word) -> \(word2)")
        XCTAssertEqual(int(s["taps"]), taps, "the drag tapped nothing")
        XCTAssertFalse(el("confirm.primary").exists, "no jump asked")
    }

    /// A word selected in a message that streams stays selected while the message grows after it.
    func testASelectionInAStreamingMessageStays() throws {
        let chat = openChat(["YAHUI_UITEST_DEMO_STREAM": "1"])
        XCTAssertTrue(waitFor(5) { self.atEnd(self.state()) }, "at the end")
        let line = try XCTUnwrap(firstLines(state()).first { $0.row == "streamed" }?.rect, "the streaming message")
        point(line.minX + 12, line.midY).press(forDuration: 1.0)
        let a = state()
        let ends = try XCTUnwrap(selectionEnds(a), "a word selected")
        XCTAssertTrue(ends.start.hasPrefix("streamed:") && ends.end.hasPrefix("streamed:"), "in the streaming message: \(a["sel"] ?? "")")
        Thread.sleep(forTimeInterval: 2)
        let b = state()
        XCTAssertGreaterThan(num(b, "h"), num(a, "h") + 10, "the message grew")
        XCTAssertEqual(b["sel"], a["sel"], "the selection stayed")
        shot("sel-s1-streaming")
    }

    /// Dark appearance: a word selected in an answer with its handles and menu (checked by the screenshot).
    func testSelectionInDarkAppearance() throws {
        let chat = openChat(theme: "dark")
        atRest(chat)
        let s = state()
        let answer = try XCTUnwrap(firstLines(s).last { $0.row.hasPrefix("la") && $0.rect.minY > chat.frame.minY + 90 && $0.rect.maxY < transcriptBottom(chat) - 160 },
                                   "an answer on screen: \(s["fl"] ?? "")")
        point(answer.rect.minX + 14, answer.rect.midY).press(forDuration: 1.0)
        XCTAssertNotNil(selectionEnds(state()), "selected")
        XCTAssertTrue(editMenuCopy.waitForExistence(timeout: 4), "the edit menu")
        shot("sel-d1-dark")
    }
}
