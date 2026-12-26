import UIKit
import XCTest

/// The message box under the ZeroKit chat on the iPhone (Settings › Appearance › Renderer: ZeroKit), on the debug
/// build's made-up fleet (YAHUI_UITEST_DEMO: kingfish's agent on build-box is bound to DemoConversation, which
/// delivers a prompt after 4 s and holds the write gate until then; YAHUI_UITEST_DEMO_LONG makes it longer than the
/// screen). The box draws the chat's composer model: enabled with the agent's placeholder, typing, Send: the message
/// a bubble at the conversation's end at the tap, the box empty and editable, only Send waiting until the delivery;
/// with the keyboard up the latest message stays above the box, and with it down again too; "Select model" and the
/// effort list; the context ring's popover; the tasks sheet. Screenshots (YAHUI_SHOTS, zkc-*.png).
final class ZeroKitComposerTests: XCTestCase {
    let env = ProcessInfo.processInfo.environment
    var app: XCUIApplication!

    override func setUpWithError() throws {
        try XCTSkipIf(UIDevice.current.userInterfaceIdiom == .pad, "iPhone only")
        continueAfterFailure = false
        app = XCUIApplication()
    }

    func el(_ id: String) -> XCUIElement { app.descendants(matching: .any).matching(identifier: id).firstMatch }

    func shot(_ name: String) {
        guard let dir = env["YAHUI_SHOTS"] else { return }
        try? XCUIScreen.main.screenshot().pngRepresentation.write(to: URL(fileURLWithPath: dir).appendingPathComponent(name + ".png"))
    }

    @discardableResult
    func wait(_ e: XCUIElement, _ t: TimeInterval = 15, _ what: String) -> XCUIElement {
        let found = e.waitForExistence(timeout: t)
        if !found {
            shot("fail-" + what.filter { $0.isLetter || $0.isNumber })
            print("COMPOSERTREE \(el("composer.box").debugDescription)")
        }
        XCTAssertTrue(found, "missing \(what)")
        return e
    }

    func waitFor(_ t: TimeInterval, _ cond: () -> Bool) -> Bool {
        let end = Date().addingTimeInterval(t)
        while Date() < end {
            if cond() { return true }
            RunLoop.current.run(until: Date().addingTimeInterval(0.2))
        }
        return cond()
    }

    var chat: XCUIElement { el("pane.chat.zerokit") }
    var box: XCUIElement { el("composer.box") }
    var field: XCUIElement { el("composer.field") }
    var sendButton: XCUIElement { el("composer.send") }

    /// A point of the transcript where it shows: the message box (with the command list over it) and the keyboard lie
    /// over the chat's bottom. `dx`, `dy`: of the part above them.
    func transcriptPoint(_ dx: CGFloat, _ dy: CGFloat) -> XCUICoordinate {
        let c = chat.frame
        let list = el("composer.commands")
        // An open list lies over the box's top; the box's own frame then reaches the window's top (it contains the
        // list's tap-outside area), so the list's top bounds the transcript.
        let bottom = min(c.maxY, list.exists ? list.frame.minY : box.frame.minY)
        return app.coordinate(withNormalizedOffset: .zero)
            .withOffset(CGVector(dx: c.minX + c.width * dx, dy: c.minY + (bottom - c.minY) * dy))
    }

    /// The chat's bottom inset reaches the message box's top (it lies over the chat, as the keyboard does).
    func insetReachesTheBox() -> Bool {
        abs((Double(state()["insetBottom"] ?? "") ?? .nan) - Double(chat.frame.maxY - box.frame.minY)) < 12
    }
    var keyboard: XCUIElement { app.keyboards.firstMatch }
    func value(_ e: XCUIElement) -> String { e.value as? String ?? "" }

    /// The chat's reading as the DEBUG build exposes it (`ZeroKitTouchChatAdapter.debugState`); `chat`: the chat
    /// view's identifier.
    func state(_ chat: String = "pane.chat.zerokit") -> [String: String] {
        let value = wait(el(chat + ".state"), 5, "the chat's state").value as? String ?? ""
        print("touch state: \(value)")
        var d: [String: String] = [:]
        for part in value.split(separator: " ") {
            let kv = part.split(separator: "=", maxSplits: 1)
            if kv.count == 2 { d[String(kv[0])] = String(kv[1]) }
        }
        return d
    }

    func offset(_ position: String?) -> Double { Double((position ?? "").split(separator: "@").last ?? "") ?? .nan }

    /// The transcript at its end and following the latest message (its position is the end's, at rest).
    func atEnd(_ s: [String: String]) -> Bool {
        s["follow"] == "1" && abs((Double(s["y"] ?? "") ?? .nan) - (Double(s["max"] ?? "") ?? .nan)) < 1
    }

    /// The text as the reading words it (`lastItem`: whitespace as `_`).
    func oneWord(_ s: String) -> String { s.split(whereSeparator: { $0.isWhitespace }).joined(separator: "_") }

    /// The last row drawn (`tail`), the working line left out.
    func lastRow(_ s: [String: String]) -> String? {
        (s["tail"] ?? "").split(separator: ",").filter { $0 != "working" }.last.map(String.init)
    }

    /// A message sent is the conversation's last as its bubble (`sent:`) until the record shows it (the demo holds
    /// the record back until the delivery).
    func bubbleLast(_ s: [String: String]) -> Bool { lastRow(s)?.hasPrefix("sent:") == true }

    /// The record shows the message sent, `text`: its item is the last row, in the bubble's place (no `sent:` row
    /// left, 03.03 §9 "Where the GUI draws an entry").
    func recordedLast(_ s: [String: String], _ text: String) -> Bool {
        s["lastItem"] == oneWord(text) && lastRow(s).map { !$0.hasPrefix("sent:") } == true
            && !(s["tail"] ?? "").contains("sent:")
    }

    /// The demo with ZeroKit chosen in Settings › Appearance, then kingfish's chat and its box; `demo`: further demo
    /// switches.
    func openChat(dark: Bool = false, demo: [String] = []) {
        app.launchArguments = ["-YahuiReset", "-appearanceTheme", dark ? "dark" : "light"]
        // Only this launch's switches: an earlier launch's stay in the environment otherwise.
        app.launchEnvironment = ["YAHUI_UITEST_DEMO": "1"]
        app.launchEnvironment["YAHUI_UITEST_DEMO_LONG"] = "1"
        for d in demo { app.launchEnvironment["YAHUI_UITEST_DEMO_" + d] = "1" }
        // "+" picks an image without the system's pickers.
        app.launchEnvironment["YAHUI_UITEST_PICK"] = "1"
        app.launch()
        app.showHomeTab("Settings")
        wait(el("settings.appearance"), 10, "Settings › Appearance").tap()
        wait(app.buttons["ZeroKit"], 5, "the ZeroKit segment").tap()
        app.navigationBars.buttons.element(boundBy: 0).tap()
        app.showHomeTab("All")
        wait(el("home.row.kingfish"), 15, "kingfish on build-box").tap()
        wait(chat, 15, "the ZeroKit chat")
        wait(box, 15, "the message box")
        XCTAssertFalse(app.webViews.firstMatch.exists, "no chat page")
        // The agent's choices come in their own answer: the capsule names the model by its label.
        XCTAssertTrue(waitFor(15) { self.el("composer.models").label.contains("Opus 5.5") && self.el("composer.models").isEnabled },
                      "the agent's models: \(el("composer.models").label)")
    }

    /// The send flow, the keyboard over the transcript, the model sheet and the context popover.
    func testSendKeyboardModelAndContext() {
        openChat()
        // Enabled, with the agent's placeholder; nothing to send yet; the model, the effort and the ring.
        XCTAssertTrue(field.isEnabled, "the field takes text")
        XCTAssertEqual(field.placeholderValue, "Message Claude", "the agent's placeholder")
        XCTAssertFalse(sendButton.isEnabled, "nothing to send")
        XCTAssertTrue(el("composer.models").label.contains("Medium"), el("composer.models").label)
        XCTAssertTrue(el("composer.ring").exists, "the context ring")
        XCTAssertTrue(waitFor(5) { self.insetReachesTheBox() }, "the chat's inset reaches the box: \(chat.frame) \(box.frame) \(state())")
        XCTAssertTrue(waitFor(8) { self.atEnd(self.state()) }, "at the latest message")
        let rest = state()
        XCTAssertGreaterThan(Double(rest["max"] ?? "") ?? 0, 300, "the conversation is longer than the screen")
        shot("zkc-01-empty")

        // The keyboard: the box above it, the chat as tall with its bottom inset up to the box, still at its latest message.
        field.tap()
        wait(keyboard, 10, "the keyboard")
        XCTAssertTrue(waitFor(3) { self.box.frame.maxY <= self.keyboard.frame.minY + 1 }, "the box above the keyboard: \(box.frame)")
        XCTAssertTrue(waitFor(5) { (Double(self.state()["insetBottom"] ?? "") ?? 0) > (Double(rest["insetBottom"] ?? "") ?? 0) + 100 },
                      "the keyboard's height in the chat's inset")
        XCTAssertEqual(state()["vh"], rest["vh"], "the chat keeps its height over the keyboard")
        XCTAssertTrue(waitFor(5) { self.insetReachesTheBox() }, "the chat's inset reaches the box: \(chat.frame) \(box.frame) \(state())")
        XCTAssertTrue(waitFor(5) { self.atEnd(self.state()) }, "the latest message above the box with the keyboard up")
        shot("zkc-02-keyboard")

        // Typing: Send enabled.
        let prompt = "Rebuild the index with the sealed segments kept"
        field.typeText(prompt)
        XCTAssertTrue(waitFor(3) { self.value(self.field) == prompt }, "typed: \(value(field))")
        XCTAssertTrue(waitFor(3) { self.sendButton.isEnabled }, "Send")
        shot("zkc-03-typed")

        // Send: at the tap the message is a bubble at the conversation's end and the box is empty and takes text;
        // only Send waits while the delivery holds the write gate.
        sendButton.tap()
        XCTAssertTrue(waitFor(3) { self.value(self.field).isEmpty }, "the box empty at the tap: \(value(field))")
        XCTAssertTrue(waitFor(3) { self.bubbleLast(self.state()) }, "the bubble the last message: \(state()["tail"] ?? "")")
        let next = "And the logs"
        field.typeText(next)
        XCTAssertTrue(waitFor(3) { self.value(self.field) == next }, "the box takes text at once: \(value(field))")
        XCTAssertFalse(sendButton.isEnabled, "Send waits for the delivery")
        XCTAssertEqual(sendButton.label, "Send")
        shot("zkc-04-send-waits")

        // Delivered: Send again; the message the transcript's latest, the transcript at its end above the box.
        XCTAssertTrue(waitFor(15) { self.sendButton.isEnabled }, "delivered: Send again")
        XCTAssertTrue(waitFor(10) { self.recordedLast(self.state(), prompt) }, "the recorded message in the bubble's place: \(state()["tail"] ?? "")")
        XCTAssertTrue(waitFor(5) { self.atEnd(self.state()) }, "the transcript at the new message")
        XCTAssertTrue(keyboard.exists, "the keyboard stays")
        XCTAssertEqual(value(field), next, "the text typed meanwhile stays")
        shot("zkc-05-delivered-keyboard")
        field.typeText(String(repeating: XCUIKeyboardKey.delete.rawValue, count: next.count))
        XCTAssertTrue(waitFor(3) { self.value(self.field).isEmpty }, "the box empty again: \(value(field))")

        // A tap on the transcript puts the keyboard away; the chat is as tall as before, at its end.
        transcriptPoint(0.5, 0.4).tap()
        XCTAssertTrue(waitFor(5) { !self.keyboard.exists }, "a tap on the transcript puts the keyboard away")
        XCTAssertTrue(waitFor(5) { self.state()["insetBottom"] == rest["insetBottom"] }, "the chat's inset as before: \(state())")
        XCTAssertEqual(state()["vh"], rest["vh"], "the chat as tall as before")
        XCTAssertTrue(waitFor(5) { self.atEnd(self.state()) }, "the new message above the box with the keyboard down")
        shot("zkc-06-keyboard-down")

        // "Select model": the agent's models, the current one checked; the effort one level in; a model chosen
        // closes the sheet and the capsule follows the agent.
        el("composer.models").tap()
        wait(el("modelSheet.row.opus"), 10, "the sheet's models")
        XCTAssertTrue(el("modelSheet.row.opus").isSelected, "the current model checked")
        XCTAssertFalse(el("modelSheet.row.sonnet").isSelected)
        XCTAssertTrue(app.staticTexts["For complex work and everyday tasks"].exists, "the source's description")
        shot("zkc-07-model-sheet")
        el("modelSheet.effort").tap()
        wait(el("effortList.row.high"), 5, "the effort list")
        XCTAssertTrue(el("effortList.row.medium").isSelected, "the current effort checked")
        shot("zkc-08-effort")
        el("effortList.row.high").tap()
        wait(el("modelSheet.row.opus"), 5, "back at the models")
        XCTAssertTrue(waitFor(10) { self.el("modelSheet.effort").label.contains("High") }, "the effort follows: \(el("modelSheet.effort").label)")
        el("modelSheet.row.sonnet").tap()
        XCTAssertTrue(waitFor(5) { !self.el("modelSheet.close").exists }, "a model chosen closes the sheet")
        XCTAssertTrue(waitFor(10) { self.el("composer.models").label.contains("Sonnet 5.5") && self.el("composer.models").label.contains("High") },
                      "the capsule follows the agent: \(el("composer.models").label)")
        shot("zkc-09-capsule-changed")

        // The context ring: its popover above it with the reading; a tap outside closes it.
        let ring = el("composer.ring"), pop = el("composer.context")
        ring.tap()
        wait(pop, 5, "the popover")
        XCTAssertTrue(app.staticTexts["26% used"].exists, "the reading")
        XCTAssertTrue(app.staticTexts["52k / 200k"].exists, "used / window")
        XCTAssertLessThanOrEqual(pop.frame.maxY, ring.frame.minY + 1, "above the ring: \(pop.frame) ring \(ring.frame)")
        XCTAssertLessThan(pop.frame.width, app.frame.width, "a popover, not a sheet: \(pop.frame)")
        shot("zkc-10-context")
        transcriptPoint(0.05, 0.2).tap()
        XCTAssertTrue(waitFor(5) { !pop.exists }, "a tap outside closes it")
        shot("zkc-11-context-closed")
    }

    /// The tasks button (how many run) and its sheet: the running sub-agent, and the finished background shell under
    /// Finished (closed until opened). The sub-agent's row opens its conversation inside the sheet; Done closes it all.
    func testTasksAndTheSubagent() {
        openChat()
        let tasks = wait(el("composer.tasks"), 10, "the tasks button")
        XCTAssertTrue(tasks.label.contains("1"), "one task runs: \(tasks.label)")
        shot("zkc-20-tasks-button")
        tasks.tap()
        wait(el("taskSheet"), 5, "the tasks sheet")
        let review = wait(el("taskSheet.row.task-review"), 5, "the sub-agent's row")
        XCTAssertTrue(review.label.contains("Review the compaction plan"), review.label)
        XCTAssertFalse(el("taskSheet.row.task-bench").exists, "Finished is closed")
        el("taskSheet.finished").tap()
        let bench = wait(el("taskSheet.row.task-bench"), 5, "the finished shell's row")
        XCTAssertTrue(bench.label.contains("Benchmark the grouping on machine-a"), bench.label)
        shot("zkc-21-tasks-sheet")

        review.tap()
        let title = wait(el("subagentSheet.title"), 10, "the sub-agent's conversation in the sheet")
        XCTAssertTrue(title.label.contains("Review the compaction plan"), title.label)
        // Drawn by ZeroKit, as the parent chat is: its words are read through the sub-agent chat's reading.
        let said = oneWord("No step deletes data before the swap")
        XCTAssertTrue(waitFor(15) { self.state("subagentSheet.zerokit")["lastItem"]?.hasPrefix(said) == true },
                      "the sub-agent's messages: \(state("subagentSheet.zerokit")["lastItem"] ?? "")")
        shot("zkc-22-subagent")
        el("subagentSheet.done").tap()
        XCTAssertTrue(waitFor(5) { !self.el("taskSheet").exists }, "Done closes the sheet")
        XCTAssertTrue(box.exists, "the box again")
        shot("zkc-23-tasks-closed")
    }

    var chips: XCUIElementQuery { app.descendants(matching: .any).matching(NSPredicate(format: "identifier BEGINSWITH 'composer.file.'")) }

    /// "+" offers Photo Library and Choose Files; a file picked (the pick stubbed: YAHUI_UITEST_PICK) is a chip in the
    /// box, which × removes; picked again and sent with a message, the chip goes with it and the message arrives.
    func testAttachments() {
        openChat()
        let add = wait(el("composer.add"), 10, "the box's +")
        add.tap()
        wait(app.buttons["Choose Files"], 5, "Choose Files")
        XCTAssertTrue(app.buttons["Photo Library"].exists, "Photo Library")
        shot("zkc-30-plus-menu")
        app.buttons["Choose Files"].tap()
        XCTAssertTrue(waitFor(5) { self.chips.count == 1 }, "a chip")
        XCTAssertTrue(chips.firstMatch.staticTexts["picked.png"].exists, "the file's name on its chip")
        XCTAssertTrue(waitFor(5) { self.sendButton.isEnabled }, "uploaded: a file alone can be sent")
        shot("zkc-31-chip")

        // × removes it.
        wait(app.buttons["Remove picked.png"], 5, "the chip's ×").tap()
        XCTAssertTrue(waitFor(5) { self.chips.count == 0 }, "removed")
        XCTAssertFalse(sendButton.isEnabled, "nothing to send")
        shot("zkc-32-chip-removed")

        // Picked again, sent with a message: at the tap the box is empty, the chip gone with it, the bubble the
        // conversation's last message; delivered, the message is in the transcript.
        add.tap()
        wait(app.buttons["Choose Files"], 5, "Choose Files").tap()
        XCTAssertTrue(waitFor(5) { self.chips.count == 1 }, "a chip again")
        field.tap()
        wait(keyboard, 10, "the keyboard")
        let prompt = "What colour is the picked image"
        field.typeText(prompt)
        XCTAssertTrue(waitFor(5) { self.sendButton.isEnabled }, "Send")
        shot("zkc-33-chip-and-text")
        sendButton.tap()
        XCTAssertTrue(waitFor(3) { self.chips.count == 0 }, "the chip goes with the message")
        XCTAssertTrue(waitFor(3) { self.value(self.field).isEmpty }, "the box empty at the tap: \(value(field))")
        XCTAssertTrue(waitFor(3) { self.bubbleLast(self.state()) }, "the bubble the last message: \(state()["tail"] ?? "")")
        shot("zkc-34-sent-with-file")
        XCTAssertTrue(waitFor(15) { self.recordedLast(self.state(), prompt) }, "the recorded message in the bubble's place: \(state()["tail"] ?? "")")
        shot("zkc-35-sent-with-file")
    }

    /// The `/` list over the box: "/" opens it with rows of a full touch target, more than fit scroll; the word typed
    /// filters it; a row puts its command in the box, which keeps the keyboard. A tap outside closes it for the word
    /// (the keyboard stays); the keyboard put away and back, it stays closed for that word, and opens again as the word
    /// changes. A command answered in the terminal is warned about above the message.
    func testCommandList() {
        openChat()
        field.tap()
        wait(keyboard, 10, "the keyboard")
        field.typeText("/")
        let list = wait(el("composer.commands"), 5, "the / list")
        let compact = wait(el("composer.command./compact"), 5, "the first row")
        shot("zkc-40-command-list")
        XCTAssertGreaterThanOrEqual(compact.frame.height, 44, "a full touch target: \(compact.frame)")
        XCTAssertLessThanOrEqual(list.frame.maxY, field.frame.minY, "above the box: \(list.frame) field \(field.frame)")
        XCTAssertGreaterThan(list.frame.minY, 0, "on screen: \(list.frame)")
        let last = el("composer.command./tidy-imports")
        XCTAssertFalse(last.exists && last.isHittable, "more rows than fit")
        list.swipeUp()
        XCTAssertTrue(waitFor(5) { last.exists && last.isHittable }, "the list scrolls to its last row")
        shot("zkc-41-command-list-scrolled")

        // The word filters it.
        field.typeText("co")
        XCTAssertTrue(waitFor(5) { self.el("composer.command./context").exists && !self.el("composer.command./model").exists }, "filtered")
        XCTAssertTrue(el("composer.command./compact").exists, "both that start with it")
        shot("zkc-42-command-list-filtered")

        // A row: its command in the box, the keyboard stays, the list closed.
        el("composer.command./context").tap()
        XCTAssertTrue(waitFor(5) { self.value(self.field) == "/context" }, "the command in the box: \(value(field))")
        XCTAssertTrue(waitFor(5) { !list.exists }, "closed once chosen")
        XCTAssertTrue(keyboard.exists, "the keyboard stays")
        shot("zkc-43-command-chosen")

        // A tap outside closes it for the word; the keyboard stays.
        field.typeText(String(repeating: XCUIKeyboardKey.delete.rawValue, count: 8) + "/m")
        wait(el("composer.commands"), 5, "the list for /m")
        transcriptPoint(0.5, 0.3).tap()
        XCTAssertTrue(waitFor(5) { !self.el("composer.commands").exists }, "a tap outside closes it")
        XCTAssertTrue(keyboard.exists, "the tap only closes the list")
        XCTAssertEqual(value(field), "/m")
        shot("zkc-44-command-list-dismissed")

        // A letter more opens it again. A command the agent answers in its terminal: said above the message, with
        // Open terminal.
        field.typeText("o")
        wait(el("composer.command./model"), 5, "open again for /mo: the /model row").tap()
        XCTAssertTrue(waitFor(5) { self.value(self.field) == "/model" }, "the command in the box: \(value(field))")
        let warning = wait(el("composer.warning"), 5, "the command's warning")
        XCTAssertTrue(warning.staticTexts["/model opens a picker in Claude's terminal"].exists, "its words: \(warning.debugDescription)")
        XCTAssertTrue(el("composer.warning.open-terminal").exists, "Open terminal")
        XCTAssertLessThan(warning.frame.minY, field.frame.minY, "above the message")
        XCTAssertFalse(el("composer.commands").exists, "the list closed for the command chosen")
        shot("zkc-45-command-warning")

        // The keyboard away and back: still closed for /model; a letter typed (wherever the caret is) opens it
        // again, saying that no command matches.
        transcriptPoint(0.5, 0.3).tap()
        XCTAssertTrue(waitFor(5) { !self.keyboard.exists }, "the keyboard away: \(state())")
        field.coordinate(withNormalizedOffset: CGVector(dx: 0.9, dy: 0.5)).tap()
        wait(keyboard, 10, "the keyboard again")
        RunLoop.current.run(until: Date().addingTimeInterval(0.5))
        XCTAssertFalse(el("composer.commands").exists, "still closed for /model")
        shot("zkc-46-keyboard-back")
        field.typeText("s")
        let note = wait(el("composer.commands.note"), 5, "the list again, with its note")
        XCTAssertTrue(note.label.hasPrefix("No commands match"), note.label)
        // Its frame is its words' (a line of the subheadline is about 20 pt).
        XCTAssertLessThan(note.frame.height, 30, "the note on one line: \(note.frame)")
        shot("zkc-47-command-list-none-match")

        // The top bar keeps its taps while the list is open: one tap on Back goes back.
        el("pane.back").tap()
        XCTAssertTrue(el("home.row.kingfish").waitForExistence(timeout: 5), "one tap on Back went back")
        shot("zkc-48-back-from-the-list")
    }

    /// A send by the conversation's rule, in light and dark (YAHUI_UITEST_DEMO_ANSWER: the agent works once the
    /// prompt is delivered and answers 3 s later): at the tap the box is empty and the bubble is the last message,
    /// the working line under it; the answer ends the turn. A refused send (the demo refuses a prompt with "refuse"
    /// in it) is withdrawn and its text goes back into the empty box, with its reason.
    func testSendTheBubbleAndTheAnswer() {
        for dark in [false, true] {
            let theme = dark ? "dark" : "light"
            openChat(dark: dark, demo: ["ANSWER"])
            field.tap()
            wait(keyboard, 10, "the keyboard")
            let prompt = "Rebuild the index again"
            field.typeText(prompt)
            XCTAssertTrue(waitFor(3) { self.sendButton.isEnabled }, "Send")
            sendButton.tap()
            XCTAssertTrue(waitFor(3) { self.value(self.field).isEmpty }, "the box empty at the tap: \(value(field))")
            // No line before the agent works (the demo delivers and works together, after a while).
            XCTAssertTrue(waitFor(3) { self.bubbleLast(self.state()) && self.lastRow(self.state()) != "working" },
                          "the bubble the last row, no line under it: \(state()["tail"] ?? "")")
            XCTAssertTrue(field.isEnabled, "the box takes text")
            shot("zkc-50-sent-\(theme)")

            // Delivered (the demo shows the record then): the recorded message in the bubble's place, the working
            // line under it until the answer.
            XCTAssertTrue(waitFor(10) { self.recordedLast(self.state(), prompt) && self.state()["tail"]?.hasSuffix(",working") == true },
                          "the recorded message in the bubble's place, the working line under it: \(state()["tail"] ?? "")")
            shot("zkc-50b-recorded-\(theme)")

            // The answer: the latest message, the working line gone.
            let answer = oneWord("Done. The sealed segments were kept, so the build read only the new ones.")
            XCTAssertTrue(waitFor(20) { self.state()["lastItem"] == answer }, "the answer: \(state()["lastItem"] ?? "")")
            XCTAssertTrue(waitFor(5) { !(self.state()["tail"] ?? "").contains("working") }, "the turn ended: \(state()["tail"] ?? "")")
            XCTAssertTrue(waitFor(5) { self.atEnd(self.state()) }, "the transcript at the answer")
            shot("zkc-51-answered-\(theme)")

            // Refused: no bubble; the text back in the box with the reason, and Dismiss.
            let refused = "Please refuse this one"
            field.typeText(refused)
            XCTAssertTrue(waitFor(3) { self.sendButton.isEnabled }, "Send")
            sendButton.tap()
            // The demo refuses it for a draft in the agent's input box: the line says so in the reason's words, and
            // offers the terminal, where the draft is.
            let status = wait(el("composer.status"), 10, "the refusal")
            XCTAssertTrue(status.staticTexts["Not sent · Claude's input box in the terminal has text you haven't sent"].exists,
                          "the head and the reason: \(status.debugDescription)")
            XCTAssertTrue(el("composer.act.open-terminal").exists, "Open terminal")
            XCTAssertEqual(value(field), refused, "the text back in the box")
            XCTAssertFalse(bubbleLast(state()), "the bubble withdrawn: \(state()["tail"] ?? "")")
            XCTAssertEqual(state()["lastItem"], answer, "nothing new in the conversation")
            XCTAssertTrue(el("composer.act.dismiss-receipt").exists, "Dismiss")
            shot("zkc-52-refused-\(theme)")
            el("composer.act.dismiss-receipt").tap()
            XCTAssertTrue(waitFor(5) { !self.el("composer.status").exists }, "dismissed")
            app.terminate()
        }
    }

    /// The tasks sheet's actions, in light and dark: a finished row's ↑ closes the sheet and brings the call that
    /// launched its task into view (the demo's benchmark, launched by the Read call `lt1`); ✕ dismisses a finished
    /// row; Dismiss Completed (under Finished) takes the other finished ones and leaves the running sub-agent.
    func testTaskSheetActions() {
        for dark in [false, true] {
            let theme = dark ? "dark" : "light"
            openChat(dark: dark)
            let tasks = wait(el("composer.tasks"), 10, "the tasks button")
            func openSheet() {
                tasks.tap()
                wait(el("taskSheet"), 5, "the tasks sheet")
                wait(el("taskSheet.finished"), 5, "Finished").tap()
                XCTAssertTrue(waitFor(5) { self.value(self.el("taskSheet.finished")) == "expanded" }, "Finished open")
            }
            let dismissFinished = el("taskSheet.dismissFinished")
            // Dismiss Completed sits under Finished: with Finished open the list is taller than the sheet at rest,
            // and a swipe up the list brings it into view (the sheet rises to its full height), as it does Load more.
            func revealDismissFinished() {
                let list = el("taskSheet").collectionViews.firstMatch
                for _ in 0..<3 where !(dismissFinished.exists && dismissFinished.isHittable) {
                    list.swipeUp()
                    RunLoop.current.run(until: Date().addingTimeInterval(0.6))
                }
                if !(dismissFinished.exists && dismissFinished.isHittable) { shot("fail-dismissFinished") }
                XCTAssertTrue(dismissFinished.exists && dismissFinished.isHittable, "Dismiss under Finished, in view after a swipe: \(list.frame)")
            }
            openSheet()
            wait(el("taskSheet.row.task-bench"), 5, "the benchmark's row")
            XCTAssertTrue(el("taskSheet.jump.task-bench").exists, "↑ on the row whose call is loaded")
            XCTAssertFalse(el("taskSheet.jump.task-lint").exists, "no ↑ without a launching call")
            XCTAssertTrue(el("taskSheet.dismiss.task-bench").exists && el("taskSheet.dismiss.task-lint").exists, "✕ on the finished rows")
            XCTAssertFalse(el("taskSheet.dismiss.task-review").exists, "no ✕ on the running one")
            revealDismissFinished()
            XCTAssertEqual(dismissFinished.label, "Dismiss Completed")
            XCTAssertGreaterThanOrEqual(el("taskSheet.dismiss.task-bench").frame.height, 44, "a finger-sized ✕")
            shot("zkc-24-task-actions-\(theme)")

            // ↑: the sheet closes; the call is brought into view above the box.
            el("taskSheet.jump.task-bench").tap()
            XCTAssertTrue(waitFor(5) { !self.el("taskSheet").exists }, "the sheet closed")
            XCTAssertTrue(waitFor(5) {
                let s = self.state()
                let top = Double((s["jumped"] ?? "").split(separator: "@").last ?? "") ?? .nan
                let vh = Double(s["vh"] ?? "") ?? 0, below = Double(s["insetBottom"] ?? "") ?? 0
                return s["jumped"]?.hasPrefix("lt1@") == true && top >= 0 && top < vh - below - 20 && s["follow"] == "0"
            }, "the launching call in view: \(state()["jumped"] ?? "") vh \(state()["vh"] ?? "") inset \(state()["insetBottom"] ?? "")")
            shot("zkc-25-task-jumped-\(theme)")

            // ✕: that row only.
            openSheet()
            wait(el("taskSheet.dismiss.task-bench"), 5, "the benchmark's ✕").tap()
            XCTAssertTrue(waitFor(5) { !self.el("taskSheet.row.task-bench").exists }, "the benchmark dismissed")
            XCTAssertTrue(el("taskSheet.row.task-lint").exists, "the other finished row stays")
            shot("zkc-26-task-dismissed-\(theme)")

            // Dismiss Completed: the finished rows go, the running one stays.
            revealDismissFinished()
            dismissFinished.tap()
            XCTAssertTrue(waitFor(5) { !self.el("taskSheet.row.task-lint").exists && !self.el("taskSheet.finished").exists }, "the finished rows dismissed")
            XCTAssertFalse(dismissFinished.exists, "nothing left to dismiss")
            XCTAssertTrue(el("taskSheet.row.task-review").exists, "the running sub-agent stays")
            shot("zkc-27-completed-dismissed-\(theme)")
            el("taskSheet.close").tap()
            XCTAssertTrue(waitFor(5) { !self.el("taskSheet").exists }, "closed")
            app.terminate()
        }
    }

    /// The tasks button only while a task runs: with every task finished (YAHUI_UITEST_DEMO_TASKS_DONE) the row has
    /// no button and no "0", its other controls in their places; with the sub-agent running it is there with 1.
    func testTasksButtonOnlyWhileATaskRuns() {
        openChat(demo: ["TASKS_DONE"])
        let tasks = el("composer.tasks")
        XCTAssertTrue(el("composer.ring").exists && sendButton.exists, "the ring and Send")
        XCTAssertFalse(waitFor(3) { tasks.exists }, "every task finished: no tasks button: \(tasks.debugDescription)")
        XCTAssertLessThan(el("composer.ring").frame.maxX, sendButton.frame.minX, "the ring beside Send")
        shot("zkc-30-no-task-runs")
        app.terminate()

        openChat()
        wait(tasks, 10, "the tasks button while the sub-agent runs")
        XCTAssertTrue(tasks.label.contains("1"), "one task runs: \(tasks.label)")
        shot("zkc-31-a-task-runs")
    }

    /// A capsule too narrow for the model's name and the effort (YAHUI_UITEST_DEMO_FAMILY: "Claude Opus 5.5") drops
    /// the family's name first, then the effort (`ComposerBox.Capsule.forms`); VoiceOver still says them whole.
    /// Pictures: without the tasks button (room for "Opus 5.5  Medium") and with it ("Opus 5.5").
    func testTheCapsuleGivesUpTheBroadWordFirst() {
        for (demo, tag) in [(["FAMILY", "TASKS_DONE"], "wider"), (["FAMILY"], "narrower")] {
            openChat(demo: demo)
            let models = el("composer.models")
            XCTAssertTrue(waitFor(10) { models.label.contains("Claude Opus 5.5") && models.label.contains("Medium") },
                          "said whole: \(models.label)")
            sleep(1)
            shot("zkc-32-capsule-\(tag)")
            app.terminate()
        }
    }
}
