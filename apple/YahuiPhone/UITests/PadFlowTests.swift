import XCTest

// The iPad (regular width): the Mac's shell views from
// ShellUI with touch sizes, iPhone Home in the system sidebar, the tab
// strip capsule, the split pane plates with headers and resizable gaps, the
// inspector, Settings; both orientations. Same stack as the iPhone flows
// (run on an iPad simulator). Screenshots pad-*.
// The touch rules (tests 7–9h): Home as the sidebar, plate headers, gaps, focus
// and the keyboard, folding, moving panes, the tab capsule, the inspector.
// Frames of a gesture in progress come from the stack (YAHUI_CTL: shoot).

final class PadFlowTests: XCTestCase {
    let env = ProcessInfo.processInfo.environment
    var app: XCUIApplication!

    override func setUpWithError() throws {
        try XCTSkipIf(UIDevice.current.userInterfaceIdiom != .pad, "iPad only")
        continueAfterFailure = false
        app = XCUIApplication()
        XCUIDevice.shared.orientation = .landscapeLeft
        // The rich tab as the stack set it up: a check stopped by a failure leaves its panes behind.
        if let dir = env["YAHUI_CTL"] {
            // The app reads the same directory: `geometry` gives its views' frames (checkFeet).
            app.launchEnvironment["YAHUI_CTL"] = dir
            app.launchEnvironment["YAHUI_UITEST_FRAMES"] = "1"
            ctl("pad-reset.done", nil)
            ctl("pad-reset", "")
            _ = waitFor(20) { FileManager.default.fileExists(atPath: dir + "/pad-reset.done") }
            print("PADRESET \((try? String(contentsOfFile: dir + "/pad-reset.done", encoding: .utf8)) ?? "no answer")")
        }
    }

    /// Set by a test whose launch with -YahuiReset is not about the stack (test9e): the reset unpaired the app,
    /// and the tests after it find it paired again (StackPairing).
    var pairAfter = false

    override func tearDown() {
        if pairAfter { pairAgain(app) { fillScreen() } }
        super.tearDown()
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

    /// The sidebar's chat-agents workspace (Home's Machines list), selected; its rich tab (Claude | shell) shown.
    func openRich() {
        // The window keeps its size across launches (a narrowing check may have left it narrower): the
        // checks expect it to fill the screen.
        fillScreen()
        let machines = el("sidebar.tab.machines")
        if !machines.waitForExistence(timeout: 20), app.buttons["Show Sidebar"].exists { app.buttons["Show Sidebar"].tap() }
        XCTAssertTrue(machines.waitForExistence(timeout: 10), "Home's tab bar at the sidebar's foot")
        machines.tap()
        let row = el("home.row.chat-agents")
        XCTAssertTrue(row.waitForExistence(timeout: 40), "the workspace in the sidebar")
        row.tap()
        let rich = text("rich")
        XCTAssertTrue(rich.waitForExistence(timeout: 15), "the tab strip with the workspace's tabs")
        rich.tap()
        // The inspector's state outlives a launch (an earlier test may have left it open over the plates).
        if app.buttons["Hide Inspector"].waitForExistence(timeout: 2) { app.buttons["Hide Inspector"].tap(); sleep(1) }
        // So do the tab's open files (test5 opens two): closed, so the first web view is the chat plate's
        // page, not the file viewer.
        // A file tab's close button is not an element of its own (a tab's children are presentational): the
        // tab's label ends with it, and it sits at the tab's trailing end.
        let viewer = app.webViews.matching(NSPredicate(format: "label == 'File viewer'")).firstMatch
        let fileTab = viewer.buttons.matching(NSPredicate(format: "label CONTAINS ' Close '")).firstMatch
        if viewer.waitForExistence(timeout: 3) {
            for _ in 0..<6 where fileTab.exists {
                let f = fileTab.frame
                at(f.maxX - 15 - win.minX, f.midY - win.minY).tap()
                sleep(1)
            }
            XCTAssertTrue(waitFor(5) { !viewer.exists }, "the file viewer closed")
        }
        // A pane maximized in Yahui alone (a chat) outlives a launch too, and so does the Claude pane's
        // terminal view: Show Chat over a terminal that has it, else a double tap on the lone plate's header.
        let web = app.webViews.firstMatch, term = el("terminal.surface")
        for _ in 0..<3 {
            if waitFor(15, { web.exists && term.exists }) { break }
            var acted = false
            for f in app.descendants(matching: .any).matching(identifier: "terminal.surface").allElementsBoundByIndex.map({ $0.frame }) {
                focus(f)
                if let show = control("Show Chat", over: f) { show.tap(); _ = waitFor(10) { web.exists }; acted = true; break }
            }
            if !acted, let shown = [web, term].first(where: { $0.exists }) { header(shown.frame).doubleTap(); sleep(2) }
        }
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
        sleep(1)
        print("PADFRAMES landscape window=\(app.windows.firstMatch.frame) web=\(web.frame) term=\(term.frame)")
        shot("pad-1a-landscape-plates")
        checkFeet("landscape")
        // Beside the sidebar a left/right split whose sides get fewer than 44 columns is drawn top/bottom.
        XCTAssertTrue(web.frame.maxX < term.frame.minX + 2 || web.frame.maxY < term.frame.minY + 2,
                      "two plates, side by side or stacked: web \(web.frame) term \(term.frame)")
        sidebar(false)
        XCTAssertTrue(waitFor(5) { web.frame.maxX < term.frame.minX + 2 }, "side by side without the sidebar: web \(web.frame) term \(term.frame)")
        shot("pad-1b-landscape-no-sidebar")
        checkFeet("landscape-no-sidebar")
        sidebar(true)
        XCTAssertTrue(waitFor(20) { web.staticTexts.count > 3 }, "the chat's history")
        sleep(1)
        shot("pad-1-landscape")
        XCUIDevice.shared.orientation = .portrait
        sleep(3)
        shot("pad-2-portrait")
        frames("portrait")
        XCTAssertTrue(waitFor(10) { web.exists && term.exists }, "both plates after rotating")
        XCTAssertGreaterThan(app.windows.firstMatch.frame.height, app.windows.firstMatch.frame.width, "portrait")
        checkFeet("portrait")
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
        // A first tap on an unfocused terminal only focuses it; the second brings up the keyboard.
        term.tap()
        sleep(1)
        term.tap()
        let n = Int(Date().timeIntervalSince1970) % 100000
        app.typeText("echo ipad-\(n)\n")
        XCTAssertTrue(waitFor(15) { (term.value as? String ?? "").components(separatedBy: "ipad-\(n)").count >= 3 }, "typed into the plate's terminal")
        // The keyboard folds no plate: the chat is still there.
        let web = app.webViews.firstMatch
        XCTAssertTrue(web.waitForExistence(timeout: 20), "the chat plate with the keyboard up")
        app.buttons["hide keyboard"].tap()
        XCTAssertTrue(waitFor(5) { !self.keyboardUp }, "the keyboard down")
        // The gap: between the chat plate's right edge and the terminal plate's left (without the sidebar: side by side).
        sidebar(false)
        defer { sidebar(true) }
        let before = term.frame.width
        let win = app.windows.firstMatch
        let x = (web.frame.maxX + term.frame.minX) / 2 - 2
        let y = term.frame.midY
        let start = win.coordinate(withNormalizedOffset: .zero).withOffset(CGVector(dx: x, dy: y))
        // Not so far that the chat plate folds (under 44 columns).
        start.press(forDuration: 0.3, thenDragTo: start.withOffset(CGVector(dx: -100, dy: 0)))
        XCTAssertTrue(waitFor(15) { term.frame.width > before + 60 }, "the terminal plate grew after the gap drag: \(before) → \(term.frame.width)")
        shot("pad-3-gap-dragged")
        // Back to about half and half (double-tap the gap).
        let x2 = (web.frame.maxX + term.frame.minX) / 2 - 2
        win.coordinate(withNormalizedOffset: .zero).withOffset(CGVector(dx: x2, dy: y)).doubleTap()
        // The focused plate's header: the pane menu (•••) with a 44 pt hit area; no Close Pane in a header.
        let more = try XCTUnwrap(control("More", over: term.frame), "the focused plate's •••")
        XCTAssertGreaterThanOrEqual(more.frame.width, 43, "a 44 pt hit area")
        XCTAssertFalse(app.buttons.matching(NSPredicate(format: "label BEGINSWITH 'Close Pane'")).firstMatch.exists, "no ✕ in a header")
    }

    /// The header control `label` of the plate over `frame` (each plate has its own).
    func control(_ label: String, over frame: CGRect) -> XCUIElement? {
        let right = plateRight(frame)
        return app.buttons.matching(NSPredicate(format: "label == %@", label)).allElementsBoundByIndex
            .first { $0.frame.midX > frame.minX && $0.frame.midX < right && $0.frame.midY < frame.minY && $0.frame.midY > frame.minY - 60 }
    }

    /// The plate over `frame` is the focused one: its title is marked selected (only the focused plate's is).
    func focused(_ frame: CGRect) -> Bool {
        let right = plateRight(frame)
        return app.staticTexts.matching(NSPredicate(format: "selected == true")).allElementsBoundByIndex
            .contains { $0.frame.midX > frame.minX && $0.frame.midX < right && $0.frame.midY < frame.minY && $0.frame.midY > frame.minY - 60 }
    }

    /// The right edge of the plate whose content is `frame`: the next plate's content on its row, else the window's.
    func plateRight(_ frame: CGRect) -> CGFloat {
        let contents = (app.webViews.allElementsBoundByIndex + app.descendants(matching: .any).matching(identifier: "terminal.surface").allElementsBoundByIndex)
            .map { $0.frame }
        return contents.filter { $0.minX >= frame.maxX - 1 && $0.minY < frame.maxY && $0.maxY > frame.minY }.map(\.minX).min() ?? win.maxX
    }

    // 4. Maximize in two layers (as on the Mac): the shell plate
    // (terminal) maximizes through Herdr's zoom and fills the plate area; the
    // chat plate maximizes in this window; Restore brings both plates back.
    // By touch both are items of the focused plate's ••• menu.
    func test4MaximizeTerminalAndChat() throws {
        app.launch()
        openRich()
        let web = app.webViews.firstMatch
        let term = el("terminal.surface")
        XCTAssertTrue(web.waitForExistence(timeout: 30) && term.waitForExistence(timeout: 30), "the two plates")
        // Side by side or stacked: a plate alone has well over its area in the split.
        let area = { (f: CGRect) in f.width * f.height }
        let width = term.frame.width, termArea = area(term.frame)
        try paneMenu(over: term.frame, pick: "Maximize Pane")
        XCTAssertTrue(waitFor(15) { term.exists && area(term.frame) > termArea * 1.6 && !web.exists }, "the terminal plate alone, over the plate area: \(width) → \(term.frame.width)")
        shot("pad-7-terminal-zoomed")
        try paneMenu(over: term.frame, pick: "Restore Pane")
        XCTAssertTrue(waitFor(15) { web.exists && term.exists && abs(term.frame.width - width) < 20 }, "both plates again")
        let chatWidth = web.frame.width, chatArea = area(web.frame)
        try paneMenu(over: web.frame, pick: "Maximize Pane")
        let alone = waitFor(10) { web.exists && area(web.frame) > chatArea * 1.6 && !(term.exists && term.isHittable) }
        shot("pad-8-chat-maximized")
        XCTAssertTrue(alone, "the chat plate alone (this window): \(chatWidth) → \(web.frame.width), terminal \(term.exists ? "\(term.frame)" : "gone")")
        try paneMenu(over: web.frame, pick: "Restore Pane")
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
        let settings = el("sidebar.settings")
        XCTAssertTrue(settings.waitForExistence(timeout: 5), "Settings at the end of the sidebar's tab bar")
        settings.tap()
        // The iPhone's pages in a sidebar list; nothing of the Mac's hub or machine setup.
        XCTAssertTrue(el("settings.machines").waitForExistence(timeout: 5) && el("settings.appearance").exists, "the Settings pages")
        for mac in ["Devices", "Remote Access", "Hub", "Shortcuts", "Connection"] {
            XCTAssertFalse(text(mac).exists, "no \(mac) page on iPad")
        }
        el("settings.appearance").tap()
        // Appearance › Sidebar: Row density, Standard by default.
        let density = el("settings.rowDensity")
        XCTAssertTrue(density.waitForExistence(timeout: 5), "Appearance › Sidebar › Row Density")
        XCTAssertTrue(density.buttons["Standard"].isSelected, "Standard by default")
        // Appearance › Chat: Show items Yahui can't display, off by default.
        let showItems = app.switches.matching(NSPredicate(format: "label BEGINSWITH %@", "Show items Yahui can't display")).firstMatch
        // The Chat section is below the Sidebar section's rows: the page scrolled to it (rows off the screen are not made).
        var swipes = 0
        while !showItems.waitForExistence(timeout: 2) && swipes < 4 { app.switches.firstMatch.swipeUp(); swipes += 1 }
        XCTAssertTrue(showItems.waitForExistence(timeout: 5), "Appearance › Chat › Show items Yahui can't display")
        XCTAssertEqual(showItems.value as? String, "0", "off by default")
        let showHooks = app.switches.matching(NSPredicate(format: "label BEGINSWITH %@", "Show hook events")).firstMatch
        XCTAssertTrue(showHooks.waitForExistence(timeout: 5), "Appearance › Chat › Show hook events")
        XCTAssertEqual(showHooks.value as? String, "0", "hook events hidden by default")
        el("settings.terminal").tap()
        XCTAssertTrue(el("settings.terminalFontSize").waitForExistence(timeout: 5), "Terminal › Font Size")
        shot("pad-5-settings")
        el("settings.done").tap()
        XCTAssertTrue(waitFor(5) { !el("settings.machines").exists }, "Settings closed")
        XCUIDevice.shared.orientation = .portrait
        sleep(2)
        shot("pad-6-portrait-long")
        XCUIDevice.shared.orientation = .landscapeLeft
    }

    // 6. The keyboard hand-off (KeyboardHandoff): the agent pane switched to its terminal, typed into;
    // Show Chat: the keystrokes that follow go to the chat plate's message box (native, under the page),
    // no tap in between.
    func test6KeyboardHandOff() throws {
        app.launch()
        openRich()
        let web = app.webViews.firstMatch
        XCTAssertTrue(web.waitForExistence(timeout: 30), "the Claude pane's chat plate")
        let plate = web.frame
        app.windows.firstMatch.coordinate(withNormalizedOffset: .zero)
            .withOffset(CGVector(dx: plate.minX + 60, dy: plate.minY - 20)).tap()
        sleep(1)
        shot("pad-9a-chat-focused")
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
        // The plate's box: the one under this plate's page.
        let box = app.descendants(matching: .any).matching(identifier: "composer.box").allElementsBoundByIndex
            .first { $0.frame.midX > plate.minX && $0.frame.midX < plate.maxX && abs($0.frame.minY - web.frame.maxY) < 80 }
        let composer = try XCTUnwrap(box, "the chat plate's message box under its page: \(web.frame)")
            .descendants(matching: .any).matching(identifier: "composer.field").firstMatch
        XCTAssertEqual(web.textViews.count, 0, "no composer in the page")
        XCTAssertTrue(waitFor(5) { (composer.value as? String ?? "").contains(n) },
                      "typed straight into the plate's message box after Show Chat: \(composer.value as? String ?? "nil")")
        XCTAssertTrue(hasFocus(composer), "the box holds the keyboard")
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
        let viewer = app.webViews.matching(NSPredicate(format: "label == 'File viewer'")).firstMatch
        // A slide-over (where two plates do not fit beside a column) closes as the file opens
        // (WindowState.fileOpened): the file is in view, then the panel is shown again. A column stays.
        let slideOver = el("inspector.slideOver")
        let over = slideOver.exists
        text("README.md").tap()
        XCTAssertTrue(viewer.waitForExistence(timeout: 15), "the viewer beside the panes")
        if over {
            XCTAssertTrue(waitFor(5) { !slideOver.exists }, "the slide-over closed as the file opened")
            XCTAssertTrue(show.waitForExistence(timeout: 5), "Show Inspector after the slide-over closed")
            show.tap()
            XCTAssertTrue(changes.waitForExistence(timeout: 10), "the inspector shown again")
        } else {
            XCTAssertTrue(changes.exists, "the column stays as the file opens")
        }
        shot("pad-7-files-panel")
        changes.tap()
        XCTAssertTrue(text("lib.rs").waitForExistence(timeout: 15), "the Changes list")
        let t0 = Date()
        text("lib.rs").tap()
        XCTAssertTrue(waitFor(15) { viewer.staticTexts.allElementsBoundByIndex.contains { $0.label.contains("_000") } }, "lib.rs's diff")
        print("PADCHANGES diff after \(Int(Date().timeIntervalSince(t0) * 1000)) ms")
        shot("pad-8-changes-diff")
    }

    // MARK: - Touch: helpers

    var win: CGRect { app.windows.firstMatch.frame }
    func at(_ x: CGFloat, _ y: CGFloat) -> XCUICoordinate {
        app.windows.firstMatch.coordinate(withNormalizedOffset: .zero).withOffset(CGVector(dx: x, dy: y))
    }
    /// The header of the plate whose content is `frame`: a point on its title side.
    func header(_ frame: CGRect, x: CGFloat = 70) -> XCUICoordinate { at(frame.minX + x, frame.minY - 22) }
    func focus(_ frame: CGRect) { header(frame).tap(); sleep(1) }
    /// The plate's ••• menu (the plate focused first), then the item `pick`.
    func paneMenu(over frame: CGRect, pick: String) throws {
        focus(frame)
        try XCTUnwrap(control("More", over: frame), "the focused plate's •••: \(frame)").tap()
        let item = app.buttons[pick]
        XCTAssertTrue(item.waitForExistence(timeout: 5), "\(pick) in the pane menu")
        item.tap()
        sleep(1)
    }
    func menuItem(_ label: String) -> XCUIElement {
        app.descendants(matching: .any).matching(NSPredicate(format: "label BEGINSWITH %@", label)).firstMatch
    }
    /// A file in the control directory shared with the test stack (`ios_stack.py serve`); nil content removes it.
    func ctl(_ name: String, _ content: String?) {
        guard let dir = env["YAHUI_CTL"] else { return }
        let p = dir + "/" + name
        if let content { FileManager.default.createFile(atPath: p, contents: Data(content.utf8)) } else { try? FileManager.default.removeItem(atPath: p) }
    }
    /// Herdr types `command` into the rich tab's shell pane (the test stack).
    func run(_ command: String) throws {
        guard let dir = env["YAHUI_CTL"] else { throw XCTSkip("no control directory (YAHUI_CTL)") }
        FileManager.default.createFile(atPath: dir + "/run", contents: Data(command.utf8))
        _ = waitFor(10) { !FileManager.default.fileExists(atPath: dir + "/run") }
    }
    /// Herdr's own read of the shell pane's screen.
    func herdrRead() -> String {
        guard let dir = env["YAHUI_CTL"] else { return "" }
        let out = dir + "/read.out"
        try? FileManager.default.removeItem(atPath: out)
        FileManager.default.createFile(atPath: dir + "/read", contents: Data())
        _ = waitFor(10) { FileManager.default.fileExists(atPath: out) }
        return (try? String(contentsOfFile: out, encoding: .utf8)) ?? ""
    }
    /// The shell pane's terminal size as its program sees it (`stty size`), nil without the stack.
    func sttySize() throws -> String? {
        guard env["YAHUI_CTL"] != nil else { return nil }
        let tag = "sz\(Int(Date().timeIntervalSince1970) % 100000)"
        try run("echo \(tag) $(stty size)")
        var found: String?
        _ = waitFor(10) {
            found = self.herdrRead().components(separatedBy: "\n").last { $0.hasPrefix(tag + " ") }
            return found != nil
        }
        return found.map { String($0.dropFirst(tag.count + 1)).trimmingCharacters(in: .whitespaces) }
    }
    var keyboardUp: Bool { app.keyboards.count > 0 }
    func hasFocus(_ e: XCUIElement) -> Bool { (e.value(forKey: "hasKeyboardFocus") as? Bool) ?? false }
    func frames(_ tag: String) {
        let web = app.webViews.firstMatch, term = el("terminal.surface")
        print("PADFRAMES \(tag) window=\(win) web=\(web.exists ? "\(web.frame)" : "-") term=\(term.exists ? "\(term.frame)" : "-") surfaces=\(app.descendants(matching: .any).matching(identifier: "terminal.surface").count)")
    }
    /// Writes what the finger does into `$YAHUI_FRAMES/filming`, for the frames taken from outside.
    func filming(_ what: String) {
        guard let dir = env["YAHUI_FRAMES"] else { return }
        try? what.write(to: URL(fileURLWithPath: dir).appendingPathComponent("filming"), atomically: true, encoding: .utf8)
    }
    /// Shows or hides the sidebar with the tab row's sidebar button.
    func sidebar(_ shown: Bool) {
        let toggle = sidebarButton
        guard toggle.waitForExistence(timeout: 5) else { return XCTFail("the sidebar button in the tab row") }
        let isShown = toggle.label == "Hide Sidebar"
        if isShown != shown { toggle.tap(); sleep(2) }
    }
    /// The tab row's sidebar button (Show Sidebar or Hide Sidebar).
    var sidebarButton: XCUIElement {
        app.buttons.matching(NSPredicate(format: "label == 'Hide Sidebar' OR label == 'Show Sidebar'")).firstMatch
    }

    /// The screen in the window's orientation, RGBA at its own scale. The screenshot may come in the
    /// display's own (portrait) orientation; a landscape window then reads it turned.
    struct Pixels {
        let width: Int, height: Int, scale: CGFloat, bytes: [UInt8]
        /// Raw width and height, and how a window point maps to them.
        let turned: Int
        let note: String
        init(_ image: UIImage, window: CGSize, orientation: UIDeviceOrientation) {
            let format = UIGraphicsImageRendererFormat()
            format.scale = image.scale
            let drawn = UIGraphicsImageRenderer(size: image.size, format: format).image { _ in image.draw(at: .zero) }
            let cg = drawn.cgImage!
            width = cg.width; height = cg.height; scale = image.scale
            var b = [UInt8](repeating: 0, count: width * height * 4)
            let ctx = CGContext(data: &b, width: width, height: height, bitsPerComponent: 8, bytesPerRow: width * 4,
                                space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)!
            ctx.draw(cg, in: CGRect(x: 0, y: 0, width: width, height: height))
            bytes = b
            let portraitImage = height > width, portraitWindow = window.height > window.width
            turned = portraitImage == portraitWindow ? 0 : (orientation == .landscapeRight ? 1 : -1)
            note = "image=\(image.size)@\(image.scale) orientation=\(image.imageOrientation.rawValue) turned=\(turned)"
        }
        /// Window size in pixels.
        var w: Int { turned == 0 ? width : height }
        var h: Int { turned == 0 ? height : width }
        func brightness(_ x: Int, _ y: Int) -> Int {
            let (rx, ry) = turned == 0 ? (x, y) : turned < 0 ? (width - 1 - y, x) : (y, height - 1 - x)
            let i = (ry * width + rx) * 4
            return Int(bytes[i]) + Int(bytes[i + 1]) + Int(bytes[i + 2])
        }
        /// Going up from the window's bottom (`bottom`, a window on the iPadOS desktop ends above the screen's) at `x` (points): the first sharp step between two rows, the bottom
        /// edge of the glass standing there (its shadow below changes gradually), in points.
        func bottomEdge(x: CGFloat, from bottom: CGFloat) -> CGFloat {
            let col = min(max(0, Int(x * scale)), w - 1)
            for y in stride(from: min(h, Int(bottom * scale)) - 3, to: h / 2, by: -1) where abs(brightness(col, y) - brightness(col, y - 1)) > 24 {
                return CGFloat(y) / scale
            }
            return CGFloat(h / 2) / scale
        }
    }

    /// The sidebar card and the detail column (plates, the inspector) end at the same distance from
    /// the window's bottom: on the screen at the sidebar's middle and at the detail column's right end,
    /// and every plate at the window's foot as laid out (the stack's `geometry`). A plate's foot is not
    /// read from the screen at its left end: a chat plate's message box stands above the plate's bottom
    /// edge, and the box's shadow hides that edge from `bottomEdge`, which finds the box's instead.
    func checkFeet(_ tag: String) {
        let px = Pixels(XCUIScreen.main.screenshot().image, window: win.size, orientation: XCUIDevice.shared.orientation)
        let settings = el("sidebar.settings")
        let right = px.bottomEdge(x: win.maxX - 60, from: win.maxY)
        var line = "PADFEET \(tag) \(px.note) window=\(win) right=\(right)"
        if settings.exists, settings.isHittable, settings.frame.minX < win.midX {
            let column = px.bottomEdge(x: settings.frame.minX - 40, from: win.maxY)
            line += " sidebar=\(column)"
            XCTAssertEqual(column, right, accuracy: 3, "\(tag): the sidebar ends \(win.maxY - column) above the window's bottom, the detail column \(win.maxY - right)")
        }
        if let f = laidOut() {
            // The app's frames are the window's; the screen's start at the window's origin.
            let feet = f.filter { $0.key.hasPrefix("plate:") }.values.map { win.minY + $0.maxY }.filter { $0 > win.maxY - 40 }.sorted()
            line += " plates=\(feet)"
            XCTAssertFalse(feet.isEmpty, "\(tag): the plates at the window's foot, as laid out")
            for y in feet {
                XCTAssertEqual(y, right, accuracy: 3, "\(tag): the detail column's bottom is one line: the plates end at \(feet), its right end at \(right)")
            }
        }
        print(line)
    }
    /// The app's last events (the shortcuts it ran among them; the stack's control directory), for a failure's
    /// message.
    func keyReport() -> String {
        guard let dir = env["YAHUI_CTL"] else { return "" }
        let out = dir + "/geometry.out"
        try? FileManager.default.removeItem(atPath: out)
        FileManager.default.createFile(atPath: dir + "/geometry", contents: Data())
        guard waitFor(10, { FileManager.default.fileExists(atPath: out) }),
              let data = FileManager.default.contents(atPath: out),
              let json = try? JSONSerialization.jsonObject(with: data) as? [String: Any] else { return "no answer" }
        return "events \(json["events"] ?? "-")"
    }
    /// The views' frames by `debugFrame` id in the window's coordinates (the stack's control directory,
    /// `YAHUI_UITEST_FRAMES`); nil without the stack.
    /// The pane id of the plate (the app's own frame) holding `point` (the runner's coordinates).
    func plate(at point: CGPoint) -> String? {
        (laidOut() ?? [:]).first { k, f in k.hasPrefix("plate:") && f.offsetBy(dx: win.minX, dy: win.minY).contains(point) }
            .map { String($0.key.dropFirst("plate:".count)) }
    }

    /// The focused plate's pane id: the plate holding the title marked selected (only the focused plate's is).
    func focusedPlate() -> String? {
        app.staticTexts.matching(NSPredicate(format: "selected == true")).allElementsBoundByIndex
            .filter { $0.exists && !$0.frame.isEmpty }
            .compactMap { self.plate(at: CGPoint(x: $0.frame.midX, y: $0.frame.midY)) }.first
    }

    func laidOut() -> [String: CGRect]? {
        guard let dir = env["YAHUI_CTL"] else { return nil }
        let out = dir + "/geometry.out"
        try? FileManager.default.removeItem(atPath: out)
        FileManager.default.createFile(atPath: dir + "/geometry", contents: Data())
        guard waitFor(10, { FileManager.default.fileExists(atPath: out) }),
              let data = FileManager.default.contents(atPath: out),
              let json = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              let raw = json["frames"] as? [String: [Double]] else { return nil }
        return raw.mapValues { CGRect(x: $0[0], y: $0[1], width: $0[2], height: $0[3]) }
    }

    // MARK: - Touch: the sidebar

    // 7. The sidebar is Home: the lists with Home's tab bar at its foot and
    // Settings at the bar's end; a workspace picked opens beside it; the
    // sidebar button in the tab row hides and shows it. Beside the plates while
    // one plate at the fold threshold fits beside it (portrait on an 11- or
    // 13-inch iPad); in a window narrowed under that it lies over the plates
    // (they do not move) and closes after a pick.
    func test7SidebarIsHome() throws {
        app.launch()
        let machines = el("sidebar.tab.machines")
        if !machines.waitForExistence(timeout: 20), app.buttons["Show Sidebar"].exists { app.buttons["Show Sidebar"].tap() }
        XCTAssertTrue(machines.waitForExistence(timeout: 10), "Home's tab bar")
        let settings = el("sidebar.settings")
        XCTAssertTrue(settings.exists, "Settings at the bar's end")
        XCTAssertGreaterThan(machines.frame.midY, win.height * 0.75, "the tab bar at the sidebar's foot: \(machines.frame) in \(win)")
        XCTAssertGreaterThan(settings.frame.minX, machines.frame.maxX - 1, "Settings after the lists")
        XCTAssertEqual(settings.frame.midY, machines.frame.midY, accuracy: 20, "Settings on the bar's line")
        machines.tap()
        let row = el("home.row.chat-agents")
        XCTAssertTrue(row.waitForExistence(timeout: 40), "the Machines list's workspace row")
        row.tap()
        XCTAssertTrue(text("rich").waitForExistence(timeout: 15), "the workspace beside the sidebar")
        XCTAssertTrue(row.exists && row.isHittable, "nothing pushed inside the sidebar: the row is still there")
        sleep(1)
        shot("pad-11-sidebar-home")
        let toggle = sidebarButton
        XCTAssertTrue(toggle.waitForExistence(timeout: 5), "the sidebar button in the tab row")
        XCTAssertGreaterThan(toggle.frame.minX, machines.frame.maxX, "the button is in the tab row, beside the sidebar")
        XCTAssertEqual(toggle.frame.midY, text("rich").frame.midY, accuracy: 24, "on the tab row's line")
        let webBefore = app.webViews.firstMatch.frame
        sidebar(false)
        XCTAssertTrue(waitFor(5) { !machines.isHittable }, "the sidebar hidden")
        frames("sidebar-hidden")
        shot("pad-12-sidebar-hidden")
        XCTAssertLessThan(app.webViews.firstMatch.frame.minX, webBefore.minX - 100, "the plates take the sidebar's room")
        sidebar(true)
        XCTAssertTrue(waitFor(5) { machines.isHittable }, "the sidebar back")
        // Portrait, the window filling the screen: one plate at the fold threshold fits beside the card, so
        // the sidebar stays beside the plates and they give it its room.
        let web = app.webViews.firstMatch
        XCUIDevice.shared.orientation = .portrait
        sleep(3)
        fillScreen()
        sidebar(false)
        XCTAssertTrue(waitFor(5) { !machines.isHittable }, "portrait: the sidebar hidden")
        let full = web.frame
        shot("pad-13-portrait")
        sidebar(true)
        XCTAssertTrue(waitFor(5) { machines.isHittable }, "portrait: the sidebar shown")
        frames("portrait-sidebar")
        shot("pad-14-portrait-sidebar-beside")
        XCTAssertFalse(overCard.exists, "portrait at \(win.width) pt: beside the plates, not over them")
        XCTAssertGreaterThan(web.frame.minX, full.minX + 100, "the plates give the card its room: \(full) → \(web.frame)")
        XCTAssertGreaterThanOrEqual(web.frame.minX, machines.frame.maxX, "the plates start after the card")
        el("home.row.chat-agents").tap()
        sleep(1)
        XCTAssertTrue(machines.isHittable, "beside the plates, a pick leaves the sidebar shown")
        XCUIDevice.shared.orientation = .landscapeLeft
        sleep(3)
        // A window narrowed under that line: the sidebar lies over the plates; showing it does not move
        // them; a pick closes it.
        sidebar(false)
        guard resize(width: 740, tolerance: 55) else { throw XCTSkip("the window could not be resized from its corner") }
        defer { fillScreen() }
        XCTAssertTrue(waitFor(5) { web.exists }, "the chat plate in the narrowed window")
        let plates = web.frame
        sidebar(true)
        XCTAssertTrue(overCard.waitForExistence(timeout: 5), "over the plates at \(win.width) pt")
        shot("pad-15-narrow-sidebar-over")
        XCTAssertEqual(web.frame.minX, plates.minX, accuracy: 2, "the plates stay where they were: \(plates) → \(web.frame)")
        XCTAssertEqual(web.frame.width, plates.width, accuracy: 2, "the plates are not resized")
        el("home.row.chat-agents").tap()
        XCTAssertTrue(waitFor(5) { !self.overCard.exists && !machines.isHittable }, "the overlay closes after a pick")
        shot("pad-16-narrow-after-pick")
    }

    // MARK: - The window's size (as PadWindowTests)

    var springboard: XCUIApplication { XCUIApplication(bundleIdentifier: "com.apple.springboard") }
    /// The sidebar card lying over the plates.
    var overCard: XCUIElement { el("sidebar.over") }

    /// Drags the window's resize handle (its bottom-right corner) by `dx` points.
    func dragCorner(dx: CGFloat) {
        let w = win
        let origin = springboard.coordinate(withNormalizedOffset: .zero)
        let from = origin.withOffset(CGVector(dx: w.maxX - 4, dy: w.maxY - 4))
        from.press(forDuration: 0.6, thenDragTo: from.withOffset(CGVector(dx: dx, dy: 0)), withVelocity: 300, thenHoldForDuration: 0.6)
        sleep(2)
        print("PADFLOW resized \(w) -> \(win)")
    }

    /// Narrows or widens the window to `width` points within `tolerance` (PadWindowTests.resize); a width
    /// past the screen's: a wide window, 1000 to 1200 pt. False if it did not get there.
    @discardableResult
    func resize(width: CGFloat, tolerance: CGFloat = 40) -> Bool {
        let screen = springboard.frame.width
        let (target, tol) = width >= screen ? (CGFloat(1100), CGFloat(100)) : (width, tolerance)
        var size = max(20, abs(target - win.width) / 4)
        var lastSign: CGFloat = 0
        for _ in 0..<10 where abs(win.width - target) > tol {
            let w = win.width
            let sign: CGFloat = target > w ? 1 : -1
            if lastSign != 0, sign != lastSign { size = max(10, size / 2) }
            dragCorner(dx: sign * size)
            if abs(win.width - w) < 10 { size *= 2 }
            lastSign = sign
        }
        print("PADFLOW resize to \(width): \(win.width)")
        return abs(win.width - target) <= tol
    }

    /// The screen's size in the current orientation (the home screen's frame stays upright).
    var screenSize: CGSize {
        let s = springboard.frame.size, long = max(s.width, s.height), short = min(s.width, s.height)
        return XCUIDevice.shared.orientation.isLandscape ? CGSize(width: long, height: short) : CGSize(width: short, height: long)
    }
    var fillsScreen: Bool { win.width >= screenSize.width - 1 && win.height >= screenSize.height - 1 }

    /// A window smaller than the screen (left so by a resize, or turned to portrait) made to fill it: the
    /// window controls' Zoom; without them, its corner dragged to the screen's corner (which fills the
    /// screen in portrait, but stops short of the full width in landscape).
    func fillScreen() {
        let w = win
        guard !fillsScreen else { return }
        let controls = springboard.buttons.matching(NSPredicate(format: "identifier BEGINSWITH 'window-controls'")).firstMatch
        if controls.waitForExistence(timeout: 3) {
            controls.tap()
            let zoom = springboard.buttons["Zoom-button"]
            if zoom.waitForExistence(timeout: 3) { zoom.tap() }
            _ = waitFor(5) { self.fillsScreen }
        }
        if !fillsScreen {
            let origin = springboard.coordinate(withNormalizedOffset: .zero), screen = screenSize
            origin.withOffset(CGVector(dx: win.maxX - 4, dy: win.maxY - 4))
                .press(forDuration: 0.6, thenDragTo: origin.withOffset(CGVector(dx: screen.width - 1, dy: screen.height - 1)),
                       withVelocity: 300, thenHoldForDuration: 0.6)
            sleep(2)
        }
        print("PADFLOW fill \(w) -> \(win) screen \(screenSize)")
        XCTAssertEqual(win.width, screenSize.width, accuracy: 1, "the window fills the screen's width")
    }

    // MARK: - Touch: plate headers

    // 8. Every plate has ••• (the pane menu); the focused plate also has the
    // chat/terminal switch; the other controls are in the menu only. ••• on the
    // plate that is not focused opens that pane's menu and leaves the focus; a
    // tap elsewhere on that plate's header focuses it.
    func test8PlateHeaders() throws {
        app.launch()
        openRich()
        let web = app.webViews.firstMatch, term = el("terminal.surface")
        XCTAssertTrue(web.waitForExistence(timeout: 30) && term.waitForExistence(timeout: 30), "the two plates")
        focus(term.frame)
        frames("terminal-focused")
        shot("pad-16-header-terminal-focused")
        XCTAssertTrue(focused(term.frame) && !focused(web.frame), "the terminal plate focused")
        XCTAssertNotNil(control("More", over: term.frame), "••• on the focused plate")
        let more = try XCTUnwrap(control("More", over: web.frame), "••• on the plate that is not focused")
        XCTAssertNil(control("Show Terminal", over: web.frame), "no switch on the plate that is not focused")
        for gone in ["Split Right", "Split Down", "Maximize Pane", "Close Pane"] {
            XCTAssertNil(control(gone, over: term.frame), "\(gone) only in the ••• menu")
        }
        // The chat plate's •••: the chat pane's menu (its own switch among the items), the focus left on the terminal.
        more.tap()
        let toggle = menuItem("Show Terminal")
        XCTAssertTrue(toggle.waitForExistence(timeout: 5), "the chat pane's menu from its •••")
        shot("pad-17-more-on-the-plate-not-focused")
        XCTAssertTrue(focused(term.frame) && !focused(web.frame), "the terminal plate still focused")
        at(win.maxX - 30, win.maxY - 30).tap()
        XCTAssertTrue(waitFor(5) { !self.app.buttons["Split Right"].exists }, "the menu closed")
        XCTAssertTrue(web.exists && term.exists, "both plates still there")
        // A tap on the chat plate's header beside its title focuses it.
        header(web.frame).tap()
        XCTAssertTrue(waitFor(5) { self.focused(web.frame) && !self.focused(term.frame) }, "the chat plate focused")
        XCTAssertNotNil(control("Show Terminal", over: web.frame), "and its chat/terminal switch")
    }

    // 9. Double-tap a header: maximize, and back. Long-press: the plate lifts and
    // no menu shows; let go without a move, nothing is done. The pane menu is •••.
    func test9HeaderDoubleTapLongPress() throws {
        app.launch()
        openRich()
        let web = app.webViews.firstMatch, term = el("terminal.surface")
        XCTAssertTrue(web.waitForExistence(timeout: 30) && term.waitForExistence(timeout: 30), "the two plates")
        // Side by side or stacked (with the sidebar beside them the plates stack): maximized, the plate alone
        // takes the plate area, so it grows in area whichever way the two were laid out.
        let before = term.frame
        let area = { (f: CGRect) in f.width * f.height }
        header(term.frame).doubleTap()
        XCTAssertTrue(waitFor(15) { term.exists && area(term.frame) > area(before) * 1.6 && !web.exists }, "maximized by a double tap: \(before) → \(term.frame)")
        shot("pad-18-double-tap-maximized")
        header(term.frame).doubleTap()
        XCTAssertTrue(waitFor(15) { web.exists && term.exists && abs(term.frame.width - before.width) < 20 && abs(term.frame.height - before.height) < 20 },
                      "restored by a second double tap: \(term.frame)")
        header(web.frame).press(forDuration: 1.2)
        sleep(1)
        let split = app.buttons["Split Right"]
        XCTAssertFalse(split.exists || menuItem("Close Pane").exists, "no pane menu from a long press")
        XCTAssertTrue(web.exists && term.exists, "nothing done by the long press")
        try XCTUnwrap(control("More", over: web.frame), "the chat plate's •••").tap()
        XCTAssertTrue(split.waitForExistence(timeout: 5), "the pane menu from •••")
        shot("pad-19-header-more-menu")
        XCTAssertTrue(menuItem("Close Pane").exists, "Close Pane… in the menu")
        XCTAssertTrue(app.buttons["Maximize Pane"].exists, "Maximize Pane in the menu")
        at(win.maxX - 30, win.maxY - 30).tap()
        XCTAssertTrue(waitFor(5) { !split.exists }, "the menu closed")
        XCTAssertTrue(web.exists && term.exists, "nothing done")
    }

    // MARK: - Touch: gaps

    /// The plate area's ratio of the left side for its left/right gap, from the left plate's content `a`,
    /// the sidebar hidden: the area is as far from the window's right edge as from its left (a terminal's
    /// surface is letterboxed to its grid, so its frame does not show where its plate ends).
    func ratio(_ a: CGRect) -> Double {
        let inset = 6.0, gap = 8.0
        let left = a.minX - inset, right = win.maxX - left
        return (a.width + 2 * inset) / (right - left - gap)
    }

    // 9b. Dragging the gap: a grabber, sizes while held (frames), a free
    // value, snapping to 1/2 when let go near it, the ratio written on
    // release; a double tap on the grabber goes back to 1/2. (On an 11-inch
    // iPad in landscape a plate at 1/3 is under the fold width, 44 columns,
    // and folds: the snap is checked at 1/2.)
    func test9bGapDragSnap() throws {
        app.launch()
        openRich()
        let web = app.webViews.firstMatch, term = el("terminal.surface")
        XCTAssertTrue(web.waitForExistence(timeout: 30) && term.waitForExistence(timeout: 30), "the two plates")
        sidebar(false)
        defer { sidebar(true) }
        sleep(1)
        frames("gap-start")
        try XCTSkipUnless(web.frame.maxX < term.frame.minX + 2, "the plates are not side by side: \(web.frame) \(term.frame)")
        XCTAssertTrue(app.descendants(matching: .any).matching(NSPredicate(format: "label == 'Resize columns'")).firstMatch.exists, "the gap's handle")
        let a = web.frame, b = term.frame
        let left = a.minX - 6, right = win.maxX - left, extent = right - left - 8
        let y = (max(a.minY, b.minY) + min(a.maxY, b.maxY)) / 2
        // Held at the gap's middle, between the two plates as laid out (window coordinates, as `at`'s): a drag
        // keeps where the finger took the gap, and the middle between the two contents is some points right of
        // the gap's (the terminal's surface is letterboxed to its grid).
        XCTAssertNotNil(laidOut(), "the plates' frames (the stack's geometry)")
        let grabber = { () -> XCUICoordinate in
            let row = (self.laidOut() ?? [:]).filter { $0.key.hasPrefix("plate:") && $0.value.minY < y - self.win.minY && $0.value.maxY > y - self.win.minY }
                .values.sorted { $0.minX < $1.minX }
            guard row.count == 2 else { XCTFail("two plates side by side as laid out: \(row)"); return self.at((web.frame.maxX + term.frame.minX) / 2, y) }
            return self.at((row[0].maxX + row[1].minX) / 2, y - self.win.minY)
        }
        // A free value away from the snap points.
        ctl("shoot", "pad-20-gap-held")
        grabber().press(forDuration: 0.3, thenDragTo: at(left + extent * 0.44 + 4, y), withVelocity: 200, thenHoldForDuration: 1.5)
        ctl("shoot", nil)
        sleep(3)
        XCTAssertEqual(ratio(web.frame), 0.44, accuracy: 0.012, "a free ratio: \(web.frame) \(term.frame)")
        shot("pad-22-gap-free")
        // Near 1/2 (8 pt off): caught there.
        grabber().press(forDuration: 0.3, thenDragTo: at(left + extent / 2 + 4 - 8, y), withVelocity: 200, thenHoldForDuration: 1.5)
        sleep(2)
        let r1 = ratio(web.frame)
        shot("pad-21-gap-snapped-half")
        XCTAssertEqual(r1, 0.5, accuracy: 0.004, "snapped to 1/2: \(web.frame) \(term.frame)")
        sleep(3)
        XCTAssertEqual(ratio(web.frame), r1, accuracy: 0.003, "kept after release (Herdr's ratio)")
        // Another free value, then a double tap on the grabber: half and half.
        grabber().press(forDuration: 0.3, thenDragTo: at(left + extent * 0.57 + 4, y), withVelocity: 200, thenHoldForDuration: 0.2)
        sleep(3)
        XCTAssertEqual(ratio(web.frame), 0.57, accuracy: 0.012, "a free ratio: \(web.frame) \(term.frame)")
        grabber().doubleTap()
        sleep(3)
        XCTAssertEqual(ratio(web.frame), 0.5, accuracy: 0.01, "back to 1/2")
    }

    // MARK: - Touch: focus and the keyboard

    // 9c. The first tap on an unfocused terminal only focuses its plate; the
    // second brings up the keyboard. With the keyboard up the other plates are
    // clipped, no terminal is resized; a swipe down takes the keyboard away.
    func test9cTapFocusKeyboard() throws {
        app.launch()
        openRich()
        let web = app.webViews.firstMatch, term = el("terminal.surface")
        XCTAssertTrue(web.waitForExistence(timeout: 30) && term.waitForExistence(timeout: 30), "the two plates")
        focus(web.frame)
        let sizeBefore = try sttySize()
        term.tap()
        sleep(2)
        shot("pad-23-first-tap-focus-only")
        XCTAssertTrue(focused(term.frame), "the terminal plate focused")
        XCTAssertFalse(hasFocus(term) || keyboardUp, "no keyboard after the first tap")
        term.tap()
        XCTAssertTrue(waitFor(5) { self.hasFocus(term) || self.keyboardUp }, "the keyboard after the second tap")
        sleep(2)
        frames("keyboard-up")
        print("PADKEYBOARD keyboards=\(app.keyboards.count) frame=\(app.keyboards.firstMatch.exists ? "\(app.keyboards.firstMatch.frame)" : "-")")
        shot("pad-24-keyboard-up")
        let n = Int(Date().timeIntervalSince1970) % 100000
        app.typeText("echo padkb-\(n)\n")
        XCTAssertTrue(waitFor(15) { (term.value as? String ?? "").contains("padkb-\(n)") }, "typed into the focused terminal")
        if let sizeBefore {
            XCTAssertEqual(try sttySize(), sizeBefore, "no terminal resized for the keyboard")
        }
        // A swipe down on the focused plate's content takes the keyboard down once the finger reaches the
        // keyboard (from under its header: the plate is drawn above the keyboard, its content clipped from the top).
        // The header's bottom: under the focused plate's title (the lowest title marked selected over the terminal).
        let c = term.frame
        let top = (app.staticTexts.matching(NSPredicate(format: "selected == true")).allElementsBoundByIndex
            .filter { $0.frame.midX > c.minX && $0.frame.midX < plateRight(c) }.map { $0.frame.midY }.max() ?? c.minY - 22) + 22
        let end = max(top + 300, app.keyboards.firstMatch.frame.minY + 60)
        at(c.midX, top + 40).press(forDuration: 0.05, thenDragTo: at(c.midX, end), withVelocity: 900, thenHoldForDuration: 0)
        XCTAssertTrue(waitFor(5) { !self.hasFocus(term) && !self.keyboardUp }, "the keyboard down after a swipe down")
        shot("pad-25-keyboard-swiped-down")
    }

    // 9ca. A long press on an unfocused terminal only focuses its plate: no keyboard, no edit menu.
    func test9caLongPressFocusesOnly() throws {
        app.launch()
        openRich()
        let web = app.webViews.firstMatch, term = el("terminal.surface")
        XCTAssertTrue(web.waitForExistence(timeout: 30) && term.waitForExistence(timeout: 30), "the two plates")
        UIPasteboard.general.string = "pasted"
        focus(web.frame)
        XCTAssertFalse(focused(term.frame), "the terminal plate not focused")
        XCTAssertFalse(keyboardUp, "no keyboard to start with")
        term.press(forDuration: 1.2)
        sleep(1)
        shot("pad-23b-long-press-focus-only")
        XCTAssertTrue(focused(term.frame), "the terminal plate focused by the long press")
        XCTAssertFalse(hasFocus(term) || keyboardUp, "no keyboard after a long press on an unfocused terminal")
        XCTAssertFalse(menuItem("Paste").exists, "no edit menu")
    }

    // 9cb. The keyboard follows the focus moved without a tap in the pane (a pane picked in the tab overview):
    // without a keyboard only the focus moves (the software keyboard is not raised); with the keyboard up in
    // one shell plate, picking the plate below moves the keyboard there and typing goes there (read back from
    // that terminal), the keyboard still up.
    func test9cbKeyboardFollowsOverviewPick() throws {
        app.launch()
        openRich()
        XCTAssertTrue(el("terminal.surface").waitForExistence(timeout: 30), "the shell plate")
        sidebar(false)
        let surfaces = app.descendants(matching: .any).matching(identifier: "terminal.surface")
        // The new pane's id is kept in the shell pane's own variable.
        try run("PADFOLLOW=$(herdr pane split $HERDR_PANE_ID --direction down --no-focus | python3 -c 'import json,sys;print(json.load(sys.stdin)[\"result\"][\"pane\"][\"pane_id\"])'); clear")
        defer {
            try? run("herdr pane close $PADFOLLOW; clear")
            sidebar(true)
        }
        XCTAssertTrue(waitFor(20) { surfaces.count >= 2 }, "two shell plates (the shell split down)")
        sleep(2)
        let value = { (e: XCUIElement) in e.value as? String ?? "" }
        let byY = { surfaces.allElementsBoundByIndex.sorted { $0.frame.minY < $1.frame.minY } }
        let upperFrame = byY()[0].frame, lowerFrame = byY()[1].frame
        // No keyboard: the focus moves only.
        focus(upperFrame)
        try pickBottomRightInOverview()
        XCTAssertTrue(waitFor(5) { self.focused(lowerFrame) }, "the lower shell focused from the overview")
        sleep(1)
        XCTAssertFalse(keyboardUp, "no software keyboard raised by a focus change")
        // The keyboard up in the upper shell (focused: one tap), then the lower shell picked.
        focus(upperFrame)
        byY()[0].tap()
        XCTAssertTrue(waitFor(5) { self.keyboardUp }, "the keyboard up for the upper shell")
        let n = Int(Date().timeIntervalSince1970) % 100000
        app.typeText("echo up-\(n)\n")
        let holder = { (tag: String) in surfaces.allElementsBoundByIndex.first { value($0).components(separatedBy: tag).count >= 3 } }
        XCTAssertTrue(waitFor(15) { holder("up-\(n)") != nil }, "typed into the upper shell")
        try pickBottomRightInOverview()
        sleep(2)
        shot("pad-25b-keyboard-followed-focus")
        app.typeText("echo down-\(n)\n")
        XCTAssertTrue(waitFor(15) { holder("down-\(n)").map { !value($0).contains("up-\(n)") } ?? false },
                      "typed into the lower shell after it was picked in the overview")
        XCTAssertTrue(keyboardUp, "the keyboard stayed up")
    }

    /// Opens the tab overview from the rich tab's capsule and taps the tile of the rich tab's bottom right
    /// pane. The pull stays short of the full pull (110 pt): moving on past it picks what is under the
    /// finger at the release.
    func pickBottomRightInOverview() throws {
        let c = text("rich").coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5))
        c.press(forDuration: 0.1, thenDragTo: c.withOffset(CGVector(dx: 0, dy: 100)), withVelocity: 600, thenHoldForDuration: 0)
        XCTAssertTrue(el("tabOverview").waitForExistence(timeout: 5), "the tab overview")
        sleep(1)
        let card = el("overview.card.rich").frame
        let tiles = app.descendants(matching: .any).matching(NSPredicate(format: "identifier BEGINSWITH 'overview.tile.'"))
            .allElementsBoundByIndex.filter { card.contains(CGPoint(x: $0.frame.midX, y: $0.frame.midY)) }
        let tile = try XCTUnwrap(tiles.max { $0.frame.midX + $0.frame.midY < $1.frame.midX + $1.frame.midY },
                                 "the rich tab's tiles in its card \(card)")
        let id = tile.identifier
        tile.tap()
        XCTAssertTrue(waitFor(5) { !self.el(id).exists }, "the overview closed")
    }

    // 9cc. A terminal plate as the iPhone's terminal pane draws it (YAHUI_THEME light or dark): a view that
    // cannot open yet (Connecting…: a shell workspace picked while the test stack's hub is held), then the key
    // bar's pending modifier in the caption at the plate's bottom.
    func test9ccTerminalCaptionAndConnecting() throws {
        let theme = env["YAHUI_THEME"] ?? "light"
        app.launchArguments = ["-appearanceTheme", theme]
        app.launch()
        let machines = el("sidebar.tab.machines")
        if !machines.waitForExistence(timeout: 20), app.buttons["Show Sidebar"].exists { app.buttons["Show Sidebar"].tap() }
        XCTAssertTrue(machines.waitForExistence(timeout: 10))
        machines.tap()
        let shell = el("home.row.demo")
        XCTAssertTrue(shell.waitForExistence(timeout: 40), "a shell workspace in the sidebar")
        // The test stack's hub held (stopped, not quit): the view of the shell workspace picked cannot open yet.
        let hub = "$(pgrep -f \"yahui-gateway hub run --state-dir $HOME/\")"
        try run("kill -STOP \(hub); clear")
        sleep(1)
        shell.tap()
        if el("terminal.connecting").waitForExistence(timeout: 8) { sleep(1); shot("pad-kb-connecting-\(theme)") }
        try run("kill -CONT \(hub); clear")
        sleep(3)
        openRich()
        let term = el("terminal.surface")
        XCTAssertTrue(term.waitForExistence(timeout: 30), "the shell plate")
        sidebar(false)
        if sidebarButton.label == "Hide Sidebar" { sidebar(false) }
        defer { sidebar(true) }
        // The first tap in an unfocused plate only focuses it.
        for _ in 0..<3 where !keyboardUp {
            term.tap()
            _ = waitFor(2) { self.keyboardUp }
        }
        XCTAssertTrue(keyboardUp, "the keyboard up")
        let ctrlKey = app.buttons["⌃"]
        XCTAssertTrue(ctrlKey.waitForExistence(timeout: 5), "the key bar's ⌃")
        ctrlKey.tap()
        XCTAssertTrue(el("terminal.combo").waitForExistence(timeout: 5), "the pending modifier in the plate's caption")
        sleep(1)
        shot("pad-kb-caption-\(theme)")
        // ⌃C takes the modifier.
        app.typeText("c")
        XCTAssertTrue(waitFor(5) { !self.el("terminal.combo").exists }, "the caption gone once the modifier is used")
    }

    // 9cd. The terminal placeholders on the debug build's made-up fleet (YAHUI_UITEST_DEMO: every view
    // fails to open; pi-lab is offline), YAHUI_THEME light or dark: ended with Try Again, and offline.
    func test9cdTerminalPlaceholders() throws {
        let theme = env["YAHUI_THEME"] ?? "light"
        app.launchArguments = ["-appearanceTheme", theme]
        app.launchEnvironment["YAHUI_UITEST_DEMO"] = "1"
        app.launch()
        let machines = el("sidebar.tab.machines")
        if !machines.waitForExistence(timeout: 20), app.buttons["Show Sidebar"].exists { app.buttons["Show Sidebar"].firstMatch.tap() }
        if machines.waitForExistence(timeout: 10) { machines.tap() }
        XCTAssertTrue(el("home.row.meadow").waitForExistence(timeout: 20), "the demo workspace in the sidebar")
        el("home.row.meadow").tap()
        XCTAssertTrue(text("logs").waitForExistence(timeout: 15), "meadow's tabs")
        text("logs").tap()
        XCTAssertTrue(el("terminal.retry").waitForExistence(timeout: 20), "the ended view's Try Again")
        XCTAssertTrue(el("terminal.placeholder").exists, "the ended view's placeholder")
        sleep(1)
        shot("pad-kb-ended-\(theme)")
        let offline = el("home.row.sensors")
        if offline.waitForExistence(timeout: 5) {
            offline.tap()
            XCTAssertTrue(el("terminal.placeholder").waitForExistence(timeout: 15), "the offline machine's placeholder")
            sleep(1)
            shot("pad-kb-offline-\(theme)")
        }
    }

    // 9ce. The Pane menu's focus shortcuts (⌥⌘ arrows) from the keyboard on the stack's real views: from the
    // shell plate's terminal holding the keyboard to the chat plate, and back from the chat plate. (The menu
    // bar showed them enabled and nothing ran.)
    func test9ceFocusShortcutsFromTerminalAndChat() throws {
        app.launch()
        openRich()
        let web = app.webViews.firstMatch, term = el("terminal.surface")
        XCTAssertTrue(web.waitForExistence(timeout: 30) && term.waitForExistence(timeout: 30), "the two plates")
        // The simulator drops the first key the runner types after a launch: a key that does nothing.
        app.typeKey(XCUIKeyboardKey.F1, modifierFlags: [])
        let w = web.frame, t = term.frame
        // The plates by the app's own frames: over the keyboard they move and their content is clipped.
        let chatPlate = try XCTUnwrap(plate(at: CGPoint(x: w.midX, y: w.midY)), "the chat plate: \(w)")
        let termPlate = try XCTUnwrap(plate(at: CGPoint(x: t.midX, y: t.midY)), "the shell plate: \(t)")
        let sideBySide = w.maxX < t.minX + 2 || t.maxX < w.minX + 2
        let toChat: XCUIKeyboardKey = sideBySide ? (w.midX < t.midX ? .leftArrow : .rightArrow) : (w.midY < t.midY ? .upArrow : .downArrow)
        let toTerminal: XCUIKeyboardKey = sideBySide ? (w.midX < t.midX ? .rightArrow : .leftArrow) : (w.midY < t.midY ? .downArrow : .upArrow)
        // The first tap focuses the terminal's plate, the second gives the terminal the keyboard.
        focus(t)
        term.tap()
        XCTAssertTrue(waitFor(5) { self.hasFocus(term) || self.keyboardUp }, "the terminal holds the keyboard")
        app.typeKey(toChat, modifierFlags: [.option, .command])
        XCTAssertTrue(waitFor(5) { self.focusedPlate() == chatPlate }, "from the terminal: the chat plate focused (\(keyReport()))")
        shot("pad-shortcut-from-terminal")
        app.typeKey(toTerminal, modifierFlags: [.option, .command])
        XCTAssertTrue(waitFor(5) { self.focusedPlate() == termPlate }, "from the chat plate: the terminal plate focused (\(keyReport()))")
    }

    // 9cf. A link in a terminal plate by touch. On a plate that is not focused, a long press on the link shows
    // its menu, titled with the target, and focuses the plate without the keyboard (T4); a long press beside it
    // on the focused plate shows the edit menu as before (T2); Open Link opens the browser (T1); Open File shows
    // the path's file in the window's viewer (T3).
    func test9cfTerminalLinks() throws {
        app.launch()
        openRich()
        let web = app.webViews.firstMatch, term = el("terminal.surface")
        XCTAssertTrue(web.waitForExistence(timeout: 30) && term.waitForExistence(timeout: 30), "the two plates")
        var rows = try showLinks(term)
        focus(web.frame)
        XCTAssertFalse(focused(term.frame), "the terminal plate not focused")
        XCTAssertFalse(keyboardUp, "no keyboard to start with")
        try cell(term, 10, rows.link).press(forDuration: 1.0)
        XCTAssertTrue(menuItem("Copy Link Address").waitForExistence(timeout: 5), "the link's menu on a plate not focused")
        XCTAssertTrue(text("https://example.com/a").exists, "the menu's title: the target")
        XCTAssertTrue(menuItem("Open Link").exists, "Open Link")
        XCTAssertFalse(menuItem("Open File").exists, "no Open File for a web link")
        shot("pad-23c-terminal-link-menu")
        web.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5)).tap()
        XCTAssertTrue(waitFor(5) { !self.menuItem("Copy Link Address").exists }, "a tap outside closes the menu")
        XCTAssertTrue(focused(term.frame), "the plate focused by the long press on its link")
        XCTAssertFalse(hasFocus(term) || keyboardUp, "no keyboard after the long press on a link")
        // Beside the link on the focused plate: the edit menu as before.
        UIPasteboard.general.string = "echo pad-pasted"
        try cell(term, 7, rows.plain).press(forDuration: 1.2)
        XCTAssertTrue(menuItem("Paste").waitForExistence(timeout: 5), "the edit menu beside the link")
        XCTAssertFalse(menuItem("Copy Link Address").exists, "no link menu on plain text")
        shot("pad-23d-edit-menu-beside-link")
        menuItem("Paste").tap()
        app.typeText("\n")
        XCTAssertTrue(waitFor(10) { (term.value as? String ?? "").contains("pad-pasted") }, "the paste reached the shell")
        if app.buttons["hide keyboard"].waitForExistence(timeout: 3) { app.buttons["hide keyboard"].tap() }
        XCTAssertTrue(waitFor(5) { !self.keyboardUp }, "the keyboard down")
        // Open Link: the browser.
        rows = try showLinks(term)
        try cell(term, 10, rows.link).press(forDuration: 1.0)
        XCTAssertTrue(menuItem("Open Link").waitForExistence(timeout: 5), "the link's menu")
        menuItem("Open Link").tap()
        let safari = XCUIApplication(bundleIdentifier: "com.apple.mobilesafari")
        XCTAssertTrue(safari.wait(for: .runningForeground, timeout: 15), "Open Link: the browser")
        shot("pad-23e-open-link-browser")
        app.activate()
        XCTAssertTrue(term.waitForExistence(timeout: 15), "the terminal plate again")
        // A path on the terminal's machine: Open File, the window's viewer.
        try cell(term, 10, rows.path).press(forDuration: 1.0)
        XCTAssertTrue(menuItem("Open File").waitForExistence(timeout: 5), "the path's menu")
        XCTAssertTrue(text("./src/main.rs:12").exists, "the menu's title: the path")
        XCTAssertFalse(menuItem("Open Link").exists, "no Open Link for a path")
        menuItem("Open File").tap()
        let viewer = app.webViews.matching(NSPredicate(format: "label == 'File viewer'")).firstMatch
        XCTAssertTrue(viewer.waitForExistence(timeout: 15), "Open File: the window's viewer")
        XCTAssertTrue(waitFor(15) { viewer.staticTexts.allElementsBoundByIndex.contains { $0.label.contains("line 6") } },
                      "the file's text around line 12")
        shot("pad-23f-terminal-path-viewer")
    }

    /// Clears the shell plate's screen and prints a plain line, an OSC 8 link (`docs`, to
    /// https://example.com/a, columns 9–12) and a path (`./src/main.rs:12`, columns 4–19); the rows they are on.
    func showLinks(_ term: XCUIElement) throws -> (plain: Int, link: Int, path: Int) {
        try run("clear; printf 'some plain text here\\nopen the \\e]8;;https://example.com/a\\e\\\\docs\\e]8;;\\e\\\\ page\\nsee ./src/main.rs:12 now\\n'")
        var lines: [String] = []
        XCTAssertTrue(waitFor(15) {
            lines = (term.value as? String ?? "").components(separatedBy: "\n")
            return lines.contains { $0.hasPrefix("open the docs page") } && !lines.contains { $0.contains("printf") }
        }, "the lines on the screen: \(lines)")
        func row(_ s: String) throws -> Int { try XCTUnwrap(lines.firstIndex { $0.hasPrefix(s) }, "\(s) on the screen: \(lines)") }
        return (try row("some plain text here"), try row("open the docs page"), try row("see ./src/main.rs:12"))
    }

    /// The middle of cell (`col`, `row`) of the terminal `term`, the cell size from the app's geometry (the
    /// stack's control directory).
    func cell(_ term: XCUIElement, _ col: Int, _ row: Int) throws -> XCUICoordinate {
        let dir = try XCTUnwrap(env["YAHUI_CTL"], "no control directory (YAHUI_CTL)")
        let out = dir + "/geometry.out"
        try? FileManager.default.removeItem(atPath: out)
        FileManager.default.createFile(atPath: dir + "/geometry", contents: Data())
        _ = waitFor(10) { FileManager.default.fileExists(atPath: out) }
        let json = FileManager.default.contents(atPath: out).flatMap { try? JSONSerialization.jsonObject(with: $0) as? [String: Any] }
        let s = try XCTUnwrap((json?["surfaces"] as? [[String: Any]])?.first { (($0["scale"] as? Double) ?? 0) > 0 && $0["cell_px"] != nil },
                              "a terminal's cell size in the app's geometry")
        let px = try XCTUnwrap(s["cell_px"] as? [Double]), scale = try XCTUnwrap(s["scale"] as? Double)
        return term.coordinate(withNormalizedOffset: .zero)
            .withOffset(CGVector(dx: (Double(col) + 0.5) * px[0] / scale, dy: (Double(row) + 0.5) * px[1] / scale))
    }

    // MARK: - Touch: folding

    // 9d. Too many panes for the area: some fold to their header lines
    // (Yahui only); a tap on a folded line opens that pane.
    func test9dAutoFold() throws {
        app.launch()
        openRich()
        let term = el("terminal.surface")
        XCTAssertTrue(term.waitForExistence(timeout: 30), "the shell plate")
        let surfaces = app.descendants(matching: .any).matching(identifier: "terminal.surface")
        try run("PADSPLIT=; for i in 1 2 3 4; do PADSPLIT=\"$PADSPLIT $(herdr pane split $HERDR_PANE_ID --direction down --no-focus | python3 -c 'import json,sys;print(json.load(sys.stdin)[\"result\"][\"pane\"][\"pane_id\"])')\"; done; clear")
        defer { try? run("for p in $PADSPLIT; do herdr pane close $p; done; clear") }
        sleep(5)
        frames("five-panes")
        print("PADFOLD surfaces=\(surfaces.count)")
        shot("pad-26-auto-fold-landscape")
        XCTAssertLessThan(surfaces.count, 5, "some of the five terminals fold (four splits of the shell pane in one column)")
        let shown = surfaces.allElementsBoundByIndex.map { $0.frame }
        // The splits went below the shell pane: the lowest plate of the column is a folded line (header
        // height, its bottom at the column's foot).
        let column = shown.reduce(shown[0]) { $0.union($1) }
        at(column.midX - 60, win.maxY - 15 - 22).tap()
        sleep(2)
        let after = surfaces.allElementsBoundByIndex.map { $0.frame }
        shot("pad-27-folded-line-tapped")
        XCTAssertNotEqual(after.map { "\($0.minX),\($0.minY)" }, shown.map { "\($0.minX),\($0.minY)" },
                          "a folded pane opened (another folded): \(shown) → \(after)")
        XCUIDevice.shared.orientation = .portrait
        sleep(3)
        print("PADFOLD portrait surfaces=\(surfaces.count)")
        shot("pad-28-auto-fold-portrait")
        XCUIDevice.shared.orientation = .landscapeLeft
        sleep(2)
    }

    // 9da. A left/right split drawn top/bottom (portrait beside the sidebar): the shell's terminal holds as
    // many columns and rows as its plate (`stty size` against the plate's extent in cells, the cell size taken
    // from the same terminal maximized). The tab size reported to Herdr is the one at which every pane fills
    // its plate as drawn, not Herdr's left/right split (half the plate's width).
    func test9daStackedPlateFillsItsTerminal() throws {
        app.launch()
        openRich()
        let web = app.webViews.firstMatch, term = el("terminal.surface")
        XCTAssertTrue(web.waitForExistence(timeout: 30) && term.waitForExistence(timeout: 30), "the two plates")
        sidebar(true)
        XCUIDevice.shared.orientation = .portrait
        defer { XCUIDevice.shared.orientation = .landscapeLeft }
        XCTAssertTrue(waitFor(10) { web.exists && term.exists && (web.frame.maxY < term.frame.minY + 2 || term.frame.maxY < web.frame.minY + 2) },
                      "stacked in portrait beside the sidebar: web \(web.frame) term \(term.frame)")
        sleep(3)
        let stacked = term.frame
        let size = { (s: String?) -> (rows: Int, cols: Int)? in
            let p = s?.split(separator: " ").compactMap { Int($0) } ?? []
            return p.count == 2 ? (p[0], p[1]) : nil
        }
        guard let t = size(try sttySize()) else { throw XCTSkip("no test stack (stty size)") }
        try run("clear; printf '%*s\\n' $(tput cols) '' | tr ' ' '#'")
        sleep(2)
        shot("pad-9da-stacked-fills")
        // The same terminal maximized (Herdr's zoom, the plate area alone): its cell size.
        try paneMenu(over: term.frame, pick: "Maximize Pane")
        XCTAssertTrue(waitFor(15) { !web.exists && term.exists && term.frame.height > stacked.height + 100 }, "maximized: \(term.frame)")
        sleep(3)
        let alone = term.frame
        let m = try XCTUnwrap(size(try sttySize()), "stty size maximized")
        try paneMenu(over: term.frame, pick: "Restore Pane")
        XCTAssertTrue(waitFor(15) { web.exists && term.exists }, "both plates again")
        // n cells in `whole` points: a cell is more than whole/(n+1) and at most whole/n, so `part` points
        // hold this many.
        let holds = { (part: CGFloat, whole: CGFloat, n: Int) -> ClosedRange<Int> in
            Int((part * CGFloat(n) / whole).rounded(.down))...Int((part * CGFloat(n + 1) / whole).rounded(.down))
        }
        let cols = holds(stacked.width, alone.width, m.cols), rows = holds(stacked.height, alone.height, m.rows)
        print("PADFILL stacked \(stacked) stty \(t.rows)x\(t.cols) maximized \(alone) stty \(m.rows)x\(m.cols) holds \(rows)x\(cols)")
        XCTAssertTrue(cols.contains(t.cols), "the stacked shell's columns fill its plate: \(t.cols), the plate holds \(cols)")
        XCTAssertTrue((rows.lowerBound - 1...rows.upperBound).contains(t.rows), "and its rows: \(t.rows), the plate holds \(rows)")
    }

    // MARK: - Touch: moving panes and tabs

    // 9e. A plate carried by its header (long press, then move), on the debug build's made-up fleet
    // (YAHUI_UITEST_DEMO: meadow's notes tab holds a shell plate and a chat plate; the demo carries out
    // pane.swap and pane.move). Dropped on the other plate it swaps them, the chat plate onto the shell
    // plate and back; let go over nothing it returns and the next drag still works; dropped on another
    // tab's capsule it moves there. Every drag starts as the first did. With YAHUI_FRAMES set the drags
    // are slow and held, and the test writes what the finger does into `$YAHUI_FRAMES/filming` for frames
    // taken from outside; YAHUI_THEME picks light or dark. Fresh preferences (a pane maximized, the inspector or
    // a sidebar filter left by an earlier test would change the plates it carries); then paired again.
    func test9ePaneDrag() throws {
        let film = env["YAHUI_FRAMES"] != nil
        pairAfter = true
        app.launchArguments = ["-YahuiReset", "-appearanceTheme", env["YAHUI_THEME"] ?? "light"]
        app.launchEnvironment["YAHUI_UITEST_DEMO"] = "1"
        app.launch()
        let machines = el("sidebar.tab.machines")
        if !machines.waitForExistence(timeout: 20), app.buttons["Show Sidebar"].exists { app.buttons["Show Sidebar"].tap() }
        if machines.waitForExistence(timeout: 10) { machines.tap() }
        XCTAssertTrue(el("home.row.meadow").waitForExistence(timeout: 20), "the demo workspace in the sidebar")
        el("home.row.meadow").tap()
        XCTAssertTrue(text("notes").waitForExistence(timeout: 15), "meadow's tabs")
        text("notes").tap()
        let web = app.webViews.firstMatch
        XCTAssertTrue(web.waitForExistence(timeout: 20), "notes' chat plate")
        sidebar(false)
        sleep(2)
        let grid = CGRect(x: win.minX, y: web.frame.minY, width: win.width, height: web.frame.height)
        let chatRight = web.frame.midX > grid.midX
        XCTAssertTrue(chatRight, "the chat plate is the tab's second pane: \(web.frame)")
        /// The plate on the `left` or right half: its content's centre and a point on its header.
        func plate(left: Bool) -> (centre: XCUICoordinate, header: XCUICoordinate) {
            let x = left ? grid.minX + grid.width / 4 : grid.minX + grid.width * 3 / 4
            return (at(x, grid.midY), at(x - grid.width / 4 + 90, grid.minY - 22))
        }
        func chatOnLeft() -> Bool { web.exists && web.frame.midX < grid.midX }
        /// No carry left behind: no drop glass, no hole, and a tap on a header still focuses its plate.
        func nothingCarried(_ why: String) {
            XCTAssertFalse(el("drop.glass").exists, "no drop glass after \(why)")
            XCTAssertFalse(el("drop.well").exists, "no empty well after \(why)")
        }
        func carry(_ from: XCUICoordinate, to: XCUICoordinate, _ what: String, hold: TimeInterval = 1.0) {
            filming(what)
            from.press(forDuration: 1.2, thenDragTo: to, withVelocity: XCUIGestureVelocity(film ? 120 : 400),
                       thenHoldForDuration: film ? 2.5 : hold)
            if film { sleep(1) }
            filming("idle")
        }

        // 1. The chat plate onto the shell plate: swapped.
        carry(plate(left: false).header, to: plate(left: true).centre, "carry-chat-over-terminal")
        XCTAssertTrue(waitFor(8) { chatOnLeft() }, "first drag: the chat plate where the shell was: \(web.frame)")
        nothingCarried("the first drop")
        // 2. Back: the chat plate onto the shell plate again (now on the right).
        carry(plate(left: true).header, to: plate(left: false).centre, "carry-chat-back")
        XCTAssertTrue(waitFor(8) { !chatOnLeft() }, "second drag: swapped back: \(web.frame)")
        nothingCarried("the second drop")
        // 3. Let go over nothing (the sidebar button, no capsule on the way): nothing changes, nothing
        // is left behind.
        let before = web.frame
        carry(plate(left: true).header, to: at(win.minX + 30, grid.minY - 70), "release-over-nothing", hold: 0.5)
        sleep(2)
        XCTAssertEqual(web.frame, before, "let go over nothing: the plates stay")
        nothingCarried("a release over nothing")
        // 4. The shell plate onto the chat plate: the drag after it starts as the first did.
        carry(plate(left: true).header, to: plate(left: false).centre, "carry-terminal-over-chat")
        XCTAssertTrue(waitFor(8) { chatOnLeft() }, "the drag after a release over nothing swaps: \(web.frame)")
        nothingCarried("the third drop")
        // 5. The shell plate (now on the right) onto the deploy tab's capsule: deploy opens and takes it.
        let deploy = text("deploy")
        XCTAssertTrue(deploy.exists, "the deploy tab")
        carry(plate(left: false).header, to: deploy.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5)),
              "carry-to-capsule", hold: 1.5)
        XCTAssertTrue(waitFor(8) { !web.exists }, "moved: deploy is shown (no chat plate there)")
        nothingCarried("the move")
        text("notes").tap()
        XCTAssertTrue(waitFor(8) { web.exists && web.frame.width > grid.width * 0.8 }, "notes keeps only its chat plate: \(web.frame)")
    }

    // 9f. The tab capsule pulled down opens the tab overview (every tab with
    // its panes); pushed up it closes.
    func test9fCapsuleOverview() throws {
        app.launch()
        openRich()
        let term = el("terminal.surface")
        XCTAssertTrue(term.waitForExistence(timeout: 30), "the rich tab's shell plate")
        // A pull short of the full pull (110 pt): one that goes on past it arms a pick, and its release picks
        // the card under the finger, which closes the overview again.
        let c = text("rich").coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5))
        c.press(forDuration: 0.1, thenDragTo: c.withOffset(CGVector(dx: 0, dy: 90)), withVelocity: 600, thenHoldForDuration: 0)
        let card = app.descendants(matching: .any).matching(NSPredicate(format: "label == 'rich' AND value CONTAINS '2 panes'")).firstMatch
        XCTAssertTrue(card.waitForExistence(timeout: 5), "the tab overview: the rich tab's card")
        sleep(1)
        shot("pad-33-tab-overview")
        // A push up on the overview's top edge closes it (on the cards it scrolls them).
        let edge = el("overview.edge").coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5))
        edge.press(forDuration: 0.1, thenDragTo: edge.withOffset(CGVector(dx: 0, dy: -150)), withVelocity: 800, thenHoldForDuration: 0)
        XCTAssertTrue(waitFor(5) { !card.exists }, "the overview closed by pushing up")
    }

    // MARK: - Touch: the inspector

    // 9g. The inspector slides over the plates where two plates at the fold
    // threshold do not fit beside it (landscape with the sidebar, portrait),
    // and is a column otherwise (landscape without the sidebar on this iPad).
    func test9gInspectorColumnOrSlideOver() throws {
        app.launch()
        openRich()
        let web = app.webViews.firstMatch, term = el("terminal.surface")
        XCTAssertTrue(web.waitForExistence(timeout: 30) && term.waitForExistence(timeout: 30), "the two plates")
        let before = term.frame
        app.buttons["Show Inspector"].tap()
        sleep(2)
        shot("pad-34-inspector-landscape-sidebar")
        checkFeet("inspector-slide-over")
        XCTAssertEqual(term.frame.maxX, before.maxX, accuracy: 2, "slide-over: the plates stay where they are")
        sidebar(false)
        sleep(2)
        frames("inspector-no-sidebar")
        shot("pad-35-inspector-landscape-column")
        checkFeet("inspector-column")
        // A column only when two plates at the fold threshold fit beside it: at this iPad's 13 pt cell
        // (about 10.5 pt wide) the 11-inch landscape window without the sidebar is still too narrow.
        print("PADINSPECTOR no-sidebar \(max(web.frame.maxX, term.frame.maxX) < win.maxX - 250 ? "column" : "slide-over")")
        sidebar(true)
        XCUIDevice.shared.orientation = .portrait
        sleep(3)
        frames("inspector-portrait")
        shot("pad-36-inspector-portrait")
        checkFeet("inspector-portrait")
        XCTAssertGreaterThan(max(web.frame.maxX, term.frame.maxX), win.maxX - 40, "portrait: it slides over the plates")
        if app.buttons["Hide Inspector"].exists { app.buttons["Hide Inspector"].tap() }
        XCUIDevice.shared.orientation = .landscapeLeft
        sleep(2)
    }

    // MARK: - Touch: Home rows in the sidebar

    // 9h. A Home row's long-press menu and its swipe actions in the sidebar.
    func test9hHomeRowMenuSwipe() throws {
        app.launch()
        let machines = el("sidebar.tab.machines")
        if !machines.waitForExistence(timeout: 20), app.buttons["Show Sidebar"].exists { app.buttons["Show Sidebar"].tap() }
        XCTAssertTrue(machines.waitForExistence(timeout: 10))
        machines.tap()
        let row = el("home.row.chat-agents")
        XCTAssertTrue(row.waitForExistence(timeout: 40))
        row.press(forDuration: 1.2)
        let rename = app.buttons["Rename"]
        XCTAssertTrue(rename.waitForExistence(timeout: 5), "the workspace menu from a long press")
        shot("pad-37-home-row-menu")
        XCTAssertTrue(menuItem("Close Workspace").exists || menuItem("Close Group").exists, "Close in the menu")
        at(win.maxX - 30, win.maxY - 30).tap()
        XCTAssertTrue(waitFor(5) { !rename.exists }, "the menu closed")
        row.swipeLeft()
        let more = el("home.swipe.more")
        XCTAssertTrue(more.waitForExistence(timeout: 5), "More in the row's swipe actions")
        XCTAssertTrue(el("home.swipe.close").exists, "Close in the row's swipe actions")
        shot("pad-38-home-row-swipe")
        more.tap()
        XCTAssertTrue(app.buttons["Rename"].waitForExistence(timeout: 5), "More: the workspace's commands")
        shot("pad-39-home-row-more")
        at(win.maxX - 30, win.maxY - 30).tap()
    }
}
