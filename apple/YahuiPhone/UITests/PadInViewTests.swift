import UIKit
import XCTest

// What the user acts on, or asked for, is in view on the iPad. Pair in the pairing sheet with a long pasted
// text: the keyboard up and down, landscape and portrait, a narrowed window. The ended terminal view: its
// message and Try Again one group in the middle of the plate, at several plate sizes. The Pane menu's ⌥⌘
// arrows from the keyboard: they move the focus from a chat page, from a plate's message box and from a
// terminal plate; ⌃⌘I toggles the inspector once a press. A file opened from the sub-agent sheet or from a
// sub-agent pushed in the tasks sheet: shown in the window's viewer, the sheet closed. All but the pairing on
// the debug build's made-up fleet (YAHUI_UITEST_DEMO: kingfish's chat, meadow's terminals, which never
// open); the plates' frames and the chat pages through the debug bridge (YAHUI_CTL, YAHUI_UITEST_FRAMES).
// Screenshots (YAHUI_SHOTS): inview-*.

final class PadInViewTests: XCTestCase {
    let env = ProcessInfo.processInfo.environment
    var app: XCUIApplication!
    var springboard: XCUIApplication { XCUIApplication(bundleIdentifier: "com.apple.springboard") }

    override func setUpWithError() throws {
        try XCTSkipIf(UIDevice.current.userInterfaceIdiom != .pad, "iPad only")
        continueAfterFailure = false
        app = XCUIApplication()
        XCUIDevice.shared.orientation = .landscapeLeft
    }

    /// Set by `launch`: its reset unpaired the app, and the tests after this one find it paired again on a run
    /// with the stack (StackPairing).
    var pairAfter = false

    override func tearDown() {
        XCUIDevice.shared.orientation = .landscapeLeft
        fillScreen()
        if pairAfter { pairAgain(app) { fillScreen() } }
        super.tearDown()
    }

    func el(_ id: String) -> XCUIElement { app.descendants(matching: .any).matching(identifier: id).firstMatch }
    func text(_ label: String) -> XCUIElement {
        app.descendants(matching: .any).matching(NSPredicate(format: "label == %@", label)).firstMatch
    }
    var win: CGRect { app.windows.firstMatch.frame }
    /// A point in the window's coordinates (those of the debug bridge's frames).
    func at(_ x: CGFloat, _ y: CGFloat) -> XCUICoordinate {
        app.windows.firstMatch.coordinate(withNormalizedOffset: .zero).withOffset(CGVector(dx: x, dy: y))
    }
    /// An element's frame in the window's coordinates.
    func inWindow(_ e: XCUIElement) -> CGRect { e.frame.offsetBy(dx: -win.minX, dy: -win.minY) }
    var keyboardUp: Bool { app.keyboardShown }
    func hasFocus(_ e: XCUIElement) -> Bool { (e.value(forKey: "hasKeyboardFocus") as? Bool) ?? false }
    func value(_ e: XCUIElement) -> String { e.value as? String ?? "" }

    func waitFor(_ t: TimeInterval = 10, _ cond: () -> Bool) -> Bool {
        let end = Date().addingTimeInterval(t)
        while Date() < end { if cond() { return true }; RunLoop.current.run(until: Date().addingTimeInterval(0.2)) }
        return cond()
    }

    func shot(_ name: String) {
        guard let dir = env["YAHUI_SHOTS"] else { return }
        try? XCUIScreen.main.screenshot().pngRepresentation.write(to: URL(fileURLWithPath: dir).appendingPathComponent("inview-" + name + ".png"))
    }

    /// A launch with fresh preferences: the made-up fleet (`demo`; kingfish's tab split in two chat panes with
    /// `chats`), or no machine at all.
    func launch(demo: Bool = true, chats: Bool = false) {
        pairAfter = true
        app.launchArguments = ["-YahuiReset", "-appearanceTheme", env["YAHUI_THEME"] ?? "light"]
        app.launchEnvironment["YAHUI_UITEST_DEMO"] = demo ? "1" : nil
        app.launchEnvironment["YAHUI_UITEST_DEMO_CHATS"] = chats ? "1" : nil
        app.launchEnvironment["YAHUI_UITEST_FRAMES"] = "1"
        if let ctl = env["YAHUI_CTL"] { app.launchEnvironment["YAHUI_CTL"] = ctl }
        app.launch()
        // The window keeps its size across launches: an earlier test may have left it narrow.
        fillScreen()
    }

    /// The workspace `row` of Home's Machines list shown, and its tab `tab`.
    func show(_ row: String, tab: String? = nil) {
        let machines = el("sidebar.tab.machines")
        if !machines.waitForExistence(timeout: 20), app.buttons["Show Sidebar"].exists { app.buttons["Show Sidebar"].firstMatch.tap() }
        if machines.waitForExistence(timeout: 10) { machines.tap() }
        let r = el("home.row.\(row)")
        XCTAssertTrue(r.waitForExistence(timeout: 20), "\(row) in the sidebar")
        r.tap()
        if let tab {
            XCTAssertTrue(text(tab).waitForExistence(timeout: 15), "\(row)'s tabs")
            text(tab).tap()
        }
        sleep(1)
    }

    var sidebarButton: XCUIElement {
        app.buttons.matching(NSPredicate(format: "label == 'Hide Sidebar' OR label == 'Show Sidebar'")).firstMatch
    }
    func sidebar(_ shown: Bool) {
        XCTAssertTrue(sidebarButton.waitForExistence(timeout: 5), "the sidebar button in the tab row")
        if (sidebarButton.label == "Hide Sidebar") != shown { sidebarButton.tap() }
        XCTAssertTrue(waitFor(5) { (self.sidebarButton.label == "Hide Sidebar") == shown }, "the sidebar \(shown ? "shown" : "hidden")")
        sleep(1)
    }

    /// The keyboard's own hide key.
    func hideKeyboard() {
        guard keyboardUp else { return }
        let key = app.keyboards.buttons.matching(NSPredicate(format: "label CONTAINS[c] 'hide keyboard' OR label CONTAINS[c] 'dismiss'")).firstMatch
        if key.exists { key.tap() }
        _ = waitFor(5) { !self.keyboardUp }
        sleep(1)
    }

    /// A script in the focused plate's chat page, or (first line `//sheet`) in the page of the sub-agent a
    /// chat sheet shows (PhoneDebugBridge); its result as text.
    func page(_ js: String, _ t: TimeInterval = 10) -> String? {
        guard let dir = env["YAHUI_CTL"] else { return nil }
        let out = dir + "/eval.out"
        try? FileManager.default.removeItem(atPath: out)
        FileManager.default.createFile(atPath: dir + "/eval.js", contents: Data(js.utf8))
        guard waitFor(t, { FileManager.default.fileExists(atPath: out) }) else { return nil }
        return try? String(contentsOfFile: out, encoding: .utf8)
    }

    /// The app's layout and state as the debug bridge reports it (`geometry`).
    func geometry() -> [String: Any] {
        guard let dir = env["YAHUI_CTL"] else { return [:] }
        let out = dir + "/geometry.out"
        try? FileManager.default.removeItem(atPath: out)
        FileManager.default.createFile(atPath: dir + "/geometry", contents: Data())
        guard waitFor(10, { FileManager.default.fileExists(atPath: out) }),
              let data = FileManager.default.contents(atPath: out),
              let json = try? JSONSerialization.jsonObject(with: data) as? [String: Any] else { return [:] }
        return json
    }

    /// The views' frames by `debugFrame` id, in the window's coordinates.
    func frames() -> [String: CGRect] {
        guard let raw = geometry()["frames"] as? [String: [Double]] else { return [:] }
        return raw.mapValues { CGRect(x: $0[0], y: $0[1], width: $0[2], height: $0[3]) }
    }

    /// The app's last events (the shortcuts it ran among them), for a failure's message.
    func keyReport() -> String {
        let g = geometry()
        return "events \(g["events"] ?? "-")"
    }

    /// The plates (with their headers) by pane id, in the window's coordinates.
    func plates() -> [String: CGRect] {
        Dictionary(uniqueKeysWithValues: frames().compactMap { k, v in
            k.hasPrefix("plate:") && !v.isEmpty ? (String(k.dropFirst("plate:".count)), v) : nil
        })
    }

    /// The focused plate's pane id: the plate whose title is marked selected (only the focused plate's is; every
    /// plate has •••).
    func focusedPlate() -> String? {
        let titles = app.staticTexts.matching(NSPredicate(format: "selected == true")).allElementsBoundByIndex
            .filter { $0.exists && !$0.frame.isEmpty }.map { inWindow($0) }
        return plates().first { _, p in titles.contains { p.contains(CGPoint(x: $0.midX, y: $0.midY)) } }?.key
    }

    /// The chat pages on screen, one per plate (a page is in the tree as several nested web views).
    func pages() -> [XCUIElement] {
        var seen: [CGRect] = []
        return app.webViews.allElementsBoundByIndex.filter { w in
            let f = w.frame
            guard f.width > 100, f.height > 30, w.label != "File viewer", !seen.contains(f) else { return false }
            seen.append(f)
            return true
        }
    }

    // MARK: - The window's size (as PadWindowTests)

    var screenSize: CGSize {
        let s = springboard.frame.size, long = max(s.width, s.height), short = min(s.width, s.height)
        return XCUIDevice.shared.orientation.isLandscape ? CGSize(width: long, height: short) : CGSize(width: short, height: long)
    }

    var fillsScreen: Bool { win.width >= screenSize.width - 1 && win.height >= screenSize.height - 1 }

    /// The window filling the screen, as the other iPad checks expect it (the window keeps its size across
    /// launches): the window controls' Zoom; without them, its corner dragged to the screen's corner.
    func fillScreen() {
        guard let app, app.state == .runningForeground, !fillsScreen else { return }
        sleep(1)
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
        print("PADINVIEW fill -> \(win) screen \(screenSize)")
    }

    /// Narrows the window to `width` points within `tolerance` by dragging its resize handle (its
    /// bottom-right corner); false if it did not get there.
    @discardableResult
    func resize(width: CGFloat, tolerance: CGFloat = 55) -> Bool {
        var size = max(20, abs(width - win.width) / 4)
        var lastSign: CGFloat = 0
        for _ in 0..<10 where abs(win.width - width) > tolerance {
            let w = win
            let sign: CGFloat = width > w.width ? 1 : -1
            if lastSign != 0, sign != lastSign { size = max(10, size / 2) }
            let origin = springboard.coordinate(withNormalizedOffset: .zero)
            let from = origin.withOffset(CGVector(dx: w.maxX - 4, dy: w.maxY - 4))
            from.press(forDuration: 0.6, thenDragTo: from.withOffset(CGVector(dx: sign * size, dy: 0)), withVelocity: 300, thenHoldForDuration: 0.6)
            sleep(2)
            if abs(win.width - w.width) < 10 { size *= 2 }
            lastSign = sign
        }
        print("PADINVIEW resize to \(width): \(win.width)")
        return abs(win.width - width) <= tolerance
    }

    // MARK: - Pairing

    /// Pair, the pairing sheet's action, in view and enabled with a long pasted text: the keyboard down and up,
    /// landscape and portrait, a narrowed window. (It was a row under the pasted text, below the sheet's
    /// fold on an 11-inch iPad.) Pair is not tapped: the text is made up.
    func testPairStaysInView() throws {
        launch(demo: false)
        let open = app.buttons["Open Invite…"]
        XCTAssertTrue(open.waitForExistence(timeout: 20), "the not-paired window offers the invite")
        open.tap()
        let field = el("pair.field")
        // The window may still be settling after the launch: tap again once.
        if !field.waitForExistence(timeout: 8), open.exists { open.tap() }
        XCTAssertTrue(field.waitForExistence(timeout: 10), "the pairing form")
        // More lines than the sheet has room for under the form's other rows.
        let invite = (1...24).map { "yahui-invite-example-\($0) relay.example.com machine-a 0123456789abcdef" }.joined(separator: "\n")
        UIPasteboard.general.string = invite
        if el("pair.paste").exists { el("pair.paste").tap() }
        if !value(field).contains("example-24") { field.tap(); field.typeText(invite) }
        XCTAssertTrue(waitFor(5) { self.value(field).contains("example-24") }, "the long text in the field")
        let submit = el("pair.submit")
        func inView(_ tag: String) {
            XCTAssertTrue(submit.waitForExistence(timeout: 5), "\(tag): Pair")
            XCTAssertTrue(submit.isEnabled, "\(tag): Pair enabled with text in the field")
            XCTAssertTrue(submit.isHittable, "\(tag): Pair in view without scrolling: \(submit.frame)")
            XCTAssertTrue(win.contains(submit.frame), "\(tag): Pair inside the window: \(submit.frame) in \(win)")
            if keyboardUp {
                let k = app.keyboards.firstMatch.frame
                XCTAssertLessThanOrEqual(submit.frame.maxY, k.minY + 1, "\(tag): Pair above the keyboard: \(submit.frame), keyboard \(k)")
            }
            shot("pair-\(tag)")
        }
        inView("landscape")
        field.tap()
        _ = waitFor(5) { self.keyboardUp }
        print("PADINVIEW pairing keyboard up: \(keyboardUp)")
        inView("landscape-keyboard")
        XCUIDevice.shared.orientation = .portrait
        sleep(3)
        inView("portrait-keyboard")
        hideKeyboard()
        inView("portrait")
        XCUIDevice.shared.orientation = .landscapeLeft
        sleep(3)
        // A narrowed window (still the iPad's layout: narrower, the iPhone's screens take the window).
        if resize(width: 740) {
            inView("narrow")
        } else {
            print("PADINVIEW pairing narrow: the window could not be resized")
        }
        fillScreen()
        XCTAssertEqual(win.width, screenSize.width, accuracy: 1, "the window fills the screen again")
        app.navigationBars.buttons["Cancel"].firstMatch.tap()
        XCTAssertTrue(waitFor(5) { !field.exists }, "Cancel closes the sheet")
    }

    // MARK: - The ended terminal view

    /// The ended terminal view (every view of the made-up fleet ends): its message and Try Again one group,
    /// in the middle of the plate under its header. A plate the width of the window (logs, the sidebar
    /// hidden), half of it (notes, beside its chat plate), and the two stacked in portrait. (The message
    /// filled the plate and Try Again sat at its foot.)
    func testEndedViewIsOneGroupInTheMiddle() throws {
        guard env["YAHUI_CTL"] != nil else { throw XCTSkip("no control directory (YAHUI_CTL): the plates' frames") }
        launch()
        show("meadow", tab: "logs")
        sidebar(false)
        try checkEnded("wide")
        text("notes").tap()
        sleep(2)
        try checkEnded("half")
        sidebar(true)
        XCUIDevice.shared.orientation = .portrait
        sleep(3)
        fillScreen()
        try checkEnded("portrait")
    }

    func checkEnded(_ tag: String) throws {
        let retry = el("terminal.retry"), title = text("The terminal view ended"), group = el("terminal.placeholder")
        XCTAssertTrue(retry.waitForExistence(timeout: 20), "\(tag): Try Again")
        XCTAssertTrue(title.exists && group.exists, "\(tag): the ended view's message")
        sleep(1)
        let r = inWindow(retry), t = inWindow(title), g = inWindow(group)
        let ps = plates()
        let (id, plate) = try XCTUnwrap(ps.first { $0.value.contains(CGPoint(x: r.midX, y: r.midY)) }, "\(tag): Try Again's plate in \(ps)")
        // The header: from the plate's top to as far under its title as the title is under the top.
        let name = frames()["pane-title:\(id)"]
        let headerBottom = name.map { $0.maxY + ($0.minY - plate.minY) } ?? plate.minY + 40
        let body = CGRect(x: plate.minX, y: headerBottom, width: plate.width, height: plate.maxY - headerBottom)
        print("PADINVIEW ended \(tag): plate \(plate) body \(body) group \(g) title \(t) retry \(r)")
        shot("ended-\(tag)")
        XCTAssertLessThanOrEqual(r.minY - t.maxY, 100, "\(tag): Try Again right under the message: title \(t), button \(r)")
        XCTAssertGreaterThanOrEqual(r.minY, t.maxY, "\(tag): Try Again under the message")
        XCTAssertEqual(r.midX, t.midX, accuracy: 4, "\(tag): Try Again and the message on one axis")
        XCTAssertTrue(body.contains(g), "\(tag): the group inside the plate: \(g) in \(body)")
        XCTAssertEqual(g.midY, body.midY, accuracy: 24, "\(tag): the group in the middle of the plate, top to bottom: \(g) in \(body)")
        XCTAssertEqual(g.midX, body.midX, accuracy: 8, "\(tag): and side to side")
    }

    // MARK: - The menu bar's shortcuts

    /// The Pane menu's Focus Pane Left and Right (⌥⌘← ⌥⌘→) from the keyboard: from a chat page, from the
    /// plate's message box holding the keyboard, and from a terminal plate. ⌃⌘I shows the inspector and
    /// hides it again, once a press. (The menu bar showed the ⌥⌘ arrows enabled and nothing ran.)
    /// The plate's menu names what its composer item does: Hide Composer while the box shows, Show Composer
    /// once it is hidden.
    func testComposerItemNamesWhatItDoes() throws {
        launch(chats: true)
        show("kingfish")
        XCTAssertTrue(waitFor(20) { self.pages().count == 2 }, "kingfish's two chat plates")
        let more = app.buttons.matching(NSPredicate(format: "label == 'More'")).firstMatch
        XCTAssertTrue(more.waitForExistence(timeout: 10), "the focused plate's menu")
        more.tap()
        XCTAssertTrue(text("Hide Composer").waitForExistence(timeout: 5), "Hide Composer while the box shows")
        XCTAssertFalse(text("Show or Hide Composer").exists, "no item named for both states")
        shot("pane-menu-hide-composer")
        text("Hide Composer").tap()
        sleep(1)
        more.tap()
        XCTAssertTrue(text("Show Composer").waitForExistence(timeout: 5), "Show Composer once the box is hidden")
        shot("pane-menu-show-composer")
        text("Show Composer").tap()
        sleep(1)
        more.tap()
        XCTAssertTrue(text("Hide Composer").waitForExistence(timeout: 5), "Hide Composer once the box shows again")
    }

    func testMenuShortcutsRun() throws {
        guard env["YAHUI_CTL"] != nil else { throw XCTSkip("no control directory (YAHUI_CTL): the plates' frames") }
        launch(chats: true)
        show("kingfish")
        XCTAssertTrue(waitFor(20) { self.pages().count == 2 }, "kingfish's two chat plates")
        // The simulator drops the first key the runner types after a launch: a key that does nothing.
        app.typeKey(XCUIKeyboardKey.F1, modifierFlags: [])
        // Beside the sidebar the two plates are one above the other (⌥⌘↓, ⌥⌘↑); without it, side by side.
        try moveFocus("chat-sidebar")
        sidebar(false)
        try moveFocus("chat")

        // The message box of the focused plate holding the keyboard.
        let box = app.descendants(matching: .any).matching(identifier: "composer.box").allElementsBoundByIndex
            .first { b in plates()[focusedPlate() ?? ""].map { $0.contains(CGPoint(x: inWindow(b).midX, y: inWindow(b).midY)) } ?? false }
        let field = try XCTUnwrap(box, "the focused plate's box").descendants(matching: .any).matching(identifier: "composer.field").firstMatch
        field.tap()
        XCTAssertTrue(waitFor(5) { self.hasFocus(field) }, "the box holds the keyboard")
        try moveFocus("box")
        hideKeyboard()

        // ⌃⌘I: the inspector toggled, then back; a press that ran twice would leave it as it was.
        let inspectorShown = { self.app.buttons["Hide Inspector"].exists }
        let before = inspectorShown()
        app.typeKey("i", modifierFlags: [.control, .command])
        XCTAssertTrue(waitFor(5) { inspectorShown() != before }, "⌃⌘I \(before ? "hides" : "shows") the inspector")
        shot("shortcut-inspector")
        app.typeKey("i", modifierFlags: [.control, .command])
        XCTAssertTrue(waitFor(5) { inspectorShown() == before }, "⌃⌘I toggles it back")
        app.terminate()

        // A terminal plate (its ended view) beside a chat plate: meadow's notes.
        launch()
        show("meadow", tab: "notes")
        sidebar(false)
        app.typeKey(XCUIKeyboardKey.F1, modifierFlags: [])
        XCTAssertTrue(el("terminal.retry").waitForExistence(timeout: 20), "notes' terminal plate")
        try moveFocus("terminal")
    }

    /// Two plates, side by side or one above the other: from the first (left, or top) focused (a tap in its
    /// header), ⌥⌘→ (⌥⌘↓) focuses the other and ⌥⌘← (⌥⌘↑) the first again.
    func moveFocus(_ tag: String) throws {
        let ps = plates().sorted { ($0.value.minX, $0.value.minY) < ($1.value.minX, $1.value.minY) }
        guard ps.count == 2 else { return XCTFail("\(tag): two plates: \(ps)") }
        let (first, second) = (ps[0], ps[1])
        let sideBySide = abs(first.value.minY - second.value.minY) < 4
        let (on, back): (XCUIKeyboardKey, XCUIKeyboardKey) = sideBySide ? (.rightArrow, .leftArrow) : (.downArrow, .upArrow)
        let (onName, backName) = sideBySide ? ("⌥⌘→", "⌥⌘←") : ("⌥⌘↓", "⌥⌘↑")
        print("PADINVIEW \(tag): plates \(sideBySide ? "side by side" : "one above the other")")
        if focusedPlate() != first.key {
            at(first.value.minX + 60, first.value.minY + 18).tap()
            sleep(1)
        }
        XCTAssertTrue(waitFor(5) { self.focusedPlate() == first.key }, "\(tag): the first plate focused")
        if tag.hasPrefix("chat") {
            // The page itself: a tap in its left margin, clear of the text's links.
            at(first.value.minX + 10, first.value.midY).tap()
            sleep(1)
        }
        app.typeKey(on, modifierFlags: [.option, .command])
        XCTAssertTrue(waitFor(5) { self.focusedPlate() == second.key }, "\(tag): \(onName) focuses the other plate (focused: \(focusedPlate() ?? "none"); \(keyReport()))")
        shot("shortcut-\(tag)")
        app.typeKey(back, modifierFlags: [.option, .command])
        XCTAssertTrue(waitFor(5) { self.focusedPlate() == first.key }, "\(tag): \(backName) focuses the first plate again (focused: \(focusedPlate() ?? "none"); \(keyReport()))")
    }

    // MARK: - Files from the chat sheets

    /// The made-up running tasks put into the focused plate's page (the box's tasks button shows).
    let tasksScript = "(()=>{const ago=s=>new Date(Date.now()-s*1000).toISOString();"
        + "yahuiChat.apply({header:{live:{activity:{state:'idle'},requests:[],queue:[],schedules:[],settings:[],tasks:["
        + "{id:'t-serve',kind:'background_shell',state:'running',title:'npm run dev',started_at:ago(300)}"
        + "]}}});return 'ok'})()"
    /// The plate's page asks for a sub-agent's sheet (a sub-agent's Open by touch).
    let openChildScript = "(()=>{window.webkit.messageHandlers.yahui.postMessage({type:'openChild',conversationId:'demo-conversation-child',"
        + "title:'inventory',sheet:true,state:'running'});return 'ok'})()"
    /// The sub-agent's page in the sheet opens a file (an attachment's link).
    let openFileScript = "//sheet\n(()=>{window.webkit.messageHandlers.yahui.postMessage({type:'openAttachment',"
        + "path:'/Users/example/src/kingfish/notes.md'});return 'ok'})()"
    var viewer: XCUIElement { app.webViews.matching(NSPredicate(format: "label == 'File viewer'")).firstMatch }

    /// A file opened from the sub-agent sheet: the sheet closes and the file is in the window's viewer, not
    /// behind the sheet.
    func testFileFromSubagentSheetIsInView() throws {
        guard env["YAHUI_CTL"] != nil else { throw XCTSkip("no control directory (YAHUI_CTL): the chat pages") }
        launch()
        show("kingfish")
        XCTAssertTrue(waitFor(20) { self.pages().count == 1 }, "kingfish's chat plate")
        XCTAssertTrue(waitFor(20) { self.page(self.openChildScript) == "ok" }, "the page's request")
        XCTAssertTrue(el("subagentSheet.title").waitForExistence(timeout: 10), "the sub-agent sheet")
        sleep(2)
        XCTAssertTrue(waitFor(20) { self.page(self.openFileScript) == "ok" }, "the sub-agent page's request")
        XCTAssertTrue(waitFor(10) { !self.el("subagentSheet").exists }, "the sheet closed for the file")
        XCTAssertTrue(viewer.waitForExistence(timeout: 10), "the file in the window's viewer")
        XCTAssertTrue(waitFor(5) { self.viewer.isHittable }, "the viewer in view: \(viewer.frame)")
        shot("file-from-subagent")
    }

    /// A file opened from a sub-agent pushed in the tasks sheet: the tasks sheet closes and the file is in
    /// the window's viewer.
    func testFileFromTasksSheetIsInView() throws {
        guard env["YAHUI_CTL"] != nil else { throw XCTSkip("no control directory (YAHUI_CTL): the chat pages") }
        launch()
        show("kingfish")
        XCTAssertTrue(waitFor(20) { self.pages().count == 1 }, "kingfish's chat plate")
        XCTAssertTrue(waitFor(20) { self.page(self.tasksScript) == "ok" }, "the made-up tasks in the page")
        let tasks = el("composer.tasks")
        XCTAssertTrue(waitFor(10) { tasks.exists && tasks.label.contains("1 running") }, "the tasks button: \(tasks.label)")
        tasks.tap()
        XCTAssertTrue(el("taskSheet").waitForExistence(timeout: 5), "the tasks sheet")
        XCTAssertTrue(waitFor(20) { self.page(self.openChildScript) == "ok" }, "the page's request")
        XCTAssertTrue(el("subagentSheet.title").waitForExistence(timeout: 10), "the sub-agent pushed in the tasks sheet")
        XCTAssertTrue(el("taskSheet").exists, "in the tasks sheet, not a sheet of its own")
        sleep(2)
        XCTAssertTrue(waitFor(20) { self.page(self.openFileScript) == "ok" }, "the sub-agent page's request")
        XCTAssertTrue(waitFor(10) { !self.el("taskSheet").exists }, "the tasks sheet closed for the file")
        XCTAssertTrue(viewer.waitForExistence(timeout: 10), "the file in the window's viewer")
        XCTAssertTrue(waitFor(5) { self.viewer.isHittable }, "the viewer in view: \(viewer.frame)")
        shot("file-from-tasks")
    }
}
