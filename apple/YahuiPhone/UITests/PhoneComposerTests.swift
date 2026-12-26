import UIKit
import XCTest

// The chat pane's native message box on the debug build's made-up
// fleet (YAHUI_UITEST_DEMO: kingfish's agent on build-box is bound to DemoConversation; no hub, no
// gateway): no composer in the page; typing, Send, Sending, delivered (the box empty, the message in the
// transcript), a refused send and a result unknown with their actions; the `/` menu's row put in the box,
// which keeps the keyboard; "+" and a chip; "Select model" and the effort list; the message's spacing at
// one line and several; the context ring's popover (account usage per account and quota group, the group switches in
// Settings); the tasks button and its sheet with made-up tasks; a long
// model value in the capsule, a change of the model on its way and its refusal.
// Screenshots in light and dark (YAHUI_SHOTS, composer-*.png).

final class PhoneComposerTests: XCTestCase {
    let env = ProcessInfo.processInfo.environment
    var app: XCUIApplication!

    override func setUpWithError() throws {
        try XCTSkipIf(UIDevice.current.userInterfaceIdiom == .pad, "iPhone only")
        continueAfterFailure = false
        app = XCUIApplication()
    }

    /// `size`: the text size (a content size category's name); nil: the default.
    func launch(dark: Bool = false, size: String? = nil) {
        app.launchArguments = ["-YahuiReset", "-appearanceTheme", dark ? "dark" : "light"] + (size.map { ["-UIPreferredContentSizeCategoryName", $0] } ?? [])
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

    /// The layout as the app reports it, in window points (PhoneDebugBridge's geometry, with YAHUI_CTL).
    func geometry() -> [String: Any]? {
        guard let dir = env["YAHUI_CTL"] else { return nil }
        let out = dir + "/geometry.out"
        try? FileManager.default.removeItem(atPath: out)
        FileManager.default.createFile(atPath: dir + "/geometry", contents: Data())
        guard waitFor(5, { FileManager.default.fileExists(atPath: out) }), let d = FileManager.default.contents(atPath: out) else { return nil }
        return try? JSONSerialization.jsonObject(with: d) as? [String: Any]
    }

    /// The shown box's glass as laid out. The box's accessibility frame is not it: that is the union of its
    /// controls' frames.
    func glass() -> CGRect? {
        guard let g = (geometry()?["composer"] as? [String: Any])?["glass"] as? [Double], g.count == 4 else { return nil }
        return CGRect(x: g[0], y: g[1], width: g[2], height: g[3])
    }

    /// The tasks sheet's rows as laid out, by task id. A row's accessibility frame is its list cell's, which does
    /// not show its indentation.
    func taskRows() -> [String: CGRect] {
        let rows = geometry()?["task_rows"] as? [String: [Double]] ?? [:]
        return rows.compactMapValues { $0.count == 4 ? CGRect(x: $0[0], y: $0[1], width: $0[2], height: $0[3]) : nil }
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
    /// `scrolling`: the list is dragged until the row is on screen (the largest text sizes put it further down).
    func openChat(scrolling: Bool = false) {
        app.showHomeTab("All")
        let row = el("home.row.kingfish")
        if scrolling {
            wait(app.descendants(matching: .any).matching(NSPredicate(format: "identifier BEGINSWITH 'home.row.'")).firstMatch, 15, "the machines' rows")
            let low = app.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.7)), high = app.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.4))
            for _ in 0..<12 where !(row.exists && row.frame.minY > 80 && row.frame.maxY < app.frame.height * 0.75) {
                low.press(forDuration: 0.05, thenDragTo: high)
            }
        }
        wait(row, 15, "kingfish on build-box").tap()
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

    /// A tap on the page left of the ring's popover (it stands over the page's right part, as high as Account Usage
    /// takes it): it closes the popover.
    func tapOutsidePopover() {
        app.webViews.firstMatch.coordinate(withNormalizedOffset: CGVector(dx: 0.05, dy: 0.2)).tap()
    }

    /// An element inside `parent`, by its identifier.
    func el(_ id: String, in parent: XCUIElement) -> XCUIElement {
        parent.descendants(matching: .any).matching(identifier: id).firstMatch
    }

    /// Whether an element inside `parent` has `text` in its label (a container's own label is empty).
    func has(_ parent: XCUIElement, _ text: String) -> Bool {
        parent.descendants(matching: .any).matching(NSPredicate(format: "label CONTAINS %@", text)).firstMatch.exists
    }

    /// The chat page's header info as the demo conversation has it, with `extra` (a JS object's members) added and
    /// without its context reading when `context` is false; put into the shown page (PhoneDebugBridge, YAHUI_CTL).
    func putInfo(context: Bool = true, model: String = "opus", _ extra: String = "") {
        let info = "{cwd:'/Users/example/src/kingfish',settings:[{category:'model',value:'\(model)'},{category:'effort',value:'medium'}]"
            + (context ? ",context:{used_tokens:52000,window_tokens:200000}" : "") + (extra.isEmpty ? "" : "," + extra) + "}"
        let js = "(()=>{const at=s=>new Date(Date.now()+s*1000).toISOString();yahuiChat.apply({header:{info:\(info)}});return 'ok'})()"
        XCTAssertTrue(waitFor(20) { self.page(js) == "ok" }, "the info in the page")
    }

    /// The share of pixels that differ between two pictures of one element (1 when their sizes differ).
    func difference(_ a: XCUIScreenshot, _ b: XCUIScreenshot) -> Double {
        guard let x = a.image.cgImage, let y = b.image.cgImage, x.width == y.width, x.height == y.height else { return 1 }
        func rgba(_ i: CGImage) -> [UInt8] {
            var d = [UInt8](repeating: 0, count: i.width * i.height * 4)
            d.withUnsafeMutableBytes { p in
                CGContext(data: p.baseAddress, width: i.width, height: i.height, bitsPerComponent: 8, bytesPerRow: i.width * 4,
                          space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)?
                    .draw(i, in: CGRect(x: 0, y: 0, width: i.width, height: i.height))
            }
            return d
        }
        let p = rgba(x), q = rgba(y)
        var n = 0
        for i in stride(from: 0, to: p.count, by: 4) where (0..<3).contains(where: { abs(Int(p[i + $0]) - Int(q[i + $0])) > 24 }) { n += 1 }
        return Double(n) / Double(x.width * x.height)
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
        tapOutsidePopover()
        XCTAssertTrue(waitFor(5) { !pop.exists }, "a tap outside closes it")

        // With the keyboard up: opened and closed, the draft kept.
        field.tap()
        wait(app.keyboards.firstMatch, 10, "the keyboard")
        field.typeText("Keep this draft")
        ring.tap()
        wait(pop, 5, "the popover over the keyboard")
        XCTAssertLessThanOrEqual(pop.frame.maxY, ring.frame.minY + 1, "above the ring: \(pop.frame) ring \(ring.frame)")
        shot("composer-12-context-keyboard-light")
        tapOutsidePopover()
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

    /// Account Usage under the context (DemoAccountUsage): kingfish's agent is Claude Code on build-box, and Claude
    /// Code is read on studio with one account, so the block is that account's, headed by the agent, the account and
    /// the machine that reads it, never as this session's. The block shows Claude Code whole, so the entry under it
    /// is Other Agents: it opens the list of the other agents in place (the settings' order; Claude Code not
    /// repeated, Grok Build, read nowhere, not in it) and closes it; it is closed again each time the popover opens.
    func test5bAccountUsageBlockAndOtherAgents() {
        launch()
        openChat()
        let ring = el("composer.ring"), pop = el("composer.context")
        ring.tap()
        wait(pop, 5, "the popover")
        XCTAssertTrue(app.staticTexts["26% used"].exists, "the context first")
        let block = wait(el("usage.block", in: pop), 5, "the block of the pane's account")
        let heading = el("usage.block.heading", in: pop).label
        XCTAssertTrue(heading.contains("Claude Code") && heading.contains("first@example.com") && heading.contains("Max"), heading)
        XCTAssertTrue(heading.contains("studio"), "read on another machine than the pane's: it is named: \(heading)")
        XCTAssertFalse(heading.contains("This Session"), heading)
        XCTAssertTrue(el("usage.window.five_hour", in: block).label.contains("40%"), el("usage.window.five_hour", in: block).label)
        XCTAssertTrue(el("usage.window.seven_day", in: block).label.contains("62%"), el("usage.window.seven_day", in: block).label)
        XCTAssertLessThan(app.staticTexts["26% used"].frame.minY, block.frame.minY, "the context above Account Usage")

        let all = el("usage.all", in: pop)
        XCTAssertEqual(all.label, "Other Agents", "the block shows the pane's agent whole")
        XCTAssertEqual(all.value as? String, "collapsed")
        XCTAssertFalse(el("usage.agent.codex").exists, "the list closed")
        shot("composer-11b-usage-light")
        all.tap()
        let codex = wait(el("usage.agent.codex", in: pop), 5, "the list open")
        XCTAssertEqual(all.value as? String, "expanded")
        let agy = el("usage.agent.agy", in: pop)
        XCTAssertTrue(agy.exists, "every other agent read somewhere")
        XCTAssertFalse(el("usage.agent.claude").exists, "the block's agent is not repeated")
        XCTAssertFalse(el("usage.agent.grok").exists, "an agent read nowhere is not listed")
        XCTAssertLessThan(codex.frame.minY, agy.frame.minY, "the settings' order")
        XCTAssertTrue(has(codex, "studio") && has(agy, "build-box"), "each with the machine that reads it")
        XCTAssertTrue(has(codex, "second@example.com") && has(codex, "third@example.com"), "both of Codex's accounts")
        XCTAssertTrue(el("usage.group.gemini-models", in: agy).exists && el("usage.group.claude-and-gpt-models", in: agy).exists,
                      "agy's two quota groups, each by its name")
        XCTAssertTrue(el("usage.window.gemini-models.five_hour", in: agy).exists && el("usage.window.claude-and-gpt-models.seven_day", in: agy).exists,
                      "each group's windows")
        shot("composer-11c-usage-others-light")
        all.tap()
        XCTAssertTrue(waitFor(5) { !self.el("usage.agent.codex").exists }, "closed again")
        XCTAssertEqual(all.value as? String, "collapsed")

        // Opened again: closed, whatever it was.
        all.tap()
        wait(el("usage.agent.codex", in: pop), 5, "the list open")
        ring.tap()
        XCTAssertTrue(waitFor(5) { !pop.exists }, "the popover closed")
        ring.tap()
        wait(pop, 5, "the popover again")
        XCTAssertEqual(el("usage.all", in: pop).value as? String, "collapsed", "closed each time the popover opens")
        XCTAssertFalse(el("usage.agent.codex").exists)
    }

    /// The session's own rate limits (put into the page, PhoneDebugBridge): the block is This Session, its windows
    /// those of the session. Without a context reading the ring stays while there is account usage: drawn empty, its
    /// popover says there is no reading yet, Account Usage under it.
    func test5cAccountUsageSessionAndNoReading() {
        guard env["YAHUI_CTL"] != nil else { return XCTFail("no control directory (YAHUI_CTL): the readings are put into the page") }
        launch()
        openChat()
        putInfo("rate_limits:[{window:'five_hour',used_percent:15,resets_at:at(7800),observed_at:at(-30)}]")
        let ring = el("composer.ring"), pop = el("composer.context")
        ring.tap()
        wait(pop, 5, "the popover")
        wait(el("usage.block", in: pop), 5, "the block")
        XCTAssertTrue(waitFor(5) { self.el("usage.block.heading", in: pop).label.contains("This Session") }, el("usage.block.heading", in: pop).label)
        let five = el("usage.window.five_hour", in: el("usage.block", in: pop))
        XCTAssertTrue(five.label.contains("15%"), "the session's own window: \(five.label)")
        XCTAssertFalse(el("usage.window.seven_day", in: el("usage.block", in: pop)).exists, "only the session's windows")
        shot("composer-11d-usage-session-light")
        ring.tap()
        XCTAssertTrue(waitFor(5) { !pop.exists }, "closed")

        // No context reading, no session reading: the ring for the account usage alone.
        putInfo(context: false)
        XCTAssertTrue(waitFor(10) { ring.label == "Account Usage" }, "the ring without a reading: \(ring.label)")
        XCTAssertTrue(ring.isEnabled, "the ring stays for the account usage")
        ring.tap()
        wait(pop, 5, "the popover")
        wait(el("composer.context.none", in: pop), 5, "no reading yet")
        XCTAssertFalse(app.staticTexts["26% used"].exists)
        XCTAssertTrue(el("usage.block.heading", in: pop).label.contains("first@example.com"), "the account's block again")
        shot("composer-11e-usage-no-reading-light")
    }

    /// Codex is signed in to two accounts (DemoAccountUsage): on the Codex pane of studio's carousel the block says
    /// which one the session uses is not confirmed, and draws no windows; the accounts are in All Agents, which lists
    /// every agent, the pane's first.
    func test5dAccountUsageNotConfirmed() {
        launch()
        app.showHomeTab("All")
        wait(el("home.row.carousel"), 10, "carousel on studio").tap()
        let ring = wait(el("composer.ring"), 15, "the ring of the agent's box")
        ring.tap()
        let pop = wait(el("composer.context"), 5, "the popover")
        let block = wait(el("usage.block", in: pop), 5, "the block")
        let heading = el("usage.block.heading", in: pop).label
        XCTAssertTrue(heading.contains("Codex"), heading)
        XCTAssertFalse(heading.contains("studio"), "read on the pane's machine: not named: \(heading)")
        XCTAssertFalse(heading.contains("@example.com"), "no account named as the session's: \(heading)")
        XCTAssertTrue(el("usage.block.text", in: block).label.contains("Not confirmed which of 2 accounts"), el("usage.block.text", in: block).label)
        XCTAssertFalse(el("usage.window.five_hour", in: block).exists, "no windows in the block")
        shot("composer-11f-usage-unconfirmed-light")
        let all = el("usage.all", in: pop)
        XCTAssertEqual(all.label, "All Agents", "not confirmed: the pane's agent stays in the list")
        all.tap()
        let codex = wait(el("usage.agent.codex", in: pop), 5, "the list open")
        XCTAssertTrue(has(codex, "second@example.com") && has(codex, "third@example.com"), "both accounts in the list")
        let claude = el("usage.agent.claude", in: pop)
        XCTAssertTrue(claude.exists && codex.frame.minY < claude.frame.minY, "every agent, the pane's first")
    }

    /// The popover of fix-sync's Antigravity CLI pane (studio; agy is read on build-box).
    @discardableResult
    func agyPopover() -> XCUIElement {
        app.showHomeTab("All")
        if !el("home.row.fix-sync").waitForExistence(timeout: 3) { el("home.row.yahui").tap() }
        wait(el("home.row.fix-sync"), 10, "fix-sync on studio").tap()
        let ring = wait(el("composer.ring"), 15, "the ring of the agent's box")
        XCTAssertTrue(waitFor(10) { ring.isEnabled }, "the ring can be pressed")
        ring.tap()
        return wait(el("composer.context"), 5, "the popover")
    }

    /// From the popover back to Home: the ring closes it, the back circle leaves the pane.
    func leavePane() {
        el("composer.ring").tap()
        XCTAssertTrue(waitFor(5) { !self.el("composer.context").exists }, "the popover closed")
        el("pane.back").tap()
        XCTAssertTrue(waitFor(5) { self.app.onHome }, "Home")
    }

    /// A switch of Settings, tapped.
    func flip(_ s: XCUIElement) {
        if s.switches.firstMatch.exists { s.switches.firstMatch.tap() } else { s.coordinate(withNormalizedOffset: CGVector(dx: 0.95, dy: 0.5)).tap() }
    }

    /// Antigravity CLI meters two quota groups (DemoAccountUsage): on its pane the block is its one account, headed
    /// once by the agent and the machine that reads it, then each group's name above its two windows, the reading's
    /// order (the bars draw the period mark: the screenshots, light and dark). The block shows agy whole: Other Agents
    /// opens the rest.
    func test5eAccountUsageQuotaGroups() {
        for dark in [false, true] {
            launch(dark: dark)
            let pop = agyPopover()
            let block = wait(el("usage.block", in: pop), 5, "the block")
            let heading = el("usage.block.heading", in: pop).label
            XCTAssertTrue(heading.contains("Antigravity CLI") && heading.contains("build-box"), heading)
            XCTAssertFalse(heading.contains("Gemini") || heading.contains("Claude and GPT"), "one heading for the account: \(heading)")
            let gemini = el("usage.group.gemini-models", in: block), other = el("usage.group.claude-and-gpt-models", in: block)
            XCTAssertEqual(gemini.label, "Gemini Models")
            XCTAssertEqual(other.label, "Claude and GPT models")
            let rows = ["gemini-models.five_hour", "gemini-models.seven_day", "claude-and-gpt-models.five_hour",
                        "claude-and-gpt-models.seven_day"].map { el("usage.window.\($0)", in: block) }
            XCTAssertTrue(rows.allSatisfy { $0.exists }, "two windows per group")
            XCTAssertTrue(rows[0].label.contains("55%") && rows[1].label.contains("20%"), rows[0].label + " / " + rows[1].label)
            XCTAssertTrue(rows[2].label.contains("32%") && rows[3].label.contains("10%"), rows[2].label + " / " + rows[3].label)
            XCTAssertTrue(gemini.frame.maxY <= rows[0].frame.minY + 1 && rows[1].frame.maxY <= other.frame.minY + 1
                          && other.frame.maxY <= rows[2].frame.minY + 1, "each name above its windows, in the reading's order")
            shot("composer-11g-usage-groups-\(dark ? "dark" : "light")")
            let all = el("usage.all", in: pop)
            XCTAssertEqual(all.label, "Other Agents", "the block shows agy whole")
            all.tap()
            wait(el("usage.agent.codex", in: pop), 5, "the rest listed")
            XCTAssertTrue(el("usage.agent.claude", in: pop).exists, "Claude Code listed")
            XCTAssertFalse(el("usage.agent.agy", in: pop).exists, "agy not repeated")
            app.terminate()
        }
    }

    /// Settings › Account Usage: right under Antigravity CLI's switch, while it is on, a switch per quota group, on by
    /// default, in the reading's order. Gemini Models off: agy's block has only the other group; both off: agy is in
    /// neither the block nor All Agents; a relaunch keeps both off; both on: both groups again.
    func test5fAccountUsageGroupSwitches() {
        launch()
        let agy = el("settings.accountUsage.agy")
        let gemini = el("settings.accountUsage.agy.gemini-models"), other = el("settings.accountUsage.agy.claude-and-gpt-models")
        func settings() {
            app.showHomeTab("Settings")
            for _ in 0..<8 where !(other.exists && other.isHittable) { app.swipeUp() }
            wait(other, 5, "Claude and GPT models' switch")
        }
        settings()
        XCTAssertTrue(gemini.exists, "Gemini Models' switch")
        XCTAssertTrue(agy.frame.maxY <= gemini.frame.minY + 1 && gemini.frame.maxY <= other.frame.minY + 1,
                      "right under the agent, in the reading's order: \(agy.frame) \(gemini.frame) \(other.frame)")
        XCTAssertEqual(gemini.value as? String, "1", "shown by default")
        XCTAssertEqual(other.value as? String, "1", "shown by default")
        // The agent off: its groups' switches go with it.
        flip(agy)
        XCTAssertTrue(waitFor(5) { agy.value as? String == "0" && !gemini.exists && !other.exists }, "agy off: no group switches")
        flip(agy)
        XCTAssertTrue(waitFor(5) { agy.value as? String == "1" && gemini.exists && other.exists }, "agy on: its group switches again")
        shot("composer-12a-usage-group-switches-light")

        flip(gemini)
        XCTAssertTrue(waitFor(5) { gemini.value as? String == "0" }, "Gemini Models off")
        var pop = agyPopover()
        var block = wait(el("usage.block", in: pop), 5, "the block")
        XCTAssertFalse(el("usage.group.gemini-models", in: block).exists, "no Gemini Models")
        XCTAssertFalse(el("usage.window.gemini-models.five_hour", in: block).exists, "nor its windows")
        XCTAssertTrue(el("usage.window.claude-and-gpt-models.five_hour", in: block).exists, "the other group's windows stay")
        shot("composer-12b-usage-one-group-light")
        leavePane()

        settings()
        flip(other)
        XCTAssertTrue(waitFor(5) { other.value as? String == "0" }, "Claude and GPT models off")
        func neither(_ what: String) {
            let pop = agyPopover()
            XCTAssertFalse(el("usage.block", in: pop).exists, "\(what): no block for agy")
            let all = wait(el("usage.all", in: pop), 5, "All Agents")
            XCTAssertEqual(all.label, "All Agents")
            all.tap()
            wait(el("usage.agent.codex", in: pop), 5, "\(what): the others listed")
            XCTAssertFalse(el("usage.agent.agy", in: pop).exists, "\(what): agy not listed")
        }
        neither("both off")

        // Relaunched without a reset: the switches are kept on this device.
        app.terminate()
        app.launchArguments = ["-appearanceTheme", "light"]
        app.launch()
        // The pane open at the quit comes back: back to Home.
        if el("pane.back").waitForExistence(timeout: 5) { el("pane.back").tap() }
        settings()
        XCTAssertEqual(gemini.value as? String, "0", "kept after a relaunch")
        XCTAssertEqual(other.value as? String, "0", "kept after a relaunch")
        neither("after the relaunch")
        leavePane()

        settings()
        flip(gemini)
        flip(other)
        XCTAssertTrue(waitFor(5) { gemini.value as? String == "1" && other.value as? String == "1" }, "both on")
        pop = agyPopover()
        block = wait(el("usage.block", in: pop), 5, "the block")
        XCTAssertTrue(el("usage.group.gemini-models", in: block).exists && el("usage.group.claude-and-gpt-models", in: block).exists,
                      "both groups again")
        app.terminate()
    }

    /// The tasks button and its sheet, with made-up tasks put into the page (PhoneDebugBridge, YAHUI_CTL): the
    /// button counts each task by its own state, wherever it is drawn; the sections come in order (Running,
    /// Waiting on Background Work, Finished), each with its rows in order; a task beneath its listed parent is
    /// drawn under it, indented, in the parent's section, unless the parent has finished and the task has not:
    /// then, as one whose parent is not listed, it is at the top level by its own state, so nothing that runs
    /// is hidden in the closed Finished section.
    func test6TaskSheet() {
        guard env["YAHUI_CTL"] != nil else { return XCTFail("no control directory (YAHUI_CTL): the tasks are put into the page") }
        launch()
        openChat()
        // In the source's order. Waiting: the review with its two shells (one runs); Running: the dev server, the
        // monitor still running under the finished comparison, and a build whose parent is not listed; Finished:
        // the comparison alone.
        let apply = "(()=>{const ago=s=>new Date(Date.now()-s*1000).toISOString();"
            + "yahuiChat.apply({header:{live:{activity:{state:'idle'},requests:[],queue:[],schedules:[],settings:[],tasks:["
            + "{id:'t-review',kind:'subagent',state:'waiting_background',title:'Review the index build',started_at:ago(600)},"
            + "{id:'t-old',kind:'subagent',state:'completed',title:'Compare the segment layouts',duration_ms:125000},"
            + "{id:'t-bench',kind:'background_shell',state:'running',title:'cargo bench',parent_task_id:'t-review',started_at:ago(300)},"
            + "{id:'t-serve',kind:'background_shell',state:'running',title:'npm run dev',started_at:ago(900)},"
            + "{id:'t-lint',kind:'background_shell',state:'completed',title:'make lint',parent_task_id:'t-review',duration_ms:40000},"
            + "{id:'t-tail',kind:'monitor',state:'running',title:'tail -f build.log',parent_task_id:'t-old',started_at:ago(200)},"
            + "{id:'t-build',kind:'background_shell',state:'running',title:'cargo build',parent_task_id:'t-gone',started_at:ago(60)}"
            + "]}}});return 'ok'})()"
        XCTAssertTrue(waitFor(20) { self.page(apply) == "ok" }, "the made-up tasks in the page")
        let button = el("composer.tasks")
        XCTAssertTrue(waitFor(10) { button.exists && button.label == "Background tasks, 4 running" },
                      "bench, serve, tail and build run, wherever they are drawn: \(button.label)")
        button.tap()
        let running = wait(el("taskSheet.running"), 5, "the tasks sheet")
        // The large detent: every section on screen. A drag while the sheet still rises is lost: first it stands
        // still; one more drag if the first did not take.
        var last = CGRect.null
        _ = waitFor(5) { let f = running.frame; defer { last = f }; return f == last }
        let large = { running.frame.minY < self.app.frame.height / 3 }
        for _ in 0..<2 where !large() {
            let bar = app.navigationBars["Background tasks"].coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5))
            bar.press(forDuration: 0.2, thenDragTo: app.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.05)))
            _ = waitFor(3, large)
        }
        XCTAssertTrue(large(), "the sheet at its large detent: \(running.frame)")
        let waiting = el("taskSheet.waiting"), finished = el("taskSheet.finished")
        XCTAssertTrue(waiting.exists && finished.exists, "three sections")
        XCTAssertTrue(running.frame.minY < waiting.frame.minY && waiting.frame.minY < finished.frame.minY, "Running, Waiting on Background Work, Finished")
        // The number a header shows: how many rows it holds.
        func count(_ e: XCUIElement) -> String? { e.label.components(separatedBy: CharacterSet.decimalDigits.inverted).last { !$0.isEmpty } }
        XCTAssertEqual(count(running), "3", running.label)
        XCTAssertEqual(count(waiting), "3", waiting.label)
        XCTAssertEqual(count(finished), "1", finished.label)

        func row(_ id: String) -> XCUIElement { el("taskSheet.row." + id) }
        let order = ["t-serve", "t-tail", "t-build", "t-review", "t-bench", "t-lint"]
        for id in order { wait(row(id), 5, id) }
        let tops = order.map { row($0).frame.minY }
        XCTAssertEqual(tops, tops.sorted(), "in order: \(zip(order, tops).map { "\($0) \($1)" })")
        XCTAssertTrue(running.frame.maxY <= row("t-serve").frame.minY + 1 && row("t-build").frame.maxY <= waiting.frame.minY + 1,
                      "Running holds the dev server, the monitor and the build")
        XCTAssertTrue(waiting.frame.maxY <= row("t-review").frame.minY + 1 && row("t-lint").frame.maxY <= finished.frame.minY + 1,
                      "Waiting holds the review and its shells, the running one and the finished one")
        XCTAssertTrue(row("t-bench").label.contains("cargo bench") && row("t-lint").label.contains("make lint"))
        // Indentation alone says a row is beneath another.
        func left(_ id: String) -> CGFloat { taskRows()[id]?.minX ?? .nan }
        let top = left("t-review")
        XCTAssertFalse(top.isNaN, "the rows' layout (YAHUI_CTL, PhoneDebugBridge): \(taskRows())")
        XCTAssertEqual(left("t-serve"), top, accuracy: 1)
        XCTAssertEqual(left("t-tail"), top, accuracy: 1, "its parent finished, it runs: at the top level")
        XCTAssertEqual(left("t-build"), top, accuracy: 1, "a parent not listed: at the top level")
        XCTAssertGreaterThan(left("t-bench"), top + 20, "beneath its parent, indented: \(taskRows())")
        XCTAssertEqual(left("t-lint"), left("t-bench"), accuracy: 1)
        shot("composer-13-tasks-sheet-light")

        XCTAssertFalse(row("t-old").exists, "Finished starts closed")
        finished.tap()
        wait(row("t-old"), 5, "Finished open")
        XCTAssertTrue(finished.frame.maxY <= row("t-old").frame.minY + 1, "the comparison in Finished")
        XCTAssertTrue(row("t-tail").frame.maxY <= waiting.frame.minY + 1, "its monitor still in Running")
        XCTAssertEqual(left("t-old"), top, accuracy: 1)
        shot("composer-14-tasks-finished-light")
        el("taskSheet.close").tap()
        XCTAssertTrue(waitFor(5) { !self.el("taskSheet").exists }, "closed")
    }

    /// The capsule's model, by its value's length and the room, for any agent: a value longer than the room keeps
    /// its end, cut at its start (as the page's chips), so two models of one provider look different and two that
    /// differ only at their start look the same; the row stays one line, at the default text size and the largest.
    /// Then a model chosen in the sheet: while the change holds the terminal, the line over the field says so; the
    /// agent's refusal is the page's note above the box, the capsule back on the model it was on. The values, the
    /// choices and the terminal's gate are put into the page (PhoneDebugBridge, YAHUI_CTL); the change's answer is
    /// held in the page and replaced by a refusal.
    /// With "+" in the row the capsule keeps the model's name whole; the effort gives way first.
    func test8ModelWholeBesideAttach() {
        guard env["YAHUI_CTL"] != nil else { return XCTFail("no control directory (YAHUI_CTL): the layout is read from the app") }
        // The long demo: a task runs, so the tasks button is in the row too.
        app.launchEnvironment["YAHUI_UITEST_DEMO_LONG"] = "1"
        launch()
        openChat()
        XCTAssertTrue(el("composer.add").exists && el("composer.tasks").exists, "+ and the tasks button in the row")
        var widths: [Double] = []
        XCTAssertTrue(waitFor(5) {
            widths = (self.geometry()?["composer"] as? [String: Any])?["model"] as? [Double] ?? []
            return widths.count == 2 && widths[1] > 0
        }, "the model's widths: \(widths)")
        XCTAssertGreaterThanOrEqual(widths.first ?? 0, (widths.last ?? 1) - 0.5, "the model whole (drawn, whole): \(widths)")
        shot("composer-18-model-whole-beside-attach-light")
    }

    func test7ModelCapsuleLongValueLineAndRefusal() {
        guard env["YAHUI_CTL"] != nil else { return XCTFail("no control directory (YAHUI_CTL): the values are put into the page") }
        let luna = "alpha/models/codex/gpt-6-luna", terra = "alpha/models/codex/gpt-6-terra", other = "beta/models/codex/gpt-6-terra"
        let list = "{commands:[],settings:[{category:'model',switch:'command',options:[{value:'\(luna)'},{value:'\(terra)'},{value:'\(other)'}]},"
            + "{category:'effort',switch:'command',options:[{value:'low',label:'Low'},{value:'medium',label:'Medium'},{value:'high',label:'High'}]}],notes:[]}"
        let models = el("composer.models"), ring = el("composer.ring")
        for (size, tag) in [("UICTContentSizeCategoryAccessibilityXXXL", "ax5"), ("UICTContentSizeCategoryL", "l")] {
            launch(size: size)
            openChat(scrolling: tag != "l")
            XCTAssertTrue(waitFor(20) { self.page("(()=>{yahuiChat.commands(\(list));return 'ok'})()") == "ok" }, "the choices in the page")
            var pictures: [String: XCUIScreenshot] = [:]
            for (i, v) in [luna, terra, other].enumerated() {
                putInfo(model: v)
                XCTAssertTrue(waitFor(10) { models.label == "\(v), Medium" }, "\(tag): the capsule names \(v): \(models.label)")
                RunLoop.current.run(until: Date().addingTimeInterval(0.5))
                // One line: the capsule on the row of Send, before the ring.
                XCTAssertEqual(models.frame.height, 44, accuracy: 0.5, "\(tag): \(models.frame)")
                XCTAssertEqual(models.frame.midY, sendButton.frame.midY, accuracy: 0.5, "\(tag): on the row of Send: \(models.frame) \(sendButton.frame)")
                XCTAssertLessThanOrEqual(models.frame.maxX, ring.frame.minX, "\(tag): before the ring: \(models.frame) \(ring.frame)")
                let p = models.screenshot()
                pictures[v] = p
                if let dir = env["YAHUI_SHOTS"] {
                    try? p.pngRepresentation.write(to: URL(fileURLWithPath: dir).appendingPathComponent("composer-15-capsule-\(tag)-\(i).png"))
                }
                shot("composer-15-long-model-\(tag)-\(i)")
            }
            let ends = difference(pictures[luna]!, pictures[terra]!), starts = difference(pictures[terra]!, pictures[other]!)
            XCTAssertGreaterThan(ends, 0.01, "\(tag): two models of one provider look different (their ends shown): \(ends)")
            XCTAssertLessThan(starts, 0.002, "\(tag): two that differ only at their start look the same (their starts cut): \(starts)")
            if tag != "l" { app.terminate() }
        }

        // A model chosen in the sheet; its answer is held in the page.
        putInfo(model: luna)
        XCTAssertTrue(waitFor(10) { models.label == "\(luna), Medium" }, models.label)
        XCTAssertEqual(page("(()=>{window.__answer=yahuiChat.settingResult;window.__held=[];yahuiChat.settingResult=r=>{window.__held.push(r)};return 'ok'})()"), "ok")
        models.tap()
        wait(el("modelSheet.row.\(terra)"), 5, "the sheet's models").tap()
        XCTAssertTrue(waitFor(5) { !self.el("modelSheet.close").exists }, "choosing a model closed the sheet")
        XCTAssertTrue(waitFor(10) { self.page("String(window.__held.length)") == "1" }, "setting.set sent and answered")
        // The made-up agent took it (its header names the new model): its reading is put back on the model it was on.
        RunLoop.current.run(until: Date().addingTimeInterval(1))
        putInfo(model: luna)
        // The change holds the terminal (`input_busy`, a command this page does not know as its own).
        func gate(_ on: Bool) -> String {
            let caps = on ? "{available:[],unavailable:{'prompt.submit':'input_busy','setting.set':'input_busy','agent.interrupt':'not_working'},gate_command:'cmd-x'}"
                : "{available:['prompt.submit','setting.set'],unavailable:{'agent.interrupt':'not_working'}}"
            let composer = on ? "{mode:'send',canSend:false,sendReason:'input_busy'}" : "{mode:'send',canSend:true}"
            return page("(()=>{yahuiChat.apply({header:{capabilities:\(caps)}});yahuiChat.setComposer(\(composer));return 'ok'})()") ?? "-"
        }
        XCTAssertEqual(gate(true), "ok")
        let hint = el("composer.hint")
        XCTAssertTrue(waitFor(5) { self.has(hint, "Changing the model…") }, "the line names the change: \(hint.exists ? hint.debugDescription : "no line")")
        XCTAssertEqual(models.label, "\(terra), Medium", "the capsule draws the model asked for")
        XCTAssertFalse(models.isEnabled, "not pressable while it waits")
        shot("composer-16-changing-model-light")

        // The agent refused: the page's note above the box, the capsule back on the model it was on; the terminal
        // still held (by another device now): the line says a message is on its way.
        let said = "The model is fixed for this workspace"
        XCTAssertEqual(page("(()=>{yahuiChat.settingResult=window.__answer;window.__answer({category:'model',value:'\(terra)',receipt:'delivered',"
                            + "result:{confirmed:false,reason:'agent_refused',message:'\(said)'}});return 'ok'})()"), "ok")
        let note = app.webViews.firstMatch.staticTexts.matching(NSPredicate(format: "label CONTAINS %@", "refused: \(said)")).firstMatch
        wait(note, 5, "the refusal's note")
        XCTAssertLessThanOrEqual(note.frame.maxY, el("composer.box").frame.minY + 1, "above the box: \(note.frame) box \(el("composer.box").frame)")
        XCTAssertTrue(waitFor(5) { models.label == "\(luna), Medium" }, "back on the model it was on: \(models.label)")
        XCTAssertTrue(waitFor(5) { self.has(hint, "Sending the previous message…") }, "\(hint.exists ? hint.debugDescription : "no line")")
        shot("composer-17-refused-light")
        XCTAssertEqual(gate(false), "ok")
        XCTAssertTrue(waitFor(5) { !hint.exists }, "the terminal free: no line")
    }
}
