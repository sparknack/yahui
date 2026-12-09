import XCTest

// The iPad (regular width): the Mac's shell views from
// ShellUI with touch sizes: the sidebar (projects, machines, agents), the tab
// strip capsule, the split pane plates with headers and resizable gaps, the
// inspector, Settings; both orientations. Same stack as the iPhone flows
// (run on an iPad simulator). Screenshots pad-1…pad-6.

final class PadFlowTests: XCTestCase {
    let env = ProcessInfo.processInfo.environment
    var app: XCUIApplication!

    override func setUpWithError() throws {
        try XCTSkipIf(UIDevice.current.userInterfaceIdiom != .pad, "iPad only")
        continueAfterFailure = false
        app = XCUIApplication()
        XCUIDevice.shared.orientation = .landscapeLeft
    }

    func el(_ id: String) -> XCUIElement { app.descendants(matching: .any).matching(identifier: id).firstMatch }
    func text(_ label: String) -> XCUIElement {
        app.descendants(matching: .any).matching(NSPredicate(format: "label == %@", label)).firstMatch
    }

    func shot(_ name: String) {
        guard let dir = env["YAHUI_SHOTS"] else { return }
        try? XCUIScreen.main.screenshot().pngRepresentation.write(to: URL(fileURLWithPath: dir).appendingPathComponent(name + ".png"))
    }

    func waitFor(_ t: TimeInterval = 15, _ cond: () -> Bool) -> Bool {
        let end = Date().addingTimeInterval(t)
        while Date() < end { if cond() { return true }; RunLoop.current.run(until: Date().addingTimeInterval(0.25)) }
        return cond()
    }

    /// The sidebar's chat-agents workspace, selected; its rich tab (Claude | shell) shown.
    func openRich() {
        let row = text("chat-agents")
        XCTAssertTrue(row.waitForExistence(timeout: 40), "the workspace in the sidebar")
        row.tap()
        let rich = text("rich")
        XCTAssertTrue(rich.waitForExistence(timeout: 15), "the tab strip with the workspace's tabs")
        rich.tap()
    }

    // 1. Pair from the empty window, then the sidebar, the tab strip and the
    // rich tab's two plates (a chat plate and a terminal plate), in landscape
    // and in portrait.
    func test1PairSidebarPlatesBothOrientations() throws {
        app.launchArguments = ["-YahuiReset"]
        app.launch()
        let open = app.buttons["Open Invite…"]
        XCTAssertTrue(open.waitForExistence(timeout: 20), "the not-paired window offers the invite")
        open.tap()
        let invite = try String(contentsOfFile: try XCTUnwrap(env["YAHUI_INVITE"]), encoding: .utf8)
        let field = el("pair.field")
        // The window may still be settling after the launch: tap again once.
        if !field.waitForExistence(timeout: 8), open.exists { open.tap() }
        shot("pad-0-pairing")
        XCTAssertTrue(field.waitForExistence(timeout: 10), "the pairing form")
        UIPasteboard.general.string = invite
        if el("pair.paste").exists { el("pair.paste").tap() }
        if !((field.value as? String ?? "").contains("gateway_id")) { field.tap(); field.typeText(invite) }
        el("pair.submit").tap()
        openRich()
        XCTAssertTrue(text("long").exists && text("empty").exists, "every tab in the capsule")
        let web = app.webViews.firstMatch
        XCTAssertTrue(web.waitForExistence(timeout: 30), "the Claude pane's chat plate")
        let term = el("terminal.surface")
        XCTAssertTrue(term.waitForExistence(timeout: 30), "the shell pane's terminal plate beside it")
        XCTAssertLessThan(web.frame.maxX, term.frame.minX + 2, "two plates side by side (the tab's split)")
        XCTAssertTrue(waitFor(20) { web.staticTexts.count > 3 }, "the chat's history")
        sleep(1)
        shot("pad-1-landscape")
        XCUIDevice.shared.orientation = .portrait
        sleep(3)
        XCTAssertTrue(web.exists && term.exists, "both plates after rotating")
        XCTAssertGreaterThan(app.windows.firstMatch.frame.height, app.windows.firstMatch.frame.width, "portrait")
        shot("pad-2-portrait")
        XCUIDevice.shared.orientation = .landscapeLeft
    }

    // 2. The plates: typing reaches the shell plate's terminal; dragging the
    // gap between the plates resizes them (layout.set_ratio through the
    // source); the header's controls are there with touch targets.
    func test2TerminalPlateAndGap() throws {
        app.launch()
        openRich()
        let term = el("terminal.surface")
        XCTAssertTrue(term.waitForExistence(timeout: 30), "the shell plate's terminal")
        term.tap()
        let n = Int(Date().timeIntervalSince1970) % 100000
        app.typeText("echo ipad-\(n)\n")
        XCTAssertTrue(waitFor(15) { (term.value as? String ?? "").components(separatedBy: "ipad-\(n)").count >= 3 }, "typed into the plate's terminal")
        // The gap: between the chat plate's right edge and the terminal plate's left.
        let web = app.webViews.firstMatch
        XCTAssertTrue(web.waitForExistence(timeout: 20))
        let before = term.frame.width
        let win = app.windows.firstMatch
        let x = (web.frame.maxX + term.frame.minX) / 2 - 2
        let y = term.frame.midY
        let start = win.coordinate(withNormalizedOffset: .zero).withOffset(CGVector(dx: x, dy: y))
        start.press(forDuration: 0.3, thenDragTo: start.withOffset(CGVector(dx: -160, dy: 0)))
        XCTAssertTrue(waitFor(15) { term.frame.width > before + 60 }, "the terminal plate grew after the gap drag: \(before) → \(term.frame.width)")
        shot("pad-3-gap-dragged")
        // Back to about half and half (double-tap the gap).
        let x2 = (web.frame.maxX + term.frame.minX) / 2 - 2
        win.coordinate(withNormalizedOffset: .zero).withOffset(CGVector(dx: x2, dy: y)).doubleTap()
        XCTAssertTrue(app.buttons["Split Right"].exists || app.buttons.matching(NSPredicate(format: "label BEGINSWITH 'Split'")).count > 0,
                      "the plate header's controls")
        let close = app.buttons.matching(NSPredicate(format: "label BEGINSWITH 'Close Pane'")).firstMatch
        if close.exists { XCTAssertGreaterThanOrEqual(close.frame.width, 34, "a touch-sized header control") }
    }

    /// The header control `label` of the plate over `frame` (each plate has its own).
    func control(_ label: String, over frame: CGRect) -> XCUIElement? {
        app.buttons.matching(NSPredicate(format: "label == %@", label)).allElementsBoundByIndex
            .first { $0.frame.midX > frame.minX && $0.frame.midX < frame.maxX }
    }

    // 4. Maximize in two layers (as on the Mac): the shell plate
    // (terminal) maximizes through Herdr's zoom and fills the plate area; the
    // chat plate maximizes in this window; Restore brings both plates back.
    func test4MaximizeTerminalAndChat() throws {
        app.launch()
        openRich()
        let web = app.webViews.firstMatch
        let term = el("terminal.surface")
        XCTAssertTrue(web.waitForExistence(timeout: 30) && term.waitForExistence(timeout: 30), "the two plates")
        let width = term.frame.width
        let max = try XCTUnwrap(control("Maximize Pane", over: term.frame), "the shell plate's Maximize")
        app.windows.firstMatch.coordinate(withNormalizedOffset: .zero)
            .withOffset(CGVector(dx: term.frame.minX + 60, dy: term.frame.minY - 20)).tap()
        sleep(1)
        max.tap()
        XCTAssertTrue(waitFor(15) { term.exists && term.frame.width > width * 1.6 && !web.exists }, "the terminal plate alone, over the plate area: \(width) → \(term.frame.width)")
        shot("pad-7-terminal-zoomed")
        let restore = try XCTUnwrap(control("Restore Pane", over: term.frame), "Restore on the zoomed plate")
        restore.tap()
        XCTAssertTrue(waitFor(15) { web.exists && term.exists && abs(term.frame.width - width) < 20 }, "both plates again")
        let chatMax = try XCTUnwrap(control("Maximize Pane", over: web.frame), "the chat plate's Maximize")
        let chatWidth = web.frame.width
        // An unfocused plate shows its controls on hover or once focused: a tap on its header first.
        app.windows.firstMatch.coordinate(withNormalizedOffset: .zero)
            .withOffset(CGVector(dx: web.frame.minX + 60, dy: web.frame.minY - 20)).tap()
        sleep(1)
        chatMax.tap()
        let alone = waitFor(10) { web.exists && web.frame.width > chatWidth * 1.6 && !(term.exists && term.isHittable) }
        shot("pad-8-chat-maximized")
        XCTAssertTrue(alone, "the chat plate alone (this window): \(chatWidth) → \(web.frame.width), terminal \(term.exists ? "\(term.frame)" : "gone")")
        let chatRestore = try XCTUnwrap(control("Restore Pane", over: web.frame), "Restore on the chat plate")
        chatRestore.tap()
        XCTAssertTrue(waitFor(10) { web.exists && term.exists }, "both plates again")
    }

    // 3. The inspector and Settings, and another tab.
    func test3InspectorSettingsTabs() throws {
        app.launch()
        openRich()
        let inspector = app.buttons["Show Inspector"]
        XCTAssertTrue(inspector.waitForExistence(timeout: 10), "the inspector button after the capsule")
        XCTAssertGreaterThanOrEqual(inspector.frame.width, 43, "a 44 pt round button")
        inspector.tap()
        sleep(2)
        shot("pad-4-inspector")
        XCTAssertTrue(app.buttons["Hide Inspector"].waitForExistence(timeout: 5), "the inspector is shown (its button says Hide)")
        XCTAssertTrue(app.staticTexts.matching(NSPredicate(format: "label BEGINSWITH 'Info'")).firstMatch.exists
                      || app.descendants(matching: .any).matching(NSPredicate(format: "label CONTAINS 'chat-work' OR label CONTAINS 'Directory'")).firstMatch.exists,
                      "the inspector's Info")
        app.buttons["Hide Inspector"].tap()
        text("long").tap()
        XCTAssertTrue(waitFor(20) { app.webViews.count >= 1 }, "the long tab's chat")
        let settings = app.buttons["Settings…"]
        XCTAssertTrue(settings.waitForExistence(timeout: 5), "Settings in the sidebar's footer")
        settings.tap()
        XCTAssertTrue(text("Appearance").waitForExistence(timeout: 5) && text("Shortcuts").exists, "the Settings pages")
        // Appearance (the first page) › Chat: Show items Yahui can't display, off by default.
        let showItems = app.switches.matching(NSPredicate(format: "label BEGINSWITH %@", "Show items Yahui can't display")).firstMatch
        // The Chat section is below the Sidebar section's rows: the page scrolled to it (rows off the screen are not made).
        var swipes = 0
        while !showItems.waitForExistence(timeout: 2) && swipes < 4 { app.switches.firstMatch.swipeUp(); swipes += 1 }
        XCTAssertTrue(showItems.waitForExistence(timeout: 5), "Appearance › Chat › Show items Yahui can't display")
        XCTAssertEqual(showItems.value as? String, "0", "off by default")
        let showHooks = app.switches.matching(NSPredicate(format: "label BEGINSWITH %@", "Show hook events")).firstMatch
        XCTAssertTrue(showHooks.waitForExistence(timeout: 5), "Appearance › Chat › Show hook events")
        XCTAssertEqual(showHooks.value as? String, "0", "hook events hidden by default")
        text("Terminal").tap()
        sleep(1)
        shot("pad-5-settings")
        el("settings.done").tap()
        XCTAssertTrue(waitFor(5) { !text("Shortcuts").exists }, "Settings closed")
        XCUIDevice.shared.orientation = .portrait
        sleep(2)
        shot("pad-6-portrait-long")
        XCUIDevice.shared.orientation = .landscapeLeft
    }

    // 6. The keyboard hand-off (KeyboardHandoff): the agent pane switched to its terminal, typed into;
    // Show Chat: the keystrokes that follow go to the chat's composer, no tap in between.
    func test6KeyboardHandOff() throws {
        app.launch()
        openRich()
        let web = app.webViews.firstMatch
        XCTAssertTrue(web.waitForExistence(timeout: 30), "the Claude pane's chat plate")
        let plate = web.frame
        app.windows.firstMatch.coordinate(withNormalizedOffset: .zero)
            .withOffset(CGVector(dx: plate.minX + 60, dy: plate.minY - 20)).tap()
        sleep(1)
        try XCTUnwrap(control("Show Terminal", over: plate), "the chat plate's Show Terminal").tap()
        let terms = app.descendants(matching: .any).matching(identifier: "terminal.surface")
        let agentTerm = { terms.allElementsBoundByIndex.first { $0.frame.midX > plate.minX && $0.frame.midX < plate.maxX } }
        XCTAssertTrue(waitFor(20) { agentTerm() != nil }, "the agent's terminal in its plate")
        let term = try XCTUnwrap(agentTerm())
        term.tap()
        sleep(1)
        app.typeText(" ")
        shot("pad-9-agent-terminal")
        try XCTUnwrap(control("Show Chat", over: plate), "the plate's Show Chat").tap()
        XCTAssertTrue(waitFor(15) { web.exists && web.frame.midX > plate.minX && web.frame.midX < plate.maxX }, "the chat again")
        sleep(1)
        let n = "padhand\(Int(Date().timeIntervalSince1970) % 10000)"
        app.typeText(n)
        let composer = web.textViews.firstMatch
        XCTAssertTrue(waitFor(5) { (composer.value as? String ?? "").contains(n) },
                      "typed straight into the composer after Show Chat: \(composer.value as? String ?? "nil")")
        shot("pad-10-handoff-composer")
        app.typeText(String(repeating: XCUIKeyboardKey.delete.rawValue, count: n.count))
    }

    // 5. The file panel (the Mac's shell): Files (the tree, a file in the viewer) and Changes (the
    // list, a file's diff in the viewer) in the right sidebar.
    func test5FilesAndChangesPanel() throws {
        app.launch()
        openRich()
        let show = app.buttons["Show Inspector"]
        if show.waitForExistence(timeout: 10) { show.tap() }
        let changes = app.buttons.matching(NSPredicate(format: "label BEGINSWITH 'Changes'")).firstMatch
        XCTAssertTrue(changes.waitForExistence(timeout: 10), "the right sidebar's Changes tab")
        app.buttons["Files"].firstMatch.tap()
        XCTAssertTrue(text("src").waitForExistence(timeout: 15), "the Files tab's tree")
        text("README.md").tap()
        let viewer = app.webViews.matching(NSPredicate(format: "label == 'File viewer'")).firstMatch
        XCTAssertTrue(viewer.waitForExistence(timeout: 15), "the viewer beside the panes")
        shot("pad-7-files-panel")
        changes.tap()
        XCTAssertTrue(text("lib.rs").waitForExistence(timeout: 15), "the Changes list")
        let t0 = Date()
        text("lib.rs").tap()
        XCTAssertTrue(waitFor(15) { viewer.staticTexts.allElementsBoundByIndex.contains { $0.label.contains("_000") } }, "lib.rs's diff")
        print("PADCHANGES diff after \(Int(Date().timeIntervalSince(t0) * 1000)) ms")
        shot("pad-8-changes-diff")
    }
}
