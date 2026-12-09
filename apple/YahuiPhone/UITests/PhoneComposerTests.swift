import UIKit
import XCTest

// The chat pane's native message box on the debug build's made-up
// fleet (YAHUI_UITEST_DEMO: kingfish's agent on build-box is bound to DemoConversation; no hub, no
// gateway): no composer in the page; typing, Send, Sending, delivered (the box empty, the message in the
// transcript), a refused send and a result unknown with their actions; the `/` menu's row put in the box,
// which keeps the keyboard; "+" and a chip; "Select model" and the effort list; the message's spacing at
// one line and several; the context ring's popover. Screenshots in light and dark (YAHUI_SHOTS, composer-*.png).

final class PhoneComposerTests: XCTestCase {
    let env = ProcessInfo.processInfo.environment
    var app: XCUIApplication!

    override func setUpWithError() throws {
        try XCTSkipIf(UIDevice.current.userInterfaceIdiom == .pad, "iPhone only")
        continueAfterFailure = false
        app = XCUIApplication()
    }

    func launch(dark: Bool = false) {
        app.launchArguments = ["-YahuiReset", "-appearanceTheme", dark ? "dark" : "light"]
        app.launchEnvironment["YAHUI_UITEST_DEMO"] = "1"
        app.launchEnvironment["YAHUI_UITEST_PICK"] = "1"
        // The page's state on a failure (PhoneDebugBridge; ui.sh makes the directory).
        if let ctl = env["YAHUI_CTL"] { app.launchEnvironment["YAHUI_CTL"] = ctl }
        app.launch()
    }

    func shot(_ name: String) {
        guard let dir = env["YAHUI_SHOTS"] else { return }
        try? XCUIScreen.main.screenshot().pngRepresentation.write(to: URL(fileURLWithPath: dir).appendingPathComponent(name + ".png"))
    }

    func el(_ id: String) -> XCUIElement { app.descendants(matching: .any).matching(identifier: id).firstMatch }

    @discardableResult
    func wait(_ e: XCUIElement, _ t: TimeInterval = 15, _ what: String = "") -> XCUIElement {
        let found = e.waitForExistence(timeout: t)
        if !found {
            // What was on screen instead: a screenshot and the box's elements.
            shot("fail-" + (what.isEmpty ? "element" : what).filter { $0.isLetter || $0.isNumber })
            print("COMPOSERTREE \(el("composer.box").debugDescription)")
        }
        XCTAssertTrue(found, "missing \(what.isEmpty ? e.description : what)")
        return e
    }

    /// A script in the shown chat page (PhoneDebugBridge, with YAHUI_CTL); its result as text.
    func page(_ js: String, _ t: TimeInterval = 10) -> String? {
        guard let dir = env["YAHUI_CTL"] else { return nil }
        let out = dir + "/eval.out"
        try? FileManager.default.removeItem(atPath: out)
        FileManager.default.createFile(atPath: dir + "/eval.js", contents: Data(js.utf8))
        guard waitFor(t, { FileManager.default.fileExists(atPath: out) }) else { return nil }
        return try? String(contentsOfFile: out, encoding: .utf8)
    }

    /// The shown box's glass as laid out, in window points (PhoneDebugBridge's geometry, with YAHUI_CTL). The
    /// box's accessibility frame is not it: that is the union of its controls' frames.
    func glass() -> CGRect? {
        guard let dir = env["YAHUI_CTL"] else { return nil }
        let out = dir + "/geometry.out"
        try? FileManager.default.removeItem(atPath: out)
        FileManager.default.createFile(atPath: dir + "/geometry", contents: Data())
        guard waitFor(5, { FileManager.default.fileExists(atPath: out) }), let d = FileManager.default.contents(atPath: out),
              let o = try? JSONSerialization.jsonObject(with: d) as? [String: Any],
              let g = (o["composer"] as? [String: Any])?["glass"] as? [Double], g.count == 4 else { return nil }
        return CGRect(x: g[0], y: g[1], width: g[2], height: g[3])
    }

    func waitFor(_ t: TimeInterval, _ cond: () -> Bool) -> Bool {
        let end = Date().addingTimeInterval(t)
        while Date() < end {
            if cond() { return true }
            RunLoop.current.run(until: Date().addingTimeInterval(0.2))
        }
        return cond()
    }

    /// The pane of kingfish's agent, its chat page and the box, once the agent's choices and the attachment
    /// policy are in (the capsule names the model by its label, not its value; "+" is there). Each comes in
    /// its own state, within a frame of the page loading: the box draws the last of them.
    func openChat() {
        app.showHomeTab("Machines")
        wait(el("home.row.kingfish"), 15, "kingfish on build-box").tap()
        wait(el("composer.box"), 15, "the message box")
        let web = wait(app.webViews.firstMatch, 15, "the chat page")
        XCTAssertTrue(waitFor(15) { web.staticTexts.count > 1 }, "the conversation on the page")
        let ready = waitFor(15) {
            self.el("composer.models").label.contains("Opus 5.5") && self.el("composer.models").isEnabled && self.el("composer.add").exists
        }
        if !ready { print("COMPOSERPAGE \(page("yahuiChat.debug()") ?? "-") STATE \(page("yahuiChat.composer.state()") ?? "-")") }
        XCTAssertTrue(ready, "the agent's models: \(el("composer.models").label), \"+\": \(el("composer.add").exists)")
    }

    var field: XCUIElement { el("composer.field") }
    var sendButton: XCUIElement { el("composer.send") }
    func value(_ e: XCUIElement) -> String { e.value as? String ?? "" }
    func transcript(_ s: String) -> XCUIElement {
        app.webViews.firstMatch.staticTexts.matching(NSPredicate(format: "label CONTAINS %@", s)).firstMatch
    }

    func dismissKeyboard() {
        // A tap on the conversation (the page) puts the keyboard away.
        if app.keyboards.firstMatch.exists { app.webViews.firstMatch.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.25)).tap() }
        _ = waitFor(3) { !self.app.keyboards.firstMatch.exists }
    }

    /// The send flow through the box, light and dark.
    func test1SendFlow() {
        for dark in [false, true] {
            let mode = dark ? "dark" : "light"
            launch(dark: dark)
            openChat()
            XCTAssertFalse(app.webViews.firstMatch.textViews.firstMatch.exists, "no composer in the page")
            let box = el("composer.box"), web = app.webViews.firstMatch
            shot("composer-1-empty-\(mode)")
            print("COMPOSERTREE \(box.debugDescription)")
            XCTAssertLessThanOrEqual(web.frame.maxY, box.frame.minY + 1, "the page ends above the box: web \(web.frame) box \(box.frame)")
            XCTAssertFalse(sendButton.isEnabled, "nothing to send")
            XCTAssertTrue(el("composer.models").label.contains("Opus 5.5") && el("composer.models").label.contains("Medium"), el("composer.models").label)
            XCTAssertTrue(el("composer.add").exists && el("composer.ring").exists)
            for id in ["composer.add", "composer.models", "composer.send", "composer.ring"] {
                XCTAssertGreaterThanOrEqual(el(id).frame.height, 44, "\(id): 44 pt to tap")
            }

            // Typing: the box grows; Return is a new line; Send is enabled.
            field.tap()
            wait(app.keyboards.firstMatch, 10, "the keyboard")
            XCTAssertLessThanOrEqual(box.frame.maxY, app.keyboards.firstMatch.frame.minY + 1, "the box above the keyboard")
            let h0 = box.frame.height
            let prompt = "Rebuild the index with the sealed segments kept \(dark ? "B" : "A")"
            field.typeText("Rebuild the index\n")
            XCTAssertTrue(waitFor(3) { self.value(self.field) == "Rebuild the index\n" }, "Return is a new line: \(value(field))")
            // Each line grows the box (one line is the field's least height, the buttons' 44 pt).
            field.typeText("\n")
            XCTAssertTrue(waitFor(3) { box.frame.height > h0 + 10 }, "more lines: the box grows (\(h0) → \(box.frame.height))")
            field.typeText(XCUIKeyboardKey.delete.rawValue + XCUIKeyboardKey.delete.rawValue + " with the sealed segments kept \(dark ? "B" : "A")")
            XCTAssertTrue(waitFor(3) { self.value(self.field) == prompt }, "typed: \(value(field))")
            XCTAssertTrue(sendButton.isEnabled, "Send")
            shot("composer-2-typing-\(mode)")

            // Send: on its way, the text stays, read-only; Sending.
            sendButton.tap()
            XCTAssertTrue(waitFor(3) { self.sendButton.label == "Sending" }, "Sending: \(sendButton.label)")
            XCTAssertEqual(value(field), prompt, "the text stays while it is on its way")
            field.typeText("x")
            XCTAssertTrue(waitFor(2) { self.value(self.field) == prompt }, "read-only while on its way: \(value(field))")
            shot("composer-3-sending-\(mode)")
            // Delivered (DemoConversation: 4 s): the box empty, the message in the transcript.
            XCTAssertTrue(waitFor(15) { self.sendButton.label == "Send" && self.value(self.field) != prompt }, "delivered: the box empty (\(value(field)))")
            XCTAssertTrue(transcript(prompt).waitForExistence(timeout: 10), "the message in the transcript")

            // Refused: the text is the user's again, with the reason and Dismiss.
            field.typeText("Please refuse this one")
            sendButton.tap()
            wait(el("composer.status"), 10, "the refusal")
            XCTAssertTrue(el("composer.act.dismiss-receipt").exists, "Dismiss")
            XCTAssertEqual(value(field), "Please refuse this one")
            el("composer.act.dismiss-receipt").tap()
            XCTAssertTrue(waitFor(5) { !self.el("composer.status").exists }, "dismissed")

            // Result unknown: Check status and Unblock; Unblock gives the text back, not sent again.
            field.tap()
            field.typeText(String(repeating: XCUIKeyboardKey.delete.rawValue, count: 30) + "Check the unknown segments")
            XCTAssertTrue(waitFor(3) { self.value(self.field) == "Check the unknown segments" }, value(field))
            sendButton.tap()
            wait(el("composer.act.check"), 10, "Check status")
            XCTAssertTrue(el("composer.act.resolve").exists, "Unblock")
            XCTAssertFalse(sendButton.isEnabled, "nothing to send while its result is unknown")
            dismissKeyboard()
            shot("composer-4-unknown-\(mode)")
            el("composer.act.resolve").tap()
            XCTAssertTrue(waitFor(5) { !self.el("composer.status").exists && self.sendButton.isEnabled }, "unblocked")
            XCTAssertEqual(value(field), "Check the unknown segments", "the text is the user's again")
            app.terminate()
        }
    }

    /// "Select model": the agent's models (a description only where it has one), the current one checked,
    /// the effort one level in; a choice is `setting.set` and the capsule follows the agent.
    func test2ModelSheet() {
        for dark in [false, true] {
            let mode = dark ? "dark" : "light"
            launch(dark: dark)
            openChat()
            el("composer.models").tap()
            wait(el("modelSheet.row.opus"), 10, "the sheet's models")
            XCTAssertTrue(el("modelSheet.row.opus").isSelected, "the current model checked")
            XCTAssertFalse(el("modelSheet.row.sonnet").isSelected)
            XCTAssertTrue(app.staticTexts["For complex work and everyday tasks"].exists, "the source's description")
            XCTAssertTrue(el("modelSheet.row.haiku").exists, "a model without one")
            XCTAssertTrue(el("modelSheet.close").exists, "the close button")
            shot("composer-5-model-sheet-\(mode)")
            el("modelSheet.effort").tap()
            wait(el("effortList.row.high"), 5, "the effort list")
            XCTAssertTrue(el("effortList.row.medium").isSelected, "the current effort checked")
            shot("composer-6-effort-\(mode)")
            el("effortList.row.high").tap()
            wait(el("modelSheet.row.opus"), 5, "back at the models")
            XCTAssertTrue(waitFor(10) { self.el("modelSheet.effort").label.contains("High") }, "the effort follows: \(el("modelSheet.effort").label)")
            el("modelSheet.row.sonnet").tap()
            XCTAssertTrue(waitFor(5) { !self.el("modelSheet.close").exists }, "a model chosen closes the sheet")
            XCTAssertTrue(waitFor(10) { self.el("composer.models").label.contains("Sonnet 5.5") && self.el("composer.models").label.contains("High") },
                          "the capsule follows the agent: \(el("composer.models").label)")
            shot("composer-7-capsule-changed-\(mode)")
            app.terminate()
        }
    }

    /// The `/` menu stays in the page over the box: a tapped row is put in the box, which keeps the
    /// keyboard. "+" opens Photo Library and Choose Files; a picked file is a chip in the box.
    func test3SlashMenuAndAttachment() {
        launch()
        openChat()
        field.tap()
        wait(app.keyboards.firstMatch, 10, "the keyboard")
        field.typeText("/comp")
        let row = app.webViews.firstMatch.descendants(matching: .any).matching(NSPredicate(format: "label CONTAINS 'Compact the conversation'")).firstMatch
        wait(row, 10, "the `/` menu's row")
        XCTAssertLessThanOrEqual(row.frame.maxY, el("composer.box").frame.minY, "above the box")
        shot("composer-8-slash-menu-light")
        row.tap()
        XCTAssertTrue(waitFor(5) { self.value(self.field).hasPrefix("/compact") }, "the command in the box: \(value(field))")
        XCTAssertTrue(waitFor(3) { self.app.keyboards.firstMatch.exists }, "the box keeps the keyboard")
        field.typeText(String(repeating: XCUIKeyboardKey.delete.rawValue, count: 12))
        dismissKeyboard()

        el("composer.add").tap()
        wait(app.buttons["Photo Library"], 5, "Photo Library")
        XCTAssertTrue(app.buttons["Choose Files"].exists, "Choose Files")
        app.buttons["Photo Library"].tap()
        let chip = app.descendants(matching: .any).matching(NSPredicate(format: "identifier BEGINSWITH 'composer.file.'")).firstMatch
        wait(chip, 10, "the chip in the box")
        XCTAssertTrue(waitFor(5) { self.sendButton.isEnabled }, "a ready file is sendable")
        shot("composer-9-attachment-light")
        chip.buttons["Remove Photo 1.png"].tap()
        XCTAssertTrue(waitFor(5) { !chip.exists }, "removed")
    }

    /// The message keeps the buttons' visible edge (12 pt) above its first line and above the buttons
    /// under its last line, at one line and at several, and back at one. The glass is measured as laid out
    /// (the box's accessibility frame ends at its controls); a button is drawn 40 pt in its 44 pt target.
    func test4MessageSpacing() {
        launch()
        openChat()
        let box = el("composer.box"), models = el("composer.models")
        func gaps() -> (top: CGFloat, below: CGFloat, edge: CGFloat) {
            guard let g = glass() else {
                XCTFail("no layout of the box's glass (YAHUI_CTL, PhoneDebugBridge)")
                return (.nan, .nan, .nan)
            }
            return (field.frame.minY - g.minY, models.frame.minY + 2 - field.frame.maxY, g.maxY - (models.frame.maxY - 2))
        }
        let one = gaps()
        XCTAssertEqual(one.edge, 12, accuracy: 1, "under the buttons: \(one)")
        XCTAssertEqual(one.top, one.edge, accuracy: 3, "one line: above it as under the buttons: \(one)")
        XCTAssertEqual(one.below, one.edge, accuracy: 3, "one line: between it and the buttons: \(one)")
        let h1 = box.frame.height
        field.tap()
        wait(app.keyboards.firstMatch, 10, "the keyboard")
        field.typeText("First line\nSecond line\nThird line")
        XCTAssertTrue(waitFor(3) { box.frame.height > h1 + 30 }, "three lines: the box grows")
        let three = gaps()
        XCTAssertEqual(three.top, one.edge, accuracy: 3, "several lines: the first as far from the top as the buttons from the bottom: \(three)")
        XCTAssertEqual(three.below, one.edge, accuracy: 3, "several lines: the last as far from the buttons: \(three)")
        shot("composer-10-three-lines-light")
        field.typeText(String(repeating: XCUIKeyboardKey.delete.rawValue, count: 23))
        XCTAssertTrue(waitFor(3) { self.value(self.field) == "First line" }, value(field))
        XCTAssertTrue(waitFor(3) { abs(box.frame.height - h1) < 1 }, "back at one line: the box as it was (\(h1) → \(box.frame.height))")
        let back = gaps()
        XCTAssertEqual(back.top, one.top, accuracy: 1, "\(back)")
        XCTAssertEqual(back.below, one.below, accuracy: 1, "\(back)")
    }

    /// The ring opens its popover whenever there is a reading (the demo conversation has no breakdown):
    /// anchored above the ring, not a sheet; a tap outside closes it; with the keyboard up and down, the draft
    /// stays.
    func test5ContextPopover() {
        launch()
        openChat()
        let ring = el("composer.ring"), pop = el("composer.context")
        XCTAssertTrue(ring.isEnabled, "the ring can be pressed without a breakdown")
        ring.tap()
        wait(pop, 5, "the popover")
        XCTAssertTrue(app.staticTexts["26% used"].exists, "the reading")
        XCTAssertTrue(app.staticTexts["52k / 200k"].exists, "used / window")
        XCTAssertLessThanOrEqual(pop.frame.maxY, ring.frame.minY + 1, "above the ring: \(pop.frame) ring \(ring.frame)")
        XCTAssertLessThan(pop.frame.width, app.frame.width, "a popover, not a sheet: \(pop.frame)")
        shot("composer-11-context-light")
        app.webViews.firstMatch.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.2)).tap()
        XCTAssertTrue(waitFor(5) { !pop.exists }, "a tap outside closes it")

        // With the keyboard up: opened and closed, the draft kept.
        field.tap()
        wait(app.keyboards.firstMatch, 10, "the keyboard")
        field.typeText("Keep this draft")
        ring.tap()
        wait(pop, 5, "the popover over the keyboard")
        XCTAssertLessThanOrEqual(pop.frame.maxY, ring.frame.minY + 1, "above the ring: \(pop.frame) ring \(ring.frame)")
        shot("composer-12-context-keyboard-light")
        app.webViews.firstMatch.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.2)).tap()
        XCTAssertTrue(waitFor(5) { !pop.exists }, "closed")
        XCTAssertEqual(value(field), "Keep this draft")

        // With the keyboard down.
        dismissKeyboard()
        ring.tap()
        wait(pop, 5, "the popover")
        ring.tap()
        XCTAssertTrue(waitFor(5) { !pop.exists }, "the ring again closes it")
        XCTAssertEqual(value(field), "Keep this draft")
    }
}
