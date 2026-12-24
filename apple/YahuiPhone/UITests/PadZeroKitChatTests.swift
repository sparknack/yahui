import UIKit
import XCTest

// iPad chat plates drawn by ZeroKit (Settings › Appearance › Renderer, as on the iPhone) on the debug build's made-up
// fleet (YAHUI_UITEST_DEMO: kingfish's agent on build-box; YAHUI_UITEST_DEMO_CHATS splits its tab into two chat plates,
// `3` into three). Each plate has its own canvas and its own message box under it, no chat page; only the focused
// plate's conversation scrolls to the start on a status bar tap and only its box holds the keyboard. The chat's
// reading (`pane.chat.zerokit.state`, ZeroKitTouchChatAdapter.debugState) gives the canvas's drawable, the app's memory
// footprint and the conversation's last item. Screenshots (YAHUI_SHOTS): zk-plates-<n>-<landscape|portrait>-<mode>,
// the same with `-keyboard`.

final class PadZeroKitChatTests: XCTestCase {
    let env = ProcessInfo.processInfo.environment
    var app: XCUIApplication!

    override func setUpWithError() throws {
        try XCTSkipIf(UIDevice.current.userInterfaceIdiom != .pad, "iPad only")
        continueAfterFailure = false
        app = XCUIApplication()
        XCUIDevice.shared.orientation = .landscapeLeft
    }

    override func tearDown() {
        XCUIDevice.shared.orientation = .landscapeLeft
        super.tearDown()
    }

    func el(_ id: String) -> XCUIElement { app.descendants(matching: .any).matching(identifier: id).firstMatch }
    var win: CGRect { app.windows.firstMatch.frame }
    var keyboardUp: Bool { app.keyboards.count > 0 }
    func hasFocus(_ e: XCUIElement) -> Bool { (e.value(forKey: "hasKeyboardFocus") as? Bool) ?? false }

    func waitFor(_ t: TimeInterval = 10, _ cond: () -> Bool) -> Bool {
        let end = Date().addingTimeInterval(t)
        while Date() < end { if cond() { return true }; RunLoop.current.run(until: Date().addingTimeInterval(0.2)) }
        return cond()
    }

    @discardableResult
    func wait(_ e: XCUIElement, _ t: TimeInterval = 10, _ what: String) -> XCUIElement {
        XCTAssertTrue(e.waitForExistence(timeout: t), what)
        return e
    }

    /// The screen as the user sees it, upright, into `$YAHUI_SHOTS/<name>.png`.
    func shot(_ name: String) {
        guard let dir = env["YAHUI_SHOTS"] else { return }
        let image = XCUIScreen.main.screenshot().image
        let format = UIGraphicsImageRendererFormat()
        format.scale = image.scale
        let (w, h) = (image.size.width, image.size.height)
        let turn = (h > w) != (win.height > win.width)
        let out = UIGraphicsImageRenderer(size: turn ? CGSize(width: h, height: w) : image.size, format: format).image { c in
            let g = c.cgContext
            if turn, XCUIDevice.shared.orientation == .landscapeRight { g.translateBy(x: h, y: 0); g.rotate(by: .pi / 2) }
            else if turn { g.translateBy(x: 0, y: w); g.rotate(by: -.pi / 2) }
            image.draw(at: .zero)
        }
        try? out.pngData()?.write(to: URL(fileURLWithPath: dir).appendingPathComponent(name + ".png"))
    }

    /// Settings › Appearance › Renderer set to ZeroKit, then kingfish's tab with `n` chat plates (1, 2 or 3).
    func open(dark: Bool, plates n: Int) {
        app.launchArguments = ["-YahuiReset", "-appearanceTheme", dark ? "dark" : "light"]
        app.launchEnvironment["YAHUI_UITEST_DEMO"] = "1"
        app.launchEnvironment["YAHUI_UITEST_DEMO_CHATS"] = n == 1 ? nil : String(n)
        app.launch()
        let settings = el("sidebar.settings")
        if !settings.waitForExistence(timeout: 20), app.buttons["Show Sidebar"].exists { app.buttons["Show Sidebar"].tap() }
        wait(settings, 10, "the sidebar's Settings").tap()
        wait(el("settings.appearance"), 10, "Settings › Appearance").tap()
        wait(app.buttons["ZeroKit"], 5, "the Renderer setting on the iPad").tap()
        wait(el("settings.showFrameRate"), 5, "Show frame rate under ZeroKit")
        el("settings.done").tap()
        let machines = el("sidebar.tab.machines")
        if machines.waitForExistence(timeout: 10) { machines.tap() }
        wait(el("home.row.kingfish"), 20, "kingfish in the sidebar").tap()
        // Three plates beside the sidebar are too narrow to be drawn side by side and too short stacked: without it.
        if n == 3 {
            sleep(2)
            if app.buttons["Hide Sidebar"].exists { app.buttons["Hide Sidebar"].tap(); sleep(2) }
        }
        XCTAssertTrue(waitFor(20) { self.chats().count == n }, "\(n) ZeroKit chat plate(s): \(chats().map { $0.frame })")
        XCTAssertTrue(waitFor(10) { self.chats().allSatisfy { (self.reading($0, "items").flatMap { Int($0) } ?? 0) > 0 } },
                      "each plate's conversation: \(chats().map { reading($0, "items") ?? "-" })")
        XCTAssertFalse(app.webViews.firstMatch.exists, "no chat page")
    }

    /// The ZeroKit chats on screen, in reading order.
    func chats() -> [XCUIElement] {
        app.descendants(matching: .any).matching(identifier: "pane.chat.zerokit").allElementsBoundByIndex
            .filter { $0.frame.width > 100 && $0.frame.height > 60 }
            .sorted { a, b in abs(a.frame.minY - b.frame.minY) > 4 ? a.frame.minY < b.frame.minY : a.frame.minX < b.frame.minX }
    }

    /// A value of the chat's reading (`key=value`).
    func reading(_ chat: XCUIElement, _ key: String) -> String? {
        let f = chat.frame
        let probe = app.descendants(matching: .any).matching(identifier: "pane.chat.zerokit.state").allElementsBoundByIndex
            .first { abs($0.frame.minX - f.minX) < 3 && abs($0.frame.minY - f.minY) < 3 }
        guard let text = probe?.value as? String else { return nil }
        return text.split(separator: " ").first { $0.hasPrefix(key + "=") }.map { String($0.dropFirst(key.count + 1)) }
    }

    /// The message box over the chat's bottom.
    func box(_ chat: XCUIElement) -> XCUIElement? {
        app.descendants(matching: .any).matching(identifier: "composer.box").allElementsBoundByIndex.first { b in
            b.frame.midX > chat.frame.minX && b.frame.midX < chat.frame.maxX && abs(b.frame.maxY - chat.frame.maxY) < 30
        }
    }
    func field(_ chat: XCUIElement) -> XCUIElement? { box(chat)?.descendants(matching: .any).matching(identifier: "composer.field").firstMatch }
    func boxHasKeyboard(_ chat: XCUIElement) -> Bool { field(chat).map { hasFocus($0) } ?? false }

    /// The plates' titles (DemoClient: kingfish's agent, Review, Notes).
    let names = ["claude", "Review", "Notes"]
    /// The title in a plate's header: the lowest one with that label outside the chats (the tab strip may show it too).
    func title(_ name: String) -> XCUIElement? {
        let drawn = chats().map { $0.frame }
        return app.staticTexts.matching(NSPredicate(format: "label == %@", name)).allElementsBoundByIndex
            .filter { t in !t.frame.isEmpty && !drawn.contains { $0.intersects(t.frame) } }
            .max { $0.frame.minY < $1.frame.minY }
    }
    /// The chat of the named plate: the one right under its title.
    func chat(_ name: String) -> XCUIElement? {
        guard let t = title(name) else { return nil }
        return chats().first { $0.frame.minY > t.frame.midY && $0.frame.minY - t.frame.maxY < 40 && abs($0.frame.minX - t.frame.minX) < 60 }
    }
    func isFocused(_ name: String) -> Bool { title(name)?.isSelected ?? false }

    func hideKeyboard() {
        guard keyboardUp else { return }
        let key = app.keyboards.buttons.matching(NSPredicate(format: "label CONTAINS[c] 'hide keyboard' OR label CONTAINS[c] 'dismiss'")).firstMatch
        if key.exists { key.tap() }
        XCTAssertTrue(waitFor(5) { !self.keyboardUp }, "the keyboard down")
        sleep(1)
    }

    func turn(_ o: UIDeviceOrientation) {
        XCUIDevice.shared.orientation = o
        sleep(2)
    }

    /// The scroll views a status bar tap may scroll that are ZeroKit chats' (the reading's `stt`, the whole window).
    func scrollsToTop(_ chat: XCUIElement) -> Int {
        (reading(chat, "stt") ?? "").components(separatedBy: "ZeroKitChatScrollView@").count - 1
    }

    // MARK: -

    /// One, two and three chat plates, light and dark, both orientations, with and without the keyboard: each its own
    /// canvas drawn at its plate's size, the box under its conversation, one chat that scrolls to the start. The app's
    /// footprint per number of plates goes to the log.
    func testZeroKitChatPlates() throws {
        for dark in [false, true] {
            let mode = dark ? "dark" : "light"
            for n in 1...3 {
                open(dark: dark, plates: n)
                let all = chats()
                for (i, c) in all.enumerated() {
                    XCTAssertNotNil(box(c), "plate \(i): its box over its conversation's bottom: \(c.frame)")
                    let drawable = reading(c, "drawable") ?? "-"
                    let parts = drawable.split(separator: "x").compactMap { Double($0) }
                    XCTAssertEqual(parts.count, 2, "plate \(i): its own canvas: \(drawable)")
                    if parts.count == 2 {
                        XCTAssertEqual(parts[0] / Double(c.frame.width), parts[1] / Double(c.frame.height), accuracy: 0.05,
                                       "plate \(i): the canvas drawn at its plate's shape (\(drawable) for \(c.frame))")
                    }
                }
                XCTAssertEqual(all.first.map { scrollsToTop($0) }, 1, "one chat scrolls to the start: \(all.first.flatMap { reading($0, "stt") } ?? "-")")
                print("PadZeroKitChatTests mem plates=\(n) mode=\(mode) footprint=\(all.first.flatMap { reading($0, "mem") } ?? "-")MB drawables=\(all.map { reading($0, "drawable") ?? "-" })")
                shot("zk-plates-\(n)-landscape-\(mode)")
                turn(.portrait)
                XCTAssertTrue(waitFor(10) { self.chats().count >= 1 }, "the plates upright")
                shot("zk-plates-\(n)-portrait-\(mode)")
                turn(.landscapeLeft)
                // The keyboard in the focused plate's box.
                guard let focused = names.prefix(n).first(where: { isFocused($0) }), let c = chat(focused), let f = field(c) else {
                    return XCTFail("a focused plate with a box: \(names.prefix(n).map { isFocused($0) })")
                }
                f.tap()
                XCTAssertTrue(waitFor(5) { self.keyboardUp && self.hasFocus(f) }, "the focused plate's box takes the keyboard")
                sleep(1)
                shot("zk-plates-\(n)-landscape-\(mode)-keyboard")
                turn(.portrait)
                sleep(1)
                shot("zk-plates-\(n)-portrait-\(mode)-keyboard")
                turn(.landscapeLeft)
                app.terminate()
            }
        }
    }

    /// Two plates side by side: Send from the focused plate's box reaches its conversation; a tap in the other plate's
    /// box moves the focus and the keyboard there; a tap on the first plate's header brings the keyboard back with the
    /// focus; a tap on a plate's conversation focuses it and puts the keyboard away; the status bar tap's chat follows
    /// the focus.
    func testFocusMovesTheKeyboardBetweenPlates() throws {
        open(dark: false, plates: 2)
        if app.buttons["Hide Sidebar"].exists { app.buttons["Hide Sidebar"].tap(); sleep(2) }
        let two = chats()
        XCTAssertTrue(two.count == 2 && abs(two[0].frame.minY - two[1].frame.minY) < 4, "side by side: \(two.map { $0.frame })")
        guard let a = names.prefix(2).first(where: { isFocused($0) }), let b = names.prefix(2).first(where: { !isFocused($0) }),
              let ca = chat(a), let fa = field(ca) else {
            return XCTFail("one focused plate of two: \(names.prefix(2).map { isFocused($0) })")
        }
        fa.tap()
        XCTAssertTrue(waitFor(5) { self.hasFocus(fa) }, "the focused plate's box takes the keyboard")
        fa.typeText("Count the sealed segments")
        guard let send = box(ca)?.descendants(matching: .any).matching(identifier: "composer.send").firstMatch else { return XCTFail("Send") }
        send.tap()
        XCTAssertTrue(waitFor(15) { (self.reading(ca, "lastItem") ?? "").contains("sealed") }, "sent into that plate's conversation: \(reading(ca, "lastItem") ?? "-")")

        guard let cb = chat(b), let fb = field(cb) else { return XCTFail("\(b)'s box") }
        fb.tap()
        XCTAssertTrue(waitFor(5) { self.isFocused(b) && self.boxHasKeyboard(cb) && !self.boxHasKeyboard(ca) }, "the tapped plate's box holds the keyboard")
        XCTAssertEqual(scrollsToTop(cb), 1, "one chat scrolls to the start")

        title(a)?.tap()
        XCTAssertTrue(waitFor(5) { self.isFocused(a) && self.boxHasKeyboard(ca) && !self.boxHasKeyboard(cb) }, "the keyboard follows the focus to \(a)'s box")
        app.typeText("x")
        XCTAssertTrue(waitFor(3) { (self.field(ca)?.value as? String) == "x" }, "typed into the focused plate's box")

        // A tap on the other plate's conversation: that plate is focused and the keyboard goes, as a tap on the
        // conversation puts it away on the iPhone.
        cb.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.3)).tap()
        XCTAssertTrue(waitFor(5) { self.isFocused(b) && !self.keyboardUp }, "the tapped conversation's plate focused, the keyboard away")
        shot("zk-focus-side-by-side")
    }
}
