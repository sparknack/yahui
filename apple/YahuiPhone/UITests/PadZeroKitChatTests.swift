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
    var keyboardUp: Bool { app.keyboardShown }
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

    /// Settings › Appearance › Renderer set to ZeroKit (left at Web, the default, without `zeroKit`), then kingfish's
    /// tab with `n` chat plates (1, 2 or 3).
    func open(dark: Bool, plates n: Int, zeroKit: Bool = true) {
        app.launchArguments = ["-YahuiReset", "-appearanceTheme", dark ? "dark" : "light"]
        app.launchEnvironment["YAHUI_UITEST_DEMO"] = "1"
        app.launchEnvironment["YAHUI_UITEST_DEMO_CHATS"] = n == 1 ? nil : String(n)
        app.launch()
        let settings = el("sidebar.settings")
        if !settings.waitForExistence(timeout: 20), app.buttons["Show Sidebar"].exists { app.buttons["Show Sidebar"].tap() }
        if !zeroKit {
            wait(el("sidebar.tab.all"), 10, "the sidebar").tap()
            wait(el("home.row.kingfish"), 20, "kingfish in the sidebar").tap()
            XCTAssertTrue(waitFor(20) { self.pages().count == n }, "\(n) chat page(s): \(pages().map { $0.frame })")
            return
        }
        wait(settings, 10, "the sidebar's Settings").tap()
        wait(el("settings.appearance"), 10, "Settings › Appearance").tap()
        wait(app.buttons["ZeroKit"], 5, "the Renderer setting on the iPad").tap()
        wait(el("settings.showFrameRate"), 5, "Show frame rate under ZeroKit")
        el("settings.done").tap()
        let allChip = el("sidebar.tab.all")
        if allChip.waitForExistence(timeout: 10) { allChip.tap() }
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
    /// The box's field, where the box is or lifted over the chat by a keyboard (a hardware keyboard's key bar lifts it too).
    func field(_ chat: XCUIElement) -> XCUIElement? {
        (box(chat) ?? liftedBox(chat))?.descendants(matching: .any).matching(identifier: "composer.field").firstMatch
    }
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

    /// The keyboard's own dismiss key (`putKeyboardAway`).
    func hideKeyboard() {
        XCTAssertTrue(app.putKeyboardAway(), "the keyboard down: \(app.keyboards.firstMatch.frame)")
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
                // The box takes the focus; whether a software keyboard comes up with it is the Simulator's: a run
                // without its window may keep a hardware keyboard connected (`checkDockedKeyboard`).
                XCTAssertTrue(waitFor(5) { self.hasFocus(f) }, "the focused plate's box takes the keyboard")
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
        // Which keyboard the run had: the holder's rule differs between a software keyboard and a hardware one.
        print("PadZeroKitChatTests keyboard software=\(app.keyboards.firstMatch.exists)")
        fa.typeText("Count the sealed segments")
        // The keyboard (also a hardware keyboard's key bar) lifts the box over the chat.
        guard let send = (box(ca) ?? liftedBox(ca))?.descendants(matching: .any).matching(identifier: "composer.send").firstMatch else {
            let boxes = app.descendants(matching: .any).matching(identifier: "composer.box").allElementsBoundByIndex.map { $0.frame }
            return XCTFail("Send: boxes \(boxes), chat \(ca.frame), keyboard \(app.keyboards.firstMatch.frame)")
        }
        send.tap()
        XCTAssertTrue(waitFor(15) { (self.reading(ca, "lastItem") ?? "").contains("sealed") }, "sent into that plate's conversation: \(reading(ca, "lastItem") ?? "-")")

        guard let cb = chat(b), let fb = field(cb) else { return XCTFail("\(b)'s box") }
        fb.tap()
        XCTAssertTrue(waitFor(5) { self.isFocused(b) && self.boxHasKeyboard(cb) && !self.boxHasKeyboard(ca) }, "the tapped plate's box holds the keyboard")
        XCTAssertEqual(scrollsToTop(cb), 1, "one chat scrolls to the start")

        title(a)?.tap()
        let follows = waitFor(5) { self.isFocused(a) && self.boxHasKeyboard(ca) && !self.boxHasKeyboard(cb) }
        if !follows { shot("zk-focus-title-tapped") }
        XCTAssertTrue(follows, "the keyboard follows the focus to \(a)'s box: \(a) focused \(isFocused(a)), its box \(boxHasKeyboard(ca)), \(b)'s box \(boxHasKeyboard(cb)), keyboard \(keyboardUp)")
        app.typeText("x")
        XCTAssertTrue(waitFor(3) { (self.field(ca)?.value as? String) == "x" }, "typed into the focused plate's box")

        // A tap on the other plate's conversation: that plate is focused and the keyboard goes (no box holds it), as a
        // tap on the conversation puts it away on the iPhone. The conversation shows above its box, which rides on the
        // keyboard: the tap is midway between the chat's top and the box's.
        guard let boxB = box(cb) ?? liftedBox(cb) else { return XCTFail("\(b)'s box over its chat: chat \(cb.frame)") }
        XCTAssertGreaterThan(boxB.frame.minY - cb.frame.minY, 60, "\(b)'s conversation shows above its box: chat \(cb.frame), box \(boxB.frame)")
        cb.coordinate(withNormalizedOffset: .zero).withOffset(CGVector(dx: cb.frame.width / 2, dy: (boxB.frame.minY - cb.frame.minY) / 2)).tap()
        let away = waitFor(5) { self.isFocused(b) && !self.keyboardUp && !self.boxHasKeyboard(cb) && !self.boxHasKeyboard(ca) }
        if !away { shot("zk-focus-conversation-tapped") }
        XCTAssertTrue(away, "the tapped conversation's plate focused, the keyboard away: \(b) focused \(isFocused(b)), keyboard \(keyboardUp), \(a)'s box \(boxHasKeyboard(ca)), \(b)'s box \(boxHasKeyboard(cb))")
        // The plate's focus and the keyboard do not fight: it stays away, the plate stays focused.
        XCTAssertFalse(waitFor(2) { self.keyboardUp || !self.isFocused(b) || self.boxHasKeyboard(cb) || self.boxHasKeyboard(ca) },
                       "the keyboard stays away (no box holds it), \(b) stays focused")
        shot("zk-focus-side-by-side")
    }

    // MARK: - The keyboard and size changes

    /// A software keyboard was raised in this run.
    var sawSoftwareKeyboard = false

    /// The software keyboard as drawn (the key bar alone of a hardware keyboard is not it).
    var softwareKeyboard: XCUIElement? {
        let kb = app.keyboards.firstMatch
        return kb.exists && kb.frame.height > 150 ? kb : nil
    }

    /// The message box over the chat (anywhere over it: the keyboard may lift it).
    func liftedBox(_ chat: XCUIElement) -> XCUIElement? {
        app.descendants(matching: .any).matching(identifier: "composer.box").allElementsBoundByIndex.first { b in
            b.frame.midX > chat.frame.minX && b.frame.midX < chat.frame.maxX && b.frame.maxY <= chat.frame.maxY + 1 && b.frame.minY >= chat.frame.minY
        }
    }

    func number(_ chat: XCUIElement, _ key: String) -> Double? { reading(chat, key).flatMap { Double($0) } }

    /// With the software keyboard docked: every ZeroKit plate keeps its frame and its canvas its size, the keyboard
    /// lies over the bottom of those it reaches, the focused plate's box rides on the keyboard's edge and its
    /// conversation ends at the box's top; after the keyboard the plates are as before. `tag` names the pictures.
    func checkDockedKeyboard(_ tag: String) throws {
        let all = chats()
        let before = all.map { ($0.frame, number($0, "ch") ?? -1) }
        guard let name = names.prefix(all.count).first(where: { isFocused($0) }), let c = chat(name), let f = field(c) else {
            return XCTFail("\(tag): a focused plate with a box")
        }
        f.tap()
        guard waitFor(8, { self.softwareKeyboard != nil }) else {
            // A Simulator run without its window may keep a hardware keyboard connected whatever its settings say:
            // then no software keyboard is raised and nothing here can be seen.
            if !sawSoftwareKeyboard {
                throw XCTSkip("no software keyboard: the Simulator has a hardware keyboard connected (\(app.keyboards.firstMatch.frame))")
            }
            return XCTFail("\(tag): the software keyboard docked: \(app.keyboards.firstMatch.frame)")
        }
        sawSoftwareKeyboard = true
        // A run before may have left it floating (the device keeps the keyboard's form).
        app.dockKeyboard()
        sleep(2)
        guard let kb = softwareKeyboard?.frame else { return }
        let now = chats()
        XCTAssertEqual(now.count, all.count, "\(tag): the plates stay")
        for (i, x) in now.enumerated() where i < before.count {
            XCTAssertEqual(x.frame, before[i].0, "\(tag) plate \(i): its frame kept under the keyboard")
            XCTAssertEqual(number(x, "ch") ?? -2, before[i].1, accuracy: 0.5, "\(tag) plate \(i): its canvas not resized")
        }
        guard let c2 = chat(name), let b = liftedBox(c2) else { return XCTFail("\(tag): the focused plate's box over its conversation") }
        let inset = number(c2, "insetBottom") ?? -1
        print("PadZeroKitChatTests keyboard \(tag) keyboard=\(kb) chat=\(c2.frame) box=\(b.frame) insetBottom=\(inset)")
        if c2.frame.maxY > kb.minY {
            // The keyboard element's frame leaves out the shortcut bar drawn over its top (undo, redo, paste: about
            // 55 pt): the box rides on the bar's top edge, a few points above it.
            XCTAssertTrue((0...80).contains(kb.minY - b.frame.maxY), "\(tag): the box on the keyboard's edge: \(b.frame.maxY) for \(kb.minY)")
            XCTAssertEqual(c2.frame.maxY - inset, b.frame.minY, accuracy: 16, "\(tag): the conversation ends at the box's top")
        }
        XCTAssertLessThanOrEqual(b.frame.maxY, kb.minY + 1, "\(tag): the box above the keyboard")
        shot("zk-keyboard-\(tag)")
    }

    /// The software keyboard docked over one plate and over two side by side, landscape and portrait, light and dark
    /// (`checkDockedKeyboard`); then floating, if the Simulator floats it: it covers nothing, the box at the plate's
    /// foot. Pictures: zk-keyboard-<plates>-<orientation>-<mode>, zk-keyboard-floating.
    func testTheKeyboardLiesOverThePlate() throws {
        for (n, dark) in [(1, false), (2, false), (2, true)] {
            let mode = dark ? "dark" : "light"
            open(dark: dark, plates: n)
            if n == 2, app.buttons["Hide Sidebar"].exists { app.buttons["Hide Sidebar"].tap(); sleep(2) }
            try checkDockedKeyboard("\(n)-landscape-\(mode)")
            hideKeyboard()
            turn(.portrait)
            try checkDockedKeyboard("\(n)-portrait-\(mode)")
            hideKeyboard()
            turn(.landscapeLeft)
            if n == 1, !dark, let c = chats().first, let f = field(c) {
                f.tap()
                guard let kb = waitFor(8, { self.softwareKeyboard != nil }) ? softwareKeyboard : nil else { continue }
                kb.pinch(withScale: 0.4, velocity: -2)
                sleep(2)
                let floated = app.keyboards.firstMatch
                if floated.exists, floated.frame.width < win.width - 100, let b = liftedBox(c) {
                    print("PadZeroKitChatTests keyboard floating=\(floated.frame) box=\(b.frame) insetBottom=\(reading(c, "insetBottom") ?? "-")")
                    XCTAssertEqual(b.frame.maxY, c.frame.maxY, accuracy: 30, "floating: the box at the plate's foot")
                    XCTAssertLessThan(number(c, "insetBottom") ?? 999, b.frame.height + 30, "floating: no keyboard in the conversation's inset")
                    shot("zk-keyboard-floating")
                    // Docked again for the next runs (the device keeps the keyboard's form).
                    app.dockKeyboard()
                    XCTAssertFalse(app.keyboardFloats, "docked again: \(app.keyboards.firstMatch.frame)")
                } else {
                    print("PadZeroKitChatTests keyboard floating: not produced (\(floated.exists ? "\(floated.frame)" : "none"))")
                }
                hideKeyboard()
            }
            app.terminate()
        }
    }

    /// The reading place through width changes: two plates side by side, the first one's long conversation read back
    /// from its end; the gap between them dragged (the made-up fleet keeps the ratio it is sent), the sidebar shown and hidden (the plates' width changes as in a window resized), the iPad turned
    /// and back: the row at the conversation's top stays there, at about the same place, and
    /// the conversation does not return to following its end. Pictures: zk-reading-<step>.
    func testTheReadingPlaceSurvivesWidthChanges() throws {
        app.launchEnvironment["YAHUI_UITEST_DEMO_LONG"] = "1"
        open(dark: false, plates: 2)
        if app.buttons["Hide Sidebar"].exists { app.buttons["Hide Sidebar"].tap(); sleep(2) }
        guard let first = chats().first else { return XCTFail("the first plate") }
        for _ in 0..<2 {
            first.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.2))
                .press(forDuration: 0.05, thenDragTo: first.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.85)),
                       withVelocity: 600, thenHoldForDuration: 0.4)
        }
        XCTAssertTrue(waitFor(5) { self.reading(first, "dec") == "0" && self.reading(first, "follow") == "0" }, "read back from the end")
        func top() -> (id: String, y: Double)? {
            guard let c = chats().first, let t = reading(c, "top"), let at = t.lastIndex(of: "@") else { return nil }
            return (String(t[..<at]), Double(t[t.index(after: at)...]) ?? .nan)
        }
        guard let start = top() else { return XCTFail("the row at the top: \(chats().first.flatMap { reading($0, "top") } ?? "-")") }
        let origin = app.windows.firstMatch.coordinate(withNormalizedOffset: .zero)
        let steps: [(String, () -> Void)] = [
            // The gap between the two plates dragged by its grabber (the gap's middle) and let go.
            ("divider", {
                let two = self.chats()
                guard two.count == 2 else { return }
                let x = (two[0].frame.maxX + two[1].frame.minX) / 2, y = (two[0].frame.minY + two[0].frame.maxY) / 2
                let from = origin.withOffset(CGVector(dx: x - self.win.minX, dy: y - self.win.minY))
                from.press(forDuration: 0.3, thenDragTo: from.withOffset(CGVector(dx: 140, dy: 0)), withVelocity: 300, thenHoldForDuration: 0.3)
            }),
            ("sidebar", { if self.app.buttons["Show Sidebar"].exists { self.app.buttons["Show Sidebar"].tap() } }),
            ("sidebar-hidden", { if self.app.buttons["Hide Sidebar"].exists { self.app.buttons["Hide Sidebar"].tap() } }),
            ("portrait", { XCUIDevice.shared.orientation = .portrait }),
            ("landscape", { XCUIDevice.shared.orientation = .landscapeLeft }),
        ]
        for (step, act) in steps {
            let width = chats().first?.frame.width ?? 0
            act()
            sleep(3)
            guard let c = chats().first, let now = top() else { XCTFail("\(step): the first plate's top row"); continue }
            print("PadZeroKitChatTests reading \(step) width \(width) -> \(c.frame.width) top \(start) -> \(now) ratio \(c.frame.width / win.width)")
            XCTAssertGreaterThan(abs(c.frame.width - width), 50, "\(step): the plate's width changed")
            XCTAssertEqual(now.id, start.id, "\(step): the same row at the top")
            XCTAssertEqual(now.y, start.y, accuracy: 24, "\(step): at about the same place")
            XCTAssertEqual(reading(c, "follow"), "0", "\(step): still read back, not following the end")
            shot("zk-reading-\(step)")
        }
    }

    /// A long press on a line of the conversation while the plate's box has the software keyboard: a word is selected,
    /// and the keyboard stays up, the box keeping its focus and its text. Picture: zk-select-keyboard.
    func testALongPressOnTheChatKeepsTheKeyboard() throws {
        open(dark: false, plates: 1)
        guard let c = chats().first, let f = field(c) else { return XCTFail("a plate with a box") }
        f.tap()
        guard waitFor(8, { self.softwareKeyboard != nil }) else {
            throw XCTSkip("no software keyboard: the Simulator has a hardware keyboard connected (\(app.keyboards.firstMatch.frame))")
        }
        app.dockKeyboard()
        f.typeText("draft")
        sleep(2)
        let top = softwareKeyboard?.frame.minY ?? c.frame.maxY
        // A line of text drawn above the keyboard (the reading's first lines: `row@x,y,w,h`).
        let lines: [CGRect] = (reading(c, "fl") ?? "").split(separator: ";").compactMap { part in
            guard let at = part.firstIndex(of: "@") else { return nil }
            let v = part[part.index(after: at)...].split(separator: ",").compactMap { Double($0) }
            return v.count == 4 ? CGRect(x: v[0], y: v[1], width: v[2], height: v[3]) : nil
        }
        guard let line = lines.first(where: { $0.width > 80 && $0.minY > c.frame.minY + 20 && $0.maxY < top - 140 }) else {
            return XCTFail("a line above the keyboard: \(lines) under \(top)")
        }
        let origin = app.windows.firstMatch.coordinate(withNormalizedOffset: .zero)
        origin.withOffset(CGVector(dx: line.minX + 14 - win.minX, dy: line.midY - win.minY)).press(forDuration: 1.0)
        sleep(1)
        XCTAssertNotEqual(reading(c, "sel") ?? "none", "none", "the long press selected a word")
        XCTAssertNotNil(softwareKeyboard, "the keyboard stays up: \(app.keyboards.firstMatch.frame)")
        XCTAssertTrue(hasFocus(f), "the box keeps the focus")
        XCTAssertEqual(f.value as? String, "draft", "the box keeps its text")
        shot("zk-select-keyboard")
    }

    // MARK: - A hardware keyboard

    /// The window's shortcuts with two ZeroKit plates: ⌘= and ⌘− change the chat text size a step in both plates (the
    /// window's chat text size), ⌘0 sets it back; ⌘F opens find in the focused plate only, its bar in that plate's box's
    /// place and its field taking what is typed, and Done brings the box back. Run after the keyboard tests: key events
    /// may leave a hardware keyboard connected to the Simulator. Pictures: zk-keys-larger, zk-keys-find.
    func testFindAndTextSizeByKeys() throws {
        open(dark: false, plates: 2)
        if app.buttons["Hide Sidebar"].exists { app.buttons["Hide Sidebar"].tap(); sleep(2) }
        guard let a = names.prefix(2).first(where: { isFocused($0) }), let ca = chat(a),
              let cb = chats().first(where: { $0.frame != ca.frame }) else {
            return XCTFail("one focused plate of two: \(names.prefix(2).map { isFocused($0) })")
        }
        XCTAssertEqual(reading(ca, "zoom"), "100", "the text size at rest")
        app.typeKey("=", modifierFlags: .command)
        XCTAssertTrue(waitFor(5) { self.reading(ca, "zoom") == "110" && self.reading(cb, "zoom") == "110" },
                      "⌘=: a step larger in both plates: \(reading(ca, "zoom") ?? "-") \(reading(cb, "zoom") ?? "-")")
        sleep(1)
        shot("zk-keys-larger")
        app.typeKey("-", modifierFlags: .command)
        app.typeKey("-", modifierFlags: .command)
        XCTAssertTrue(waitFor(5) { self.reading(ca, "zoom") == "90" }, "⌘− twice: \(reading(ca, "zoom") ?? "-")")
        app.typeKey("0", modifierFlags: .command)
        XCTAssertTrue(waitFor(5) { self.reading(ca, "zoom") == "100" && self.reading(cb, "zoom") == "100" }, "⌘0: back")

        app.typeKey("f", modifierFlags: .command)
        let bar = el("find.bar")
        XCTAssertTrue(bar.waitForExistence(timeout: 5), "⌘F: the find bar")
        XCTAssertTrue(bar.frame.midX > ca.frame.minX && bar.frame.midX < ca.frame.maxX, "in the focused plate: \(bar.frame) \(ca.frame)")
        XCTAssertEqual(app.descendants(matching: .any).matching(identifier: "find.bar").count, 1, "in no other plate")
        let field = el("find.field")
        XCTAssertTrue(waitFor(5) { self.hasFocus(field) }, "its field holds the keyboard")
        app.typeText("segments")
        XCTAssertTrue(waitFor(3) { (field.value as? String) == "segments" }, "typed into find: \(field.value ?? "-")")
        sleep(1)
        shot("zk-keys-find")
        el("find.done").tap()
        XCTAssertTrue(waitFor(5) { !bar.exists && self.box(ca) != nil }, "Done: the box back")
    }

    // MARK: - The plates' motion

    /// The chat pages on screen (Renderer Web), left to right: a page is in the tree as several nested web views with
    /// the same frame.
    func pages() -> [XCUIElement] {
        var seen: [CGRect] = []
        return app.webViews.allElementsBoundByIndex.filter { w in
            let f = w.frame
            guard f.width > 100, f.height > 30, !seen.contains(f) else { return false }
            seen.append(f)
            return true
        }.sorted { $0.frame.minX < $1.frame.minX }
    }

    /// The title in the header right above a plate's content at `f`.
    func header(over f: CGRect) -> XCUIElement? {
        app.staticTexts.matching(NSPredicate(format: "label IN %@", names)).allElementsBoundByIndex.first { t in
            t.frame.maxY <= f.minY + 2 && f.minY - t.frame.maxY < 40 && t.frame.midX > f.minX && t.frame.midX < f.maxX
        }
    }

    /// The reading's ticks and frames since the chat's size last changed (`size=`, `ZeroKitTouchChatAdapter.noteSizeFrame`):
    /// the chat lays out live, so every frame built laid the canvas out at the chat's width with a drawable of that width;
    /// a frame reaches the screen with the next commit, so when the next frame is built the chat on screen is as wide as
    /// this one was laid out (none shown at another width, none laid out again later); and at every tick the chat on
    /// screen (with any scale it is drawn at) was as wide as the drawable shown in it: no frame showed the content at
    /// another size than its plate, none scaled, none stretched or cut. Frames were built at more than two widths on the
    /// way, and the last frame built is at the plate's width at rest (`width`). A chat that follows its end kept the end
    /// at the box in every frame; one that does not kept the same row at the top.
    func checkFramesFollow(_ chat: XCUIElement, _ step: String, width: CGFloat) {
        let log = reading(chat, "size") ?? "-"
        print("PadZeroKitChatTests motion zerokit \(step) size=\(log)")
        // Each: the width on screen, the chat's laid out, the canvas's laid out and presented, the drawable's; a frame
        // adds the gap to the end while following (-1: not following) and the top row.
        func entries(_ kind: String) -> [(v: [Double], top: String)] {
            log.split(separator: ";").filter { $0.hasPrefix(kind) }.compactMap { e in
                let parts = (e.split(separator: ":", maxSplits: 1).last ?? "").split(separator: "/").map(String.init)
                let v = parts.prefix(kind == "f" ? 6 : 5).compactMap { Double($0) }
                guard v.count == (kind == "f" ? 6 : 5) else { return nil }
                return (v, kind == "f" && parts.count > 6 ? parts[6...].joined(separator: "/") : "")
            }
        }
        let frames = entries("f"), ticks = entries("t")
        XCTAssertFalse(frames.isEmpty, "\(step): frames built since the size changed: \(log)")
        let off = frames.filter { abs($0.v[1] - $0.v[2]) > 1.5 || abs($0.v[4] - $0.v[2]) > 1.5 }
        XCTAssertTrue(off.isEmpty, "\(step): \(off.count) of \(frames.count) frames not built at the chat's width: \(log)")
        let late = zip(frames, frames.dropFirst()).filter { abs($1.v[0] - $0.v[2]) > 1.5 }
        XCTAssertTrue(late.isEmpty, "\(step): \(late.count) of \(frames.count - 1) frames shown at another width than laid out: \(log)")
        let shown = ticks.filter { abs($0.v[3] - $0.v[4]) > 1.5 || abs($0.v[0] - $0.v[4]) > 1.5 }
        XCTAssertTrue(shown.isEmpty, "\(step): \(shown.count) of \(ticks.count) ticks with the content at another width than the chat on screen: \(log)")
        let widths = frames.map { Int($0.v[2].rounded()) }
        XCTAssertGreaterThan(Set(widths).count, 2, "\(step): the chat laid out on the way, not only at the end: \(Set(widths).sorted())")
        XCTAssertLessThanOrEqual(abs(Double(widths.last ?? 0) - Double(width)), 1.5, "\(step): the last frame at the plate's width \(width): \(widths)")
        let following = frames.filter { $0.v[5] >= 0 }
        if following.count == frames.count {
            XCTAssertTrue(following.allSatisfy { $0.v[5] <= 1.5 }, "\(step): the end left the box: \(following.map { $0.v[5] })")
        } else {
            XCTAssertEqual(Set(frames.map(\.top)).count, 1, "\(step): the top row changed: \(frames.map(\.top))")
        }
    }

    /// The plates' motion for the chat page (Renderer Web) and ZeroKit: two plates side by side, the first maximized by
    /// a double tap on its header and restored by another, then by a pinch out and a pinch in, then a pinch given up (a
    /// small slow one: the plate goes back). Each step's time goes to the log (to find it in a screen recording of the
    /// run). The ZeroKit plate lays out live: in each motion every frame is laid out at the plate's size as drawn
    /// (`checkFramesFollow`). Pictures: motion-<web|zerokit>-<step>.
    func testPlatesFollowTheirMotionEveryFrame() throws {
        continueAfterFailure = true
        for zk in [false, true] {
            let renderer = zk ? "zerokit" : "web"
            open(dark: false, plates: 2, zeroKit: zk)
            if app.buttons["Hide Sidebar"].exists { app.buttons["Hide Sidebar"].tap(); sleep(2) }
            let first = { zk ? self.chats().first : self.pages().first }
            // Each: the step, whether the plate ends at another size, the action.
            let steps: [(String, Bool, (XCUIElement) -> Void)] = [
                ("maximize", true, { c in self.header(over: c.frame)?.doubleTap() }),
                ("restore", true, { c in self.header(over: c.frame)?.doubleTap() }),
                ("pinch-out", true, { c in c.pinch(withScale: 3, velocity: 2) }),
                ("pinch-in", true, { c in c.pinch(withScale: 0.35, velocity: -2) }),
                ("pinch-given-up", false, { c in c.pinch(withScale: 1.25, velocity: 0.3) }),
            ]
            for (step, changes, act) in steps {
                guard let c = first() else { XCTFail("\(renderer) \(step): the first plate"); continue }
                let from = c.frame
                print(String(format: "PadZeroKitChatTests motion %@ %@ at %.3f from %@", renderer, step, Date().timeIntervalSince1970, "\(from)"))
                act(c)
                sleep(2)
                let to = first()?.frame ?? .zero
                print("PadZeroKitChatTests motion \(renderer) \(step) to \(to)")
                let moved = abs(to.width - from.width) + abs(to.height - from.height)
                if changes {
                    XCTAssertGreaterThan(moved, 100, "\(renderer) \(step): \(from) -> \(to)")
                } else {
                    XCTAssertLessThan(moved, 2, "\(renderer) \(step): back where it was: \(from) -> \(to)")
                }
                if zk, let now = first() { checkFramesFollow(now, step, width: now.frame.width) }
                shot("motion-\(renderer)-\(step)")
            }
            app.terminate()
        }
    }
}
