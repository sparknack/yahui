import UIKit
import XCTest

// The iPad's window on the debug build's made-up fleet (YAHUI_UITEST_DEMO, DemoClient: no hub).
// The window is iPadOS's resizable window: the runner narrows and widens it by dragging its resize
// handle at the bottom-right corner (through the home screen's coordinates; the handle is the system's).
// - The system window controls (top leading) cover nothing of the app's: the tab row's first control,
//   the sidebar card's content and, in the iPhone's layout, the pane screen's Back start beside or
//   below them.
// - The sidebar lies over the plates in a window too narrow for one plate at the fold threshold beside
//   it; it closes on a tap outside, ⌘. (and Esc), a swipe to the left; the plates do not move.
// - The sidebar card, the plates and the inspector end on one line, by the window's frames of them
//   (YAHUI_CTL `geometry` with YAHUI_UITEST_FRAMES: the views' `debugFrame`s).
// - Narrower than regular width the window shows the iPhone's layout on the same workspace; widened,
//   the window's layout on it again.
// - A chat plate's page shows its conversation in both layouts, at every change between them.
// - Settings open on a page stays up, on that page, while the window turns narrow and wide again.
// - A plate carried onto a tab that springs open and let go beside the window (the system cancels the
//   drag) leaves the app running with nothing carried.
// Screenshots window-* (upright, light and dark).

final class PadWindowTests: XCTestCase {
    let env = ProcessInfo.processInfo.environment
    var app: XCUIApplication!
    /// The home screen: its coordinates are the screen's (the resize handle, the window controls).
    var springboard: XCUIApplication!

    override func setUpWithError() throws {
        try XCTSkipIf(UIDevice.current.userInterfaceIdiom != .pad, "iPad only")
        continueAfterFailure = false
        app = XCUIApplication()
        springboard = XCUIApplication(bundleIdentifier: "com.apple.springboard")
        XCUIDevice.shared.orientation = .landscapeLeft
    }

    override func tearDown() {
        XCUIDevice.shared.orientation = .landscapeLeft
        fillScreen()
        super.tearDown()
    }

    /// The window filling the screen again, as the other iPad checks expect it (the window keeps its size
    /// across launches): the window controls' Zoom. Dragged by its corner, the window stops short of the
    /// full width in landscape.
    func fillScreen() {
        guard let app, let springboard, app.state == .runningForeground else { return }
        sleep(1)
        let s = springboard.frame.size, full = max(s.width, s.height)
        guard win.width < full - 1 else { return }
        let controls = springboard.buttons.matching(NSPredicate(format: "identifier BEGINSWITH 'window-controls'")).firstMatch
        guard controls.waitForExistence(timeout: 3) else { return print("PADWINDOW fill: no window controls") }
        controls.tap()
        let zoom = springboard.buttons["Zoom-button"]
        if zoom.waitForExistence(timeout: 3) { zoom.tap() }
        _ = waitFor(5) { self.win.width >= full - 1 }
        print("PADWINDOW fill -> \(win)")
    }

    func el(_ id: String) -> XCUIElement { app.descendants(matching: .any).matching(identifier: id).firstMatch }
    func label(_ text: String) -> XCUIElement {
        app.descendants(matching: .any).matching(NSPredicate(format: "label == %@", text)).firstMatch
    }
    var win: CGRect { app.windows.firstMatch.frame }
    /// The tab row's sidebar button (Show Sidebar or Hide Sidebar).
    var sidebarButton: XCUIElement {
        app.buttons.matching(NSPredicate(format: "label == 'Hide Sidebar' OR label == 'Show Sidebar'")).firstMatch
    }
    var card: XCUIElement {
        app.descendants(matching: .any).matching(NSPredicate(format: "identifier == 'sidebar.over' OR identifier == 'sidebar.beside'")).firstMatch
    }
    var overCard: XCUIElement { el("sidebar.over") }

    func waitFor(_ t: TimeInterval = 15, _ cond: () -> Bool) -> Bool {
        let end = Date().addingTimeInterval(t)
        while Date() < end { if cond() { return true }; RunLoop.current.run(until: Date().addingTimeInterval(0.25)) }
        return cond()
    }

    /// The screen as the user sees it, its pixels upright (see PadInspectorTests.shot).
    func shot(_ name: String) {
        guard let dir = env["YAHUI_SHOTS"] else { return }
        let image = XCUIScreen.main.screenshot().image
        let format = UIGraphicsImageRendererFormat()
        format.scale = image.scale
        let (w, h) = (image.size.width, image.size.height)
        // The window may be narrower than the screen: the device's orientation says which way is up.
        let turn = (w > h) != XCUIDevice.shared.orientation.isLandscape
        let out = UIGraphicsImageRenderer(size: turn ? CGSize(width: h, height: w) : image.size, format: format).image { c in
            let g = c.cgContext
            if turn, XCUIDevice.shared.orientation == .landscapeRight { g.translateBy(x: h, y: 0); g.rotate(by: .pi / 2) }
            else if turn { g.translateBy(x: 0, y: w); g.rotate(by: -.pi / 2) }
            image.draw(at: .zero)
        }
        try? out.pngData()?.write(to: URL(fileURLWithPath: dir).appendingPathComponent(name + ".png"))
    }

    func launch(theme: String = "light", long: Bool = false) {
        app.launchArguments = ["-YahuiReset", "-appearanceTheme", theme]
        app.launchEnvironment["YAHUI_UITEST_DEMO"] = "1"
        app.launchEnvironment["YAHUI_UITEST_FRAMES"] = "1"
        if long { app.launchEnvironment["YAHUI_UITEST_DEMO_LONG"] = "1" }
        if let dir = env["YAHUI_CTL"] { app.launchEnvironment["YAHUI_CTL"] = dir }
        app.launch()
        // The window keeps its size across launches: an earlier test may have left it narrow.
        if win.width < 1000 { resize(width: 2000) }
        XCTAssertGreaterThan(win.width, 1000, "a wide window to start with")
        let allChip = el("sidebar.tab.all")
        if !allChip.waitForExistence(timeout: 20), sidebarButton.exists { sidebarButton.tap() }
        if allChip.waitForExistence(timeout: 10) { allChip.tap() }
        let row = el("home.row.meadow")
        XCTAssertTrue(row.waitForExistence(timeout: 20), "the demo workspace in the sidebar")
        row.tap()
        XCTAssertTrue(label("bench").waitForExistence(timeout: 15), "meadow's tab in the tab row")
        // The simulator drops the first key the runner types after a launch: a key that does nothing.
        app.typeKey(XCUIKeyboardKey.F1, modifierFlags: [])
    }

    func sidebar(_ shown: Bool) {
        XCTAssertTrue(sidebarButton.waitForExistence(timeout: 5), "the sidebar button in the tab row")
        if (sidebarButton.label == "Hide Sidebar") != shown { sidebarButton.tap() }
        let done = waitFor(5) { (self.sidebarButton.label == "Hide Sidebar") == shown }
        if !done { shot("window-sidebar-\(shown ? "show" : "hide")-failed") }
        XCTAssertTrue(done, "the sidebar \(shown ? "shown" : "hidden")")
        sleep(1)
    }

    // MARK: The window's frames (YAHUI_CTL)

    /// The views' frames by `debugFrame` id, in the window's coordinates; nil without YAHUI_CTL.
    func frames() -> [String: CGRect]? {
        guard let dir = env["YAHUI_CTL"] else { return nil }
        let out = dir + "/geometry.out"
        try? FileManager.default.removeItem(atPath: out)
        FileManager.default.createFile(atPath: dir + "/geometry", contents: Data())
        guard waitFor(10, { FileManager.default.fileExists(atPath: out) }),
              let data = FileManager.default.contents(atPath: out),
              let json = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              let raw = json["frames"] as? [String: [Double]] else { return nil }
        print("PADWINDOW geometry window=\(json["window"] ?? "-") safe=\(json["safe_area"] ?? "-") size=\(json["size_class"] ?? "-")")
        return raw.mapValues { CGRect(x: $0[0], y: $0[1], width: $0[2], height: $0[3]) }
    }

    /// The bottoms of the sidebar card, the plates and the inspector panel as laid out, within 1 pt of
    /// one another. The inspector's recorded frame includes its gap to the window's bottom (8 pt).
    func checkFeet(_ tag: String, sidebar: Bool, inspector: Bool) throws {
        guard let f = frames() else { throw XCTSkip("no control directory (YAHUI_CTL)") }
        let plates = f.filter { $0.key.hasPrefix("plate:") }.values
        XCTAssertFalse(plates.isEmpty, "\(tag): the plates' frames")
        var bottoms: [String: CGFloat] = ["plates": plates.map(\.maxY).max() ?? 0]
        if sidebar, let c = f["sidebar-card"] { bottoms["sidebar"] = c.maxY }
        if inspector, let i = f["inspector-panel"] { bottoms["inspector"] = i.maxY - 8 }
        print("PADWINDOW feet \(tag) window=\(win) \(bottoms.sorted { $0.key < $1.key })")
        XCTAssertEqual(bottoms.count, 1 + (sidebar ? 1 : 0) + (inspector ? 1 : 0), "\(tag): every column measured: \(bottoms)")
        let ys = bottoms.values
        XCTAssertLessThanOrEqual((ys.max() ?? 0) - (ys.min() ?? 0), 1, "\(tag): the columns end on one line: \(bottoms)")
    }

    // MARK: The window's size

    /// Drags the window's resize handle (its bottom-right corner) by `dx`, `dy` points.
    func dragCorner(dx: CGFloat, dy: CGFloat = 0) {
        let w = win
        let origin = springboard.coordinate(withNormalizedOffset: .zero)
        let from = origin.withOffset(CGVector(dx: w.maxX - 4, dy: w.maxY - 4))
        let to = origin.withOffset(CGVector(dx: w.maxX - 4 + dx, dy: w.maxY - 4 + dy))
        from.press(forDuration: 0.6, thenDragTo: to, withVelocity: 300, thenHoldForDuration: 0.6)
        sleep(2)
        print("PADWINDOW resized \(w) -> \(win)")
    }

    /// Narrows or widens the window to `width` points within `tolerance`; false if it did not get there.
    /// A width past the screen's: a wide window, 1000 to 1200 pt (dragged from its corner the window
    /// snaps short of the full screen). The window's response to its corner is not steady (a centred
    /// window grows at both sides, and it snaps to some widths), so the drags search: smaller after one
    /// that went past the width, larger after one that did nothing.
    @discardableResult
    func resize(width: CGFloat, tolerance: CGFloat = 40) -> Bool {
        // The home screen's frame stays the portrait one; the window is laid out landscape.
        let s = springboard.frame.size, screen = max(s.width, s.height)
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
        print("PADWINDOW resize to \(width): \(win.width)")
        return abs(win.width - target) <= tol
    }

    // MARK: - Tests

    /// Where the window controls are: the system's buttons in the window's top-leading corner (the
    /// home screen draws them over the app, `window-controls:…`), or nil if they are not found.
    func windowControls() -> CGRect? {
        let w = win
        let corner = CGRect(x: w.minX, y: w.minY, width: 140, height: 60)
        var found = CGRect.null
        for source in [springboard!, app!] {
            for b in source.buttons.allElementsBoundByIndex where b.exists {
                let f = b.frame
                if !f.isEmpty, corner.contains(CGPoint(x: f.midX, y: f.midY)), b.identifier.hasPrefix("window-controls") {
                    print("PADWINDOW control \(b.identifier) '\(b.label)' \(f)")
                    found = found.union(f)
                }
            }
        }
        return found.isNull ? nil : found
    }

    // The window controls cover nothing of the app's: the tab row's first control with the sidebar
    // hidden, and the sidebar card's search field, chips and first header. In a window narrower than the
    // screen (a window filling it has no controls; an 11-inch screen is 1194 points wide).
    func test1WindowControlsClear() throws {
        launch()
        sidebar(false)
        guard resize(width: 1000, tolerance: 150) else { throw XCTSkip("the window could not be resized from its corner") }
        shot("window-controls-probe")
        let controls = windowControls()
        let toggle = sidebarButton.frame
        print("PADWINDOW clearance window=\(win) controls=\(controls.map { "\($0)" } ?? "-") toggle=\(toggle)")
        shot("window-controls-sidebar-hidden")
        if let c = controls {
            XCTAssertFalse(c.intersects(toggle), "the tab row's first control beside the window controls: \(toggle) vs \(c)")
        } else {
            // Not found in the tree: a fixed clearance of the controls' width as drawn on iPadOS 26.
            XCTAssertGreaterThanOrEqual(toggle.minX - win.minX, 64, "the tab row's first control after the window controls: \(toggle)")
        }
        sidebar(true)
        let header = el("home.section.studio")
        XCTAssertTrue(header.waitForExistence(timeout: 5), "the first machine's header")
        // The card's top: the search field, then the filter chips under it.
        let field = el("sidebar.search")
        XCTAssertTrue(field.waitForExistence(timeout: 5), "the search field at the card's top")
        let chips = el("sidebar.tab.all")
        XCTAssertTrue(chips.waitForExistence(timeout: 5), "the filter chips under the search field")
        print("PADWINDOW card=\(card.frame) field=\(field.frame) header=\(header.frame) chips=\(chips.frame)")
        shot("window-controls-sidebar-shown")
        XCTAssertGreaterThanOrEqual(header.frame.minY, chips.frame.maxY, "the first header below the top bar at rest")
        if let c = controls {
            XCTAssertFalse(c.intersects(field.frame), "the search field beside the window controls: \(field.frame) vs \(c)")
            XCTAssertFalse(c.intersects(header.frame), "the first header below the window controls")
            XCTAssertFalse(c.intersects(chips.frame), "the filter chips below the window controls")
        }
        resize(width: 2000)
    }

    // A window too narrow for a plate beside the sidebar: the sidebar lies over the plates (they do
    // not move) and closes on a tap outside it, ⌘., and a swipe to the left that follows the finger.
    func test2OverlayExits() throws {
        launch()
        sidebar(false)
        guard resize(width: 740, tolerance: 55) else { throw XCTSkip("the window could not be resized from its corner") }
        XCTAssertLessThan(win.width, 800, "narrowed below the line (one plate beside the card)")
        XCTAssertTrue(sidebarButton.waitForExistence(timeout: 5), "still the window's layout at \(win.width) pt")
        let platesBefore = frames()?.filter { $0.key.hasPrefix("plate:") }
        sidebar(true)
        XCTAssertTrue(overCard.waitForExistence(timeout: 5), "the sidebar over the plates at \(win.width) pt")
        shot("window-narrow-sidebar-over")
        if let before = platesBefore, let after = frames()?.filter({ $0.key.hasPrefix("plate:") }) {
            XCTAssertEqual(before, after, "the plates stay where they were")
        }
        // A tap outside it.
        let c = overCard.frame
        app.windows.firstMatch.coordinate(withNormalizedOffset: .zero)
            .withOffset(CGVector(dx: c.maxX + (win.maxX - c.maxX) / 2 - win.minX, dy: win.height * 0.6)).tap()
        XCTAssertTrue(waitFor(5) { !self.overCard.exists }, "a tap outside closes it")
        // ⌘. (typed again once: now and then the simulator loses a key the runner types).
        sidebar(true)
        XCTAssertTrue(overCard.waitForExistence(timeout: 5))
        app.typeKey(".", modifierFlags: .command)
        if !waitFor(3, { !self.overCard.exists }) { app.typeKey(".", modifierFlags: .command) }
        XCTAssertTrue(waitFor(5) { !self.overCard.exists }, "⌘. closes it")
        // A swipe to the left on the list below its rows (a row's own swipe shows its actions; the
        // window's top band is the system's, which moves the window).
        sidebar(true)
        XCTAssertTrue(overCard.waitForExistence(timeout: 5))
        let f = overCard.frame
        // Midway between the lowest row and the card's foot (the usage meters, or the line with Settings).
        let rows = app.descendants(matching: .any).matching(NSPredicate(format: "identifier BEGINSWITH 'home.row.'")).allElementsBoundByIndex
            .map { $0.frame }.filter { f.intersects($0) }
        let foot = [el("sidebar.usage"), el("sidebar.settings")].filter { $0.exists }.map { $0.frame.minY }.min() ?? f.maxY
        guard let lowest = rows.map(\.maxY).max(), foot - lowest > 24 else {
            return XCTFail("room below the rows: rows end \(rows.map(\.maxY).max() ?? -1), the foot at \(foot)")
        }
        let start = app.windows.firstMatch.coordinate(withNormalizedOffset: .zero)
            .withOffset(CGVector(dx: f.midX - win.minX, dy: (lowest + foot) / 2 - win.minY))
        start.press(forDuration: 0.05, thenDragTo: start.withOffset(CGVector(dx: -f.width * 0.8, dy: 0)), withVelocity: 600, thenHoldForDuration: 0)
        let closed = waitFor(5) { !self.overCard.exists }
        print("PADWINDOW swipe from \(f) window=\(win) closed=\(closed)")
        XCTAssertTrue(closed, "a swipe to the left closes it")
        resize(width: 2000)
    }

    // The sidebar card, the plates and the inspector end on one line: landscape with the sidebar and
    // without it, the inspector as a column and sliding over, portrait, and a narrowed window.
    func test3ColumnFeet() throws {
        launch()
        sidebar(true)
        try checkFeet("landscape-sidebar", sidebar: true, inspector: false)
        app.buttons["Show Inspector"].tap()
        sleep(2)
        try checkFeet("landscape-sidebar-inspector", sidebar: true, inspector: true)
        shot("window-feet-sidebar-inspector")
        sidebar(false)
        sleep(1)
        // A column or sliding over, by the window's width (`InspectorFit`): the same line either way.
        try checkFeet("landscape-inspector", sidebar: false, inspector: true)
        print("PADWINDOW inspector column=\(el("inspector.column").exists) slideOver=\(el("inspector.slideOver").exists) window=\(win)")
        shot("window-feet-inspector")
        app.buttons["Hide Inspector"].tap()
        XCTAssertTrue(app.buttons["Show Inspector"].waitForExistence(timeout: 5), "the inspector hidden")
        sleep(1)
        try checkFeet("landscape-no-sidebar", sidebar: false, inspector: false)
        XCUIDevice.shared.orientation = .portrait
        sleep(3)
        sidebar(true)
        try checkFeet("portrait-sidebar", sidebar: true, inspector: false)
        shot("window-portrait-sidebar")
        XCUIDevice.shared.orientation = .landscapeLeft
        sleep(3)
        sidebar(false)
        if resize(width: 740, tolerance: 55) {
            sidebar(true)
            XCTAssertTrue(overCard.waitForExistence(timeout: 5), "over the plates at \(win.width) pt")
            try checkFeet("narrow-sidebar-over", sidebar: true, inspector: false)
            resize(width: 2000)
        } else {
            print("PADWINDOW feet narrow: the window could not be resized")
        }
    }

    // Narrower than regular width: the iPhone's layout, on the same workspace; widened again: the
    // window's layout, on it.
    func test4NarrowShowsThePhoneLayout() throws {
        launch()
        shot("window-wide-before")
        guard resize(width: 420, tolerance: 150) else { throw XCTSkip("the window could not be resized from its corner") }
        let compact = waitFor(10) { !self.sidebarButton.exists }
        print("PADWINDOW narrow window=\(win) compact=\(compact)")
        shot("window-narrow-phone")
        XCTAssertTrue(compact, "the iPhone's layout at \(win.width) pt")
        XCTAssertTrue(el("pane.tabCapsule").waitForExistence(timeout: 10), "the workspace's panes, as on the iPhone")
        XCTAssertTrue(label("bench").exists, "the same workspace: meadow's tab")
        // The pane screen's top row starts after the window controls.
        let back = el("pane.back")
        let controls = windowControls()
        print("PADWINDOW narrow back=\(back.exists ? "\(back.frame)" : "-") controls=\(controls.map { "\($0)" } ?? "-")")
        if let c = controls, back.exists {
            XCTAssertFalse(c.intersects(back.frame), "Back beside the window controls: \(back.frame) vs \(c)")
        }
        resize(width: 2000)
        XCTAssertTrue(sidebarButton.waitForExistence(timeout: 10), "the window's layout again at \(win.width) pt")
        XCTAssertTrue(label("bench").waitForExistence(timeout: 10), "on the same workspace")
        shot("window-wide-after")
    }

    /// A chat's page in the window with its conversation: a page that is not the file viewer, inside the window, with
    /// text. A page no view holds is not in the window at all.
    func chatShown() -> Bool {
        let w = win
        return app.webViews.allElementsBoundByIndex.contains { p in
            let f = p.frame
            return p.label != "File viewer" && f.width > 100 && f.height > 30 && w.intersects(f) && p.staticTexts.count > 0
        }
    }

    /// The chat's page stays in the window, read several times over about three seconds.
    func chatStays(_ tag: String) {
        let end = Date().addingTimeInterval(3)
        var reads = 0
        repeat {
            let shown = chatShown()
            if !shown { shot("window-chat-\(tag)-gone") }
            XCTAssertTrue(shown, "\(tag): the chat's conversation still on screen at read \(reads + 1), \(win.width) pt")
            reads += 1
            RunLoop.current.run(until: Date().addingTimeInterval(0.5))
        } while Date() < end || reads < 3
    }

    // A web chat plate across the layouts, twice: narrowed, the iPhone's layout shows the chat with its conversation;
    // widened again, the plate shows it within a second and keeps it. Each layout change builds the other layout's
    // views of the same page; the page stays with the newest view that shows it.
    func test4bTheChatKeepsItsPageAcrossTheLayouts() throws {
        launch()
        let row = el("home.row.kingfish")
        XCTAssertTrue(row.waitForExistence(timeout: 10), "kingfish in the sidebar")
        row.tap()
        XCTAssertTrue(waitFor(20) { self.chatShown() }, "kingfish's chat plate with its conversation")
        shot("window-chat-wide-0")
        for round in 1...2 {
            guard resize(width: 420, tolerance: 150) else { throw XCTSkip("the window could not be resized from its corner") }
            XCTAssertTrue(waitFor(10) { !self.sidebarButton.exists }, "round \(round): the iPhone's layout at \(win.width) pt")
            XCTAssertTrue(waitFor(5) { self.chatShown() }, "round \(round): the chat's conversation in the iPhone's layout")
            shot("window-chat-narrow-\(round)")
            resize(width: 2000)
            XCTAssertTrue(sidebarButton.waitForExistence(timeout: 10), "round \(round): the window's layout again at \(win.width) pt")
            XCTAssertTrue(waitFor(1) { self.chatShown() }, "round \(round): the chat plate's conversation within a second")
            shot("window-chat-wide-\(round)")
            chatStays("round \(round) wide")
        }
    }

    // Settings open on a page while the window turns narrow and wide again: Settings stays up, on that page (the
    // narrow layout shows it pushed onto Settings' list, the wide one chosen in the list beside it).
    func test8SettingsStaysUpAcrossTheLayouts() throws {
        launch()
        let gear = el("sidebar.settings")
        XCTAssertTrue(gear.waitForExistence(timeout: 10), "the sidebar's Settings button")
        gear.tap()
        let appearance = el("settings.appearance")
        XCTAssertTrue(appearance.waitForExistence(timeout: 10), "Settings › Appearance in the list")
        appearance.tap()
        let page = el("settings.rowDensity")
        XCTAssertTrue(page.waitForExistence(timeout: 10), "Appearance's page")
        shot("window-settings-wide")
        guard resize(width: 420, tolerance: 150) else { throw XCTSkip("the window could not be resized from its corner") }
        XCTAssertTrue(waitFor(10) { !self.sidebarButton.exists }, "the iPhone's layout at \(win.width) pt")
        XCTAssertTrue(page.waitForExistence(timeout: 10), "Settings is still up at \(win.width) pt, on Appearance")
        XCTAssertTrue(app.navigationBars["Appearance"].exists, "Appearance, pushed onto the list")
        shot("window-settings-narrow")
        resize(width: 2000)
        XCTAssertTrue(page.waitForExistence(timeout: 10), "Settings is still up at \(win.width) pt, on Appearance")
        XCTAssertTrue(waitFor(10) { self.el("settings.appearance").isSelected }, "Appearance chosen in the list beside its page")
        el("settings.done").tap()
        XCTAssertTrue(sidebarButton.waitForExistence(timeout: 10), "the window's layout under Settings")
        XCTAssertTrue(label("bench").waitForExistence(timeout: 10), "on the same workspace")
    }

    // The software keyboard up for the sidebar's search field (always shown at the card's top): the pane area keeps its size (the detail
    // column ignores the keyboard; the grid fits the plates over it), the card ends above the keyboard;
    // beside the plates and over them.
    func test6KeyboardUp() throws {
        launch()
        sidebar(true)
        for (tag, width) in [("beside", CGFloat(2000)), ("over", 740)] {
            if width < 2000 {
                sidebar(false)
                guard resize(width: width, tolerance: 55) else { throw XCTSkip("the window could not be resized from its corner") }
                sidebar(true)
            }
            let area = frames()?["pane-area"]
            // The search field always shows at the card's top.
            let field = el("sidebar.search")
            XCTAssertTrue(field.waitForExistence(timeout: 5), "\(tag): the search field at the card's top")
            XCTAssertTrue(card.frame.contains(CGPoint(x: field.frame.midX, y: field.frame.midY)), "\(tag): the search field in the card: \(field.frame)")
            field.tap()
            let up = waitFor(5) { self.app.keyboardShown }
            sleep(1)
            let after = frames()
            let kb = app.keyboards.firstMatch
            print("PADWINDOW keyboard \(tag) up=\(up) keyboard=\(kb.exists ? "\(kb.frame)" : "-") card=\(after?["sidebar-card"].map { "\($0)" } ?? "-") window=\(win)")
            shot("window-keyboard-\(tag)")
            XCTAssertEqual(after?["pane-area"], area, "\(tag): the pane area keeps its size with the keyboard up")
            if up, let card = after?["sidebar-card"] {
                XCTAssertLessThanOrEqual(card.maxY, kb.frame.minY - win.minY + 1, "\(tag): the card ends above the keyboard")
                // Beside the card the plates fit over the keyboard themselves (`TouchLayout.keyboardFit`): one line.
                if tag == "beside", let plates = after?.filter({ $0.key.hasPrefix("plate:") }).values, let bottom = plates.map(\.maxY).max() {
                    XCTAssertEqual(bottom, card.maxY, accuracy: 1, "\(tag): the plates and the card end on one line over the keyboard")
                }
            }
            // The keyboard's own dismiss key (the field has no Cancel button).
            XCTAssertTrue(app.putKeyboardAway(), "\(tag): the keyboard down")
        }
        resize(width: 2000)
    }

    // Screenshots in light and dark: landscape with the sidebar beside the plates and hidden,
    // portrait, a narrowed window with the sidebar over the plates, the sidebar's top at rest and
    // scrolled, a long machine name with its runtime and instance.
    func test5Screenshots() throws {
        for theme in ["light", "dark"] {
            launch(theme: theme, long: true)
            sidebar(true)
            shot("window-\(theme)-landscape-sidebar")
            let header = el("home.section.build-box-in-the-north-rack-beside-the-window")
            if !header.exists { app.swipeUp() }
            print("PADWINDOW long header exists=\(header.exists) frame=\(header.frame)")
            shot("window-\(theme)-long-name")
            // Scrolled: the list under the top bar.
            let list = card.exists ? card : app.windows.firstMatch
            list.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.6))
                .press(forDuration: 0.05, thenDragTo: list.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.3)))
            sleep(1)
            shot("window-\(theme)-sidebar-scrolled")
            sidebar(false)
            shot("window-\(theme)-landscape-hidden")
            XCUIDevice.shared.orientation = .portrait
            sleep(3)
            sidebar(true)
            shot("window-\(theme)-portrait-sidebar")
            sidebar(false)
            shot("window-\(theme)-portrait-hidden")
            XCUIDevice.shared.orientation = .landscapeLeft
            sleep(3)
            if resize(width: 740, tolerance: 55) {
                sidebar(true)
                XCTAssertTrue(overCard.waitForExistence(timeout: 5), "over the plates at \(win.width) pt")
                shot("window-\(theme)-narrow-over")
                // Over the plates the card covers the sidebar button: Esc, then ⌘. if Esc did not close it
                // (the test runner's Esc does not always reach the app's key commands); prints which one did.
                app.typeKey(XCUIKeyboardKey.escape, modifierFlags: [])
                let byEsc = waitFor(3) { !self.overCard.exists }
                print("PADWINDOW esc=\(byEsc)")
                if !byEsc { app.typeKey(".", modifierFlags: .command) }
                XCTAssertTrue(waitFor(5) { !self.overCard.exists }, "Esc or ⌘. closes it")
                if resize(width: 420, tolerance: 150) { sleep(2); shot("window-\(theme)-narrow-phone") }
                resize(width: 2000)
            }
            app.terminate()
        }
    }

    /// A point on the screen (the home screen's coordinates: also beside the window).
    func onScreen(_ x: CGFloat, _ y: CGFloat) -> XCUICoordinate {
        springboard.coordinate(withNormalizedOffset: .zero).withOffset(CGVector(dx: x, dy: y))
    }

    // A plate carried along the tab row in a window narrower than the screen rests on another tab's capsule
    // until that tab springs open (the plate and its header leave the window's views), goes on out of the
    // window and is let go beside it, where nothing of the app's takes it: the system cancels the drag. The
    // app keeps running, nothing stays carried, the drag took nothing so the window is back on notes with both
    // plates, and its next drag swaps them. (A drag begun by SwiftUI's own drag asked the header that was gone
    // for the cancel preview, and the app ended.)
    func test7ReleaseOutsideTheWindowAfterASpringOpen() throws {
        launch()
        sidebar(false)
        label("notes").tap()
        let web = app.webViews.firstMatch
        XCTAssertTrue(web.waitForExistence(timeout: 20), "notes' chat plate")
        guard resize(width: 1000, tolerance: 60) else { throw XCTSkip("the window could not be resized from its corner") }
        sleep(2)
        // The home screen reports its frame upright (portrait): the screen as the window sees it is landscape.
        let w = win, s = springboard.frame
        let screen = CGRect(x: 0, y: 0, width: max(s.width, s.height), height: min(s.width, s.height))
        let content = web.frame
        print("PADWINDOW outside window=\(w) screen=\(screen) chat=\(content)")
        guard content.midX > w.midX else { throw XCTSkip("notes' plates are not side by side at \(w.width) pt: \(content)") }
        // A straight line from a plate's header through another tab's capsule to beside the window: from the shell
        // plate's header to the rightmost such capsule and on past the window's right side, or from the chat plate's
        // header to the leftmost and past its left side; the one that leaves the window through its side, lowest.
        let header = content.minY - 22
        let tabs = ["logs", "deploy", "docs"].map { label($0) }
            .filter { $0.exists && w.insetBy(dx: 30, dy: 0).contains(CGPoint(x: $0.frame.midX, y: $0.frame.midY)) }
        struct Line { let from: CGPoint; let through: CGPoint; let edge: CGFloat; let out: CGFloat; let tab: String
            func y(_ x: CGFloat) -> CGFloat { from.y + (through.y - from.y) * (x - from.x) / (through.x - from.x) } }
        var lines: [Line] = []
        if screen.maxX - w.maxX >= 60, let t = tabs.max(by: { $0.frame.midX < $1.frame.midX }) {
            lines.append(Line(from: CGPoint(x: w.minX + 60, y: header), through: CGPoint(x: t.frame.midX, y: t.frame.midY),
                              edge: w.maxX, out: (w.maxX + screen.maxX) / 2, tab: t.label))
        }
        if w.minX - screen.minX >= 60, let t = tabs.min(by: { $0.frame.midX < $1.frame.midX }) {
            lines.append(Line(from: CGPoint(x: w.maxX - 160, y: header), through: CGPoint(x: t.frame.midX, y: t.frame.midY),
                              edge: w.minX, out: (w.minX + screen.minX) / 2, tab: t.label))
        }
        for l in lines { print("PADWINDOW outside line from=\(l.from) through \(l.tab)=\(l.through) edgeY=\(l.y(l.edge)) out=\((l.out, l.y(l.out)))") }
        guard let line = lines.filter({ $0.y($0.edge) > w.minY + 4 && $0.y($0.out) > screen.minY + 4 }).max(by: { $0.y($0.edge) < $1.y($1.edge) })
        else { throw XCTSkip("no straight line from a header through a capsule leaves the window through its side: \(w) on \(screen)") }
        let start = line.from
        onScreen(start.x, start.y).press(forDuration: 1.2, thenDragTo: onScreen(line.out, line.y(line.out)),
                                         withVelocity: XCUIGestureVelocity(60), thenHoldForDuration: 0.4)
        sleep(3)
        XCTAssertTrue(label("notes").waitForExistence(timeout: 5) && app.state == .runningForeground,
                      "the app still runs after the drag cancelled beside the window")
        // The drag took nothing: the window is back on notes, both plates as before, and the next drag swaps them.
        XCTAssertTrue(waitFor(8) { web.exists && abs(web.frame.midX - content.midX) < 2 && abs(web.frame.width - content.width) < 2 },
                      "back on notes with its two plates: \(web.frame) vs \(content)")
        XCTAssertFalse(el("drop.glass").exists || el("drop.well").exists, "nothing carried after the cancel")
        onScreen(content.minX + 60, header).press(forDuration: 1.2, thenDragTo: onScreen((w.minX + content.minX) / 2, content.midY),
                                                  withVelocity: XCUIGestureVelocity(400), thenHoldForDuration: 1.0)
        XCTAssertTrue(waitFor(8) { web.exists && web.frame.midX < w.midX }, "the next drag swaps: \(web.frame)")
        // The old place stays a well until the landing's snapshots are in place.
        XCTAssertTrue(waitFor(5) { !self.el("drop.glass").exists && !self.el("drop.well").exists }, "nothing carried after the next drop")
        XCTAssertEqual(app.state, .runningForeground)
        resize(width: 2000)
    }
}
