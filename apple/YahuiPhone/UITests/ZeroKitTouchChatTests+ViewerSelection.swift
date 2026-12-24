import UIKit
import XCTest

/// Selection by touch in the file sheet drawn by ZeroKit, as in the chat: the long press selects a word with the
/// system's handles and edit menu and the highlight on the canvas, a handle's drag extends it over lines, Copy copies
/// the selected text, the selection moves with the content, and a tap elsewhere ends it; in a file and in a Markdown
/// preview.
extension ZeroKitTouchChatTests {
    func testViewerSelectsAndCopies() throws {
        openFiles()
        let viewer = openLink("/Users/example/src/meadow/Sources/Meadow/Table.swift#L60")
        XCTAssertTrue(waitFor(8) { self.viewerState()["kind"] == "text" })
        var s = viewerAtRest()
        let f = viewer.frame

        // The long press on "level" in a row of the upper half (past the gutter and the row's indent).
        point(CGPoint(x: f.minX + 150, y: f.minY + f.height * 0.35)).press(forDuration: 1.0)
        s = viewerState()
        XCTAssertNotEqual(s["sel"] ?? "none", "none", "the long press selected")
        XCTAssertEqual(s["fr"], "1", "the text is first responder")
        XCTAssertEqual(s["hl"], "1", "the system's highlight is replaced")
        XCTAssertEqual(app.keyboards.count, 0, "no keyboard")
        let copy = editMenuCopy
        XCTAssertTrue(copy.waitForExistence(timeout: 4), "the edit menu offers Copy")
        shot("vsel-01-word")
        let word = try XCTUnwrap(selectionRects(s).last, "the word's rect: \(s)")
        XCTAssertGreaterThan(word.minX, f.minX + 30, "the highlight is on the code, not the line numbers")
        XCTAssertTrue(word.minY > f.minY && word.maxY < f.maxY, "the highlight is on screen: \(word)")
        copy.tap()
        var copied = ""
        XCTAssertTrue(waitFor(2) { copied = self.copiedText(self.viewerState()) ?? ""; return !copied.isEmpty }, "Copy copied")
        XCTAssertEqual(copied, "level", "the word")

        // The end handle down three lines: the selection runs over the lines between.
        let y0 = num(viewerState(), "y")
        point(CGPoint(x: word.maxX, y: word.midY)).press(forDuration: 0.2, thenDragTo: point(CGPoint(x: word.maxX + 30, y: word.maxY + 66)),
                                                          withVelocity: .slow, thenHoldForDuration: 0.6)
        s = viewerState()
        XCTAssertGreaterThanOrEqual(selectionRects(s).count, 3, "the selection is over lines: \(s["selRects"] ?? "")")
        XCTAssertEqual(num(s, "y"), y0, accuracy: 0.5, "dragging the handle did not scroll")
        shot("vsel-02-lines")
        let copyAgain = editMenuCopy
        XCTAssertTrue(copyAgain.waitForExistence(timeout: 4), "the edit menu after the drag")
        copyAgain.tap()
        XCTAssertTrue(waitFor(2) { copied = self.copiedText(self.viewerState()) ?? ""; return copied.contains("\n") }, "lines copied: \(copied)")

        // A drag up scrolls; the selection stays and its highlight moves with the content.
        s = viewerState()
        let before = try XCTUnwrap(selectionRects(s).first)
        point(CGPoint(x: f.maxX - 30, y: f.minY + f.height * 0.7))
            .press(forDuration: 0.05, thenDragTo: point(CGPoint(x: f.maxX - 30, y: f.minY + f.height * 0.5)), withVelocity: .slow, thenHoldForDuration: 0.3)
        let scrolled = viewerAtRest()
        let dy = num(scrolled, "y") - num(s, "y")
        XCTAssertGreaterThan(dy, 60, "it scrolled")
        XCTAssertEqual(scrolled["sel"], s["sel"], "the selection stayed")
        let after = try XCTUnwrap(selectionRects(scrolled).first, "the selection's start drawn")
        XCTAssertEqual(Double(before.minY - after.minY), dy, accuracy: 1, "the highlight moved with the content")
        XCTAssertEqual(after.minX, before.minX, accuracy: 0.5)
        shot("vsel-03-scrolled")

        // A tap on other text ends it.
        point(CGPoint(x: f.minX + 120, y: f.maxY - 120)).tap()
        XCTAssertTrue(waitFor(2) { self.viewerState()["sel"] == "none" }, "a tap elsewhere ended the selection")
        XCTAssertEqual(viewerState()["fr"], "0", "no longer first responder")
        closeSheet()

        // A Markdown preview: a word of its text.
        openLink("README.md")
        XCTAssertTrue(waitFor(8) { self.viewerState()["kind"] == "markdownSource" }, "Markdown opens as its source")
        wait(el("fileSheet.menu"), 5, "the sheet's menu").tap()
        wait(app.buttons["Preview"], 5, "Preview").tap()
        XCTAssertTrue(waitFor(5) { self.viewerState()["kind"] == "markdownPreview" }, "the preview: \(viewerState())")
        viewerAtRest()
        Thread.sleep(forTimeInterval: 0.5)
        shot("vsel-04-preview-fenced")
        point(CGPoint(x: f.minX + 60, y: f.minY + f.height * 0.25)).press(forDuration: 1.0)
        s = viewerState()
        XCTAssertNotEqual(s["sel"] ?? "none", "none", "the long press selected in the preview: \(s)")
        let mdCopy = editMenuCopy
        XCTAssertTrue(mdCopy.waitForExistence(timeout: 4), "the edit menu in the preview")
        shot("vsel-04-markdown")
        mdCopy.tap()
        XCTAssertTrue(waitFor(2) { !(self.copiedText(self.viewerState()) ?? "").isEmpty }, "Copy copied in the preview")
        closeSheet()
    }

    /// A word of a unified diff's line in the Changes sheet: the long press selects it with the edit menu, Copy copies it.
    private func diffSelectionPass(_ theme: String) {
        let probe = openCompactionDiff(theme)
        let f = el("changesSheet.diff").frame
        // "threshold" on the diff's fourth row (rows 21 points high from 8 down, past both number columns).
        point(CGPoint(x: f.minX + 165, y: f.minY + 8 + 3.5 * 21)).press(forDuration: 1.0)
        let s = viewerState()
        XCTAssertNotEqual(s["sel"] ?? "none", "none", "the long press selected in the diff: \(s)")
        let copy = editMenuCopy
        XCTAssertTrue(copy.waitForExistence(timeout: 4), "the edit menu in the diff")
        shot("vsel-05-diff-" + theme)
        copy.tap()
        var copied = ""
        XCTAssertTrue(waitFor(2) { copied = self.copiedText(self.viewerState()) ?? ""; return !copied.isEmpty }, "Copy copied in the diff")
        XCTAssertEqual(copied, "threshold", "the word")
        el("changesSheet.close").tap()
        XCTAssertTrue(probe.waitForNonExistence(timeout: 5), "the sheet closed")
    }

    func testViewerSelectsInADiffLight() { diffSelectionPass("light") }
    func testViewerSelectsInADiffDark() { diffSelectionPass("dark") }

    /// Find from the sheet's menu: the chat's find bar over the sheet's bottom, above the keyboard while it is up and
    /// above the safe area's bottom while it is down; what the bar and the keyboard cover is the viewer's room past its
    /// end. The count, next and previous (they wrap), each match scrolled into the room above the bar; Done.
    private func viewerFindPass(_ theme: String) {
        openFiles(theme: theme)
        let viewer = openLink("/Users/example/src/meadow/Sources/Meadow/Table.swift#L60")
        XCTAssertTrue(waitFor(8) { self.viewerState()["kind"] == "text" })
        let rest = viewerAtRest()
        wait(el("fileSheet.menu"), 5, "the sheet's menu").tap()
        wait(app.buttons["Find"], 5, "Find in the menu").tap()
        let bar = wait(el("find.bar"), 4, "the find bar")
        typeFind("merged")
        XCTAssertTrue(waitFor(3) { self.findCount.hasPrefix("1 of ") }, "the first match: \(findCount)")
        let total = Int(findCount.split(separator: " ").last ?? "") ?? 0
        XCTAssertGreaterThan(total, 1, "more than one match: \(findCount)")
        // The room past the end reaches from the viewer's bottom up to the bar's top, once the keyboard (if one is
        // shown) has stopped.
        var s: [String: String] = [:]
        var covered = 0.0
        let matched = waitFor(4) {
            s = self.viewerAtRest()
            covered = Double(viewer.frame.maxY - bar.frame.minY)
            return abs(self.num(s, "insetBottom") - covered) < 1.5
        }
        XCTAssertTrue(matched, "the bar and what is under it are room past the end: covered \(covered), viewer \(viewer.frame), "
                      + "bar \(bar.frame), field \(el("find.field").frame), \(s)")
        XCTAssertGreaterThan(Double(viewer.frame.maxY - bar.frame.maxY), 20, "the bar is above the safe area's bottom (kb=\(s["kb"] ?? "-"))")
        /// The current match's row lies between the viewer's top and the bar.
        func shown(_ s: [String: String]) -> Bool {
            let y = num(s, "findY")
            return y >= 0 && y + 20 <= num(s, "vh") - num(s, "insetBottom")
        }
        XCTAssertTrue(shown(s), "the first match above the bar: \(s)")
        shot("vfind-01-first-" + theme)
        let y1 = num(s, "y")
        el("find.next").tap()
        XCTAssertTrue(waitFor(2) { self.findCount.hasPrefix("2 of ") }, "the second match: \(findCount)")
        el("find.previous").tap()
        el("find.previous").tap()
        XCTAssertTrue(waitFor(2) { self.findCount.hasPrefix("\(total) of ") }, "previous wraps to the last: \(findCount)")
        s = viewerAtRest()
        XCTAssertGreaterThan(num(s, "y"), y1 + 200, "the last match scrolled to: \(s)")
        XCTAssertTrue(shown(s), "the last match above the bar: \(s)")
        shot("vfind-02-last-" + theme)
        // The keyboard down (the field's Search key): the bar above the safe area's bottom, still where the room past
        // the end begins, and the match above it.
        el("find.field").typeText("\n")
        var down: [String: String] = [:]
        XCTAssertTrue(waitFor(4) {
            down = self.viewerAtRest()
            return down["kb"] == "0" && abs(self.num(down, "insetBottom") - Double(viewer.frame.maxY - bar.frame.minY)) < 1.5
        }, "the keyboard down, the bar's top is where the room past the end begins: \(down), bar \(bar.frame)")
        XCTAssertTrue(shown(down), "the last match above the bar with the keyboard down: \(down)")
        shot("vfind-03-keyboard-down-" + theme)
        el("find.done").tap()
        XCTAssertTrue(el("find.bar").waitForNonExistence(timeout: 3), "Done closes the bar")
        XCTAssertTrue(waitFor(3) { abs(self.num(self.viewerAtRest(), "insetBottom") - self.num(rest, "insetBottom")) < 0.5 },
                      "the room past the end is back: \(viewerState())")
        closeSheet()
    }

    func testViewerFindsLight() { viewerFindPass("light") }
    func testViewerFindsDark() { viewerFindPass("dark") }

    /// At a larger chat text size the viewer's text is larger too: a file and a Markdown preview at 150 %.
    func testViewerFollowsTheChatTextSize() {
        // The text size as the app keeps it: a JSON number, given as data in the launch arguments ("150").
        openFiles(arguments: ["-yahui.chatZoom", "<313530>"])
        openLink("/Users/example/src/meadow/Sources/Meadow/Table.swift#L60")
        XCTAssertTrue(waitFor(8) { self.viewerState()["kind"] == "text" })
        XCTAssertEqual(viewerAtRest()["scale"], "1.50", "the viewer's text at the chat's size: \(viewerState())")
        Thread.sleep(forTimeInterval: 0.5)
        shot("vzoom-file")
        closeSheet()
        openLink("README.md")
        XCTAssertTrue(waitFor(8) { self.viewerState()["kind"] == "markdownSource" }, "Markdown opens as its source")
        wait(el("fileSheet.menu"), 5, "the sheet's menu").tap()
        wait(app.buttons["Preview"], 5, "Preview").tap()
        XCTAssertTrue(waitFor(5) { self.viewerState()["kind"] == "markdownPreview" }, "the preview: \(viewerState())")
        viewerAtRest()
        Thread.sleep(forTimeInterval: 0.5)
        shot("vzoom-preview")
        closeSheet()
    }
}
