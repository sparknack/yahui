import UIKit
import XCTest

// A row's agent coins as a touch target, on the debug build's made-up fleet (YAHUI_UITEST_DEMO, DemoClient; with
// YAHUI_UITEST_DEMO_DONE meadow has two agents, Compaction waiting on the user and Scratch done, and kingfish one, done):
// a tap on the coins puts up the menu of their agents, those that ask for the user first (one item for one agent), and a
// pick goes to that agent's pane; a tap on the row's title still opens the workspace. The row's long-press menu lists the
// same agents first. The coins stay drawn in their row while the list scrolls with their menu open and after it closes.
// iPad (the sidebar beside the window) and iPhone (the All tab). Pictures (YAHUI_SHOTS: coins-*.png; YAHUI_THEME=dark:
// the dark ones).

final class HomeCoinsTests: XCTestCase {
    let env = ProcessInfo.processInfo.environment
    var app: XCUIApplication!
    var pad: Bool { UIDevice.current.userInterfaceIdiom == .pad }
    var theme: String { env["YAHUI_THEME"] ?? "light" }

    override func setUpWithError() throws {
        continueAfterFailure = false
        app = XCUIApplication()
        if pad { XCUIDevice.shared.orientation = .landscapeLeft }
    }

    func launch(_ extra: [String] = []) {
        app.launchArguments = ["-YahuiReset", "-appearanceTheme", theme] + extra
        app.launchEnvironment["YAHUI_UITEST_DEMO"] = "1"
        app.launchEnvironment["YAHUI_UITEST_DEMO_DONE"] = "1"
        app.launch()
        if pad {
            let all = el("sidebar.tab.all")
            if !all.waitForExistence(timeout: 20), app.buttons["Show Sidebar"].exists { app.buttons["Show Sidebar"].tap() }
            wait(all, 10, "the sidebar's chips")
        }
    }

    func shot(_ name: String) {
        guard let dir = env["YAHUI_SHOTS"] else { return }
        try? XCUIScreen.main.screenshot().pngRepresentation.write(to: URL(fileURLWithPath: dir).appendingPathComponent(name + "-\(theme).png"))
    }

    func el(_ id: String) -> XCUIElement { app.descendants(matching: .any).matching(identifier: id).firstMatch }

    @discardableResult
    func wait(_ e: XCUIElement, _ t: TimeInterval = 15, _ what: String = "", file: StaticString = #filePath, line: UInt = #line) -> XCUIElement {
        if !e.waitForExistence(timeout: t) { print("COINSTREE \(app.debugDescription.prefix(12000))") }
        XCTAssertTrue(e.exists, "missing \(what.isEmpty ? e.description : what)", file: file, line: line)
        return e
    }

    func waitFor(_ t: TimeInterval = 10, _ cond: () -> Bool) -> Bool {
        let end = Date().addingTimeInterval(t)
        while Date() < end { if cond() { return true }; RunLoop.current.run(until: Date().addingTimeInterval(0.25)) }
        return cond()
    }

    /// The coins on the line of the row `title`.
    func coins(of title: String) -> XCUIElement? {
        let row = el("home.row.\(title)").frame
        return app.descendants(matching: .any).matching(identifier: "home.coins").allElementsBoundByIndex
            .first { $0.frame.midY > row.minY && $0.frame.midY < row.maxY }
    }

    /// An agent's item in a menu of agents (the coins' or the row's long-press menu).
    func item(_ name: String) -> XCUIElement { el("home.agent.\(name)") }

    /// The titles marked selected (a focused plate's title).
    var selectedTitles: [String] {
        app.staticTexts.matching(NSPredicate(format: "selected == true")).allElementsBoundByIndex.filter { $0.exists }.map { $0.label }
    }

    /// A tap on the row `title` away from its coins: on its title.
    func tapTitle(_ title: String) {
        let row = el("home.row.\(title)").frame
        app.coordinate(withNormalizedOffset: .zero).withOffset(CGVector(dx: row.minX + 70, dy: row.midY)).tap()
    }

    /// The stack's target: the stack's width but at least 44 pt, the row's height, at its trailing end.
    func checkTarget(_ stack: XCUIElement, row title: String, file: StaticString = #filePath, line: UInt = #line) {
        let row = el("home.row.\(title)").frame
        print("COINS target \(stack.frame) row \(row)")
        XCTAssertGreaterThanOrEqual(stack.frame.width, 44, "at least 44 pt wide", file: file, line: line)
        XCTAssertGreaterThanOrEqual(stack.frame.height, row.height - 1, "the row's height", file: file, line: line)
        XCTAssertGreaterThan(stack.frame.minX, row.midX, "at the row's trailing end", file: file, line: line)
    }

    /// The screen's pixels in `rect` (points, the interface's own), drawn at 2 pixels per point as RGBA. A landscape
    /// interface's screenshot is stored upright, its top along the picture's right edge.
    func pixels(_ rect: CGRect, _ name: String) -> [UInt8] {
        let screen = app.frame
        guard let cg = XCUIScreen.main.screenshot().image.cgImage else { XCTFail("no screenshot"); return [] }
        let turned = (cg.width > cg.height) != (screen.width > screen.height)
        let s = CGFloat(turned ? cg.height : cg.width) / screen.width
        let source = turned
            ? CGRect(x: (screen.height - rect.maxY) * s, y: rect.minX * s, width: rect.height * s, height: rect.width * s)
            : CGRect(x: rect.minX * s, y: rect.minY * s, width: rect.width * s, height: rect.height * s)
        guard let part = cg.cropping(to: source.integral) else { XCTFail("\(rect) off the screen \(screen)"); return [] }
        let (w, h) = (Int(source.width / s * 2), Int(source.height / s * 2))
        var bytes = [UInt8](repeating: 0, count: w * h * 4)
        bytes.withUnsafeMutableBytes { b in
            let ctx = CGContext(data: b.baseAddress, width: w, height: h, bitsPerComponent: 8, bytesPerRow: w * 4,
                                space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)
            ctx?.draw(part, in: CGRect(x: 0, y: 0, width: w, height: h))
        }
        if let dir = env["YAHUI_SHOTS"] {
            try? UIImage(cgImage: part).pngData()?.write(to: URL(fileURLWithPath: dir).appendingPathComponent("\(name)-\(theme).png"))
        }
        return bytes
    }

    /// Where the row `title` draws its coins: the trailing end of the coins' target, on its middle.
    func coinsPlace(of title: String) throws -> CGRect {
        let c = try XCTUnwrap(coins(of: title), "\(title)'s coins").frame
        return CGRect(x: c.maxX - 48, y: c.midY - 15, width: 48, height: 30)
    }

    /// The mean difference of two pictures of the same size, per channel (0–255).
    func difference(_ a: [UInt8], _ b: [UInt8]) -> Double {
        guard a.count == b.count, !a.isEmpty else { return 255 }
        return Double(zip(a, b).reduce(0) { $0 + abs(Int($1.0) - Int($1.1)) }) / Double(a.count)
    }

    /// How far a picture's pixels lie from its mean, per channel: a plain ground is near 0, coins on it are not.
    func spread(_ a: [UInt8]) -> Double {
        guard !a.isEmpty else { return 0 }
        let mean = Double(a.reduce(0) { $0 + Int($1) }) / Double(a.count)
        return a.reduce(0) { $0 + abs(Double($1) - mean) } / Double(a.count)
    }

    /// The row `title`'s coins drawn at its coins' place as they were in `before`.
    func checkCoinsInRow(_ title: String, like before: [UInt8], _ name: String, file: StaticString = #filePath, line: UInt = #line) throws {
        let place = try coinsPlace(of: title)
        let now = pixels(place, name)
        let d = difference(before, now)
        print("COINS \(name) place \(place) difference \(d) spread \(spread(now))")
        XCTAssertLessThan(d, 12, "\(title)'s coins drawn in its row at \(place) (\(name))", file: file, line: line)
    }

    /// The open menu's frame: its items'.
    var menuFrame: CGRect { item("Compaction").frame.union(item("Scratch").frame) }

    /// A point of the list beside the row at `row` and off the open menu: under the row when the menu stands over it,
    /// else over it.
    func offMenu(_ row: CGRect) -> CGPoint {
        CGPoint(x: row.minX + 40, y: menuFrame.midY < row.midY ? row.maxY + 24 : row.minY - 24)
    }

    /// meadow's coins' menu open, the list dragged from off the menu: the menu closes and the list moves; at rest the
    /// coins are drawn in meadow's row as they were before the menu. Then the menu open again and a tap outside it:
    /// closed, the coins in the row. A large text size, so the list is taller than its room.
    func test3CoinsStayInTheirRowWhenTheListScrolls() throws {
        launch(["-UIPreferredContentSizeCategoryName", "UICTContentSizeCategoryAccessibilityXXXL"])
        let row = wait(el("home.row.meadow"), 20, "meadow")
        XCTAssertTrue(waitFor(5) { row.isHittable }, "meadow in view")
        sleep(1)
        let start = row.frame
        let before = pixels(try coinsPlace(of: "meadow"), "coins-scroll-0-rest")
        XCTAssertGreaterThan(spread(before), 10, "meadow's coins drawn at rest")
        shot("coins-scroll-0")

        try XCTUnwrap(coins(of: "meadow")).tap()
        wait(item("Compaction"), 5, "the coins' menu")
        wait(item("Scratch"), 2, "the coins' menu")
        let from = offMenu(start)
        print("COINS menu \(menuFrame) row \(start) drag from \(from)")
        let at = { (y: CGFloat) in self.app.coordinate(withNormalizedOffset: .zero).withOffset(CGVector(dx: from.x, dy: y)) }
        // The list dragged up with the menu open (to its end), the finger held still for a moment, then it lets go.
        at(from.y).press(forDuration: 0.05, thenDragTo: at(from.y - 240), withVelocity: XCUIGestureVelocity(600),
                         thenHoldForDuration: 0.5)
        XCTAssertTrue(waitFor(5) { !self.item("Compaction").exists }, "the menu closed by the scroll")
        sleep(2)
        shot("coins-scroll-2")
        let moved = row.frame
        print("COINS row \(start) -> \(moved)")
        XCTAssertGreaterThan(abs(moved.midY - start.midY), 30, "the list scrolled: \(start) -> \(moved)")
        try checkCoinsInRow("meadow", like: before, "coins-scroll-2-rest")

        // The menu again, closed by a tap outside it: on iPad in the window beside the sidebar, on iPhone in the list
        // beside the row.
        try XCTUnwrap(coins(of: "meadow")).tap()
        wait(item("Compaction"), 5, "the coins' menu again")
        wait(item("Scratch"), 2, "the coins' menu again")
        let outside = pad ? CGPoint(x: app.frame.maxX - 120, y: app.frame.midY) : offMenu(moved)
        app.coordinate(withNormalizedOffset: .zero).withOffset(CGVector(dx: outside.x, dy: outside.y)).tap()
        XCTAssertTrue(waitFor(5) { !self.item("Compaction").exists }, "the menu closed by the tap outside")
        sleep(2)
        shot("coins-scroll-3")
        try checkCoinsInRow("meadow", like: before, "coins-scroll-3-rest")
    }

    /// iPad: meadow's two coins put up the menu, Compaction (waiting) over Scratch (done); Scratch picked shows meadow's
    /// notes tab in the window with Scratch focused. kingfish's one coin puts up a menu of its one agent, and its pick
    /// goes there; a tap on a row's title opens its workspace with no menu; the long-press menu has the agents first, and
    /// its pick goes there too.
    func test1PadCoinsMenu() throws {
        try XCTSkipIf(!pad, "iPad only")
        launch()
        wait(el("home.row.meadow"), 15, "meadow in the sidebar")
        // The title: the workspace, no menu.
        tapTitle("meadow")
        XCTAssertTrue(waitFor(10) { self.el("tab.capsule.m-studio-w4-t0").exists }, "the title opens meadow")
        XCTAssertFalse(item("Compaction").waitForExistence(timeout: 2), "no menu from the title")

        let stack = try XCTUnwrap(coins(of: "meadow"), "meadow's coins")
        checkTarget(stack, row: "meadow")
        stack.tap()
        let first = wait(item("Compaction"), 5, "the menu: the waiting agent")
        let second = wait(item("Scratch"), 2, "the menu: the done agent")
        XCTAssertLessThan(first.frame.midY, second.frame.midY, "the agent that asks for the user first")
        shot("coins-pad-menu")
        second.tap()
        let notes = el("tab.capsule.m-studio-w4-t2")
        XCTAssertTrue(waitFor(10) { notes.exists && notes.isSelected }, "the window on meadow's notes tab")
        XCTAssertTrue(waitFor(5) { self.selectedTitles.contains("Scratch") }, "Scratch's pane focused: \(selectedTitles)")
        XCTAssertFalse(item("Compaction").exists, "the menu gone")

        // One coin: a menu of its one agent too.
        let king = try XCTUnwrap(coins(of: "kingfish"), "kingfish's coin")
        checkTarget(king, row: "kingfish")
        king.tap()
        let only = wait(item("Untitled"), 5, "the menu of kingfish's one agent")
        XCTAssertFalse(el("tab.capsule.m-build-w1-t0").exists, "the tap alone does not go to kingfish")
        only.tap()
        XCTAssertTrue(waitFor(10) { self.el("tab.capsule.m-build-w1-t0").exists }, "the window shows kingfish")
        XCTAssertFalse(item("Untitled").exists, "the menu gone")

        // The long-press menu: the agents first, the same pick.
        el("home.row.meadow").press(forDuration: 1.2)
        let agent = wait(item("Compaction"), 5, "the waiting agent in the long-press menu")
        sleep(1)
        shot("coins-pad-longpress")
        agent.tap()
        let bench = el("tab.capsule.m-studio-w4-t0")
        XCTAssertTrue(waitFor(10) { bench.exists && bench.isSelected }, "the window on meadow's bench tab")
        XCTAssertTrue(waitFor(5) { self.selectedTitles.contains("Compaction") }, "Compaction's pane focused: \(selectedTitles)")
    }

    /// iPhone: meadow's coins put up the menu; Scratch picked pushes meadow's screen at notes, Scratch shown; kingfish's
    /// one coin puts up a menu of its one agent, and its pick pushes kingfish's screen; the long-press menu has the agents
    /// first.
    func test2PhoneCoinsMenu() throws {
        try XCTSkipIf(pad, "iPhone only")
        launch()
        wait(el("home.row.meadow"), 20, "meadow in All")
        let stack = try XCTUnwrap(coins(of: "meadow"), "meadow's coins")
        checkTarget(stack, row: "meadow")
        stack.tap()
        let first = wait(item("Compaction"), 5, "the menu: the waiting agent")
        let second = wait(item("Scratch"), 2, "the menu: the done agent")
        XCTAssertLessThan(first.frame.midY, second.frame.midY, "the agent that asks for the user first")
        shot("coins-phone-menu")
        second.tap()
        let capsule = wait(el("pane.tabCapsule"), 10, "meadow's pane screen")
        XCTAssertTrue(waitFor(5) { (capsule.value as? String) == "notes" }, "on notes: \(capsule.value ?? "-")")
        XCTAssertTrue(capsule.label.hasPrefix("Scratch"), "at Scratch's pane: \(capsule.label)")
        el("pane.back").tap()
        XCTAssertTrue(waitFor(10) { self.app.onHome }, "Home")

        // One coin: a menu of its one agent too.
        let kingRow = wait(el("home.row.kingfish"), 5, "kingfish in All")
        for _ in 0..<4 where !kingRow.isHittable { app.swipeUp() }
        let king = try XCTUnwrap(coins(of: "kingfish"), "kingfish's coin")
        checkTarget(king, row: "kingfish")
        king.tap()
        let only = wait(item("Untitled"), 5, "the menu of kingfish's one agent")
        XCTAssertFalse(el("pane.tabCapsule").exists, "the tap alone does not go to kingfish")
        only.tap()
        let kingCapsule = wait(el("pane.tabCapsule"), 10, "kingfish's pane screen")
        XCTAssertTrue(waitFor(5) { (kingCapsule.value as? String) == "1" }, "on kingfish's tab: \(kingCapsule.value ?? "-")")
        el("pane.back").tap()
        XCTAssertTrue(waitFor(10) { self.app.onHome }, "Home")
        for _ in 0..<4 where !el("home.row.meadow").isHittable { app.swipeDown() }

        el("home.row.meadow").press(forDuration: 1.2)
        wait(item("Compaction"), 5, "the waiting agent in the long-press menu")
        sleep(1)
        shot("coins-phone-longpress")
    }
}
