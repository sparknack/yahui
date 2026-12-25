import UIKit
import XCTest

// The pane screen on an iPhone whose system keeps its bar on a side of the screen (Home's tab bar stands upright
// there, beside the content): the back circle and the pane button stand in that bar's room, back over the pane
// button, and the tab capsule has the top row to itself; each keeps what it does in the top row of another iPhone:
// the tap (back; the pane menu), the pane button's drag (the switcher follows the finger once it is in the
// content, and is gone again back in the bar), the capsule's swipe and its pull down. On the debug build's made-up
// fleet (YAHUI_UITEST_DEMO). Skipped where the tab bar lies along the bottom.

final class SideBarPaneScreenTests: XCTestCase {
    let env = ProcessInfo.processInfo.environment
    var app: XCUIApplication!
    /// The column of Home's tabs, measured before a pane screen covers it.
    var bar = CGRect.zero

    override func setUpWithError() throws {
        try XCTSkipIf(UIDevice.current.userInterfaceIdiom == .pad, "iPhone only")
        continueAfterFailure = false
        app = XCUIApplication()
    }

    func launch() throws {
        app.launchArguments = ["-YahuiReset", "-appearanceTheme", "light"]
        app.launchEnvironment["YAHUI_UITEST_DEMO"] = "1"
        app.launch()
        // Home's tabs: side by side along the bottom, or one over the other in the system's bar on a side.
        let all = app.homeTabButton("All"), machines = app.homeTabButton("Machines")
        try XCTSkipUnless(all.waitForExistence(timeout: 15) && machines.waitForExistence(timeout: 5), "the window is wide: no tab bar")
        try XCTSkipUnless(abs(all.frame.midX - machines.frame.midX) < 1 && machines.frame.minY > all.frame.midY,
                          "the tab bar lies along the bottom: no bar on a side (\(all.frame), \(machines.frame))")
        bar = all.frame.union(machines.frame)
    }

    func shot(_ name: String) {
        guard let dir = env["YAHUI_SHOTS"] else { return }
        try? XCUIScreen.main.screenshot().pngRepresentation.write(to: URL(fileURLWithPath: dir).appendingPathComponent(name + ".png"))
    }

    func el(_ id: String) -> XCUIElement { app.descendants(matching: .any).matching(identifier: id).firstMatch }

    @discardableResult
    func wait(_ e: XCUIElement, _ t: TimeInterval = 15, _ what: String = "") -> XCUIElement {
        XCTAssertTrue(e.waitForExistence(timeout: t), "missing \(what.isEmpty ? e.description : what)")
        return e
    }

    func waitFor(_ t: TimeInterval = 15, _ cond: () -> Bool) -> Bool {
        let end = Date().addingTimeInterval(t)
        while Date() < end { if cond() { return true }; RunLoop.current.run(until: Date().addingTimeInterval(0.2)) }
        return cond()
    }

    func point(_ x: CGFloat, _ y: CGFloat) -> XCUICoordinate {
        app.coordinate(withNormalizedOffset: .zero).withOffset(CGVector(dx: x, dy: y))
    }

    func screen(_ p: CGPoint) -> CGPoint { point(p.x, p.y).screenPoint }
    var window: CGRect { app.windows.firstMatch.frame }
    func tabTitle() -> String { el("pane.tabCapsule").value as? String ?? "" }

    /// The pane screen's debug state (`pane.pagerState`): `name=value` words.
    func debugState(_ name: String) -> String {
        let v = el("pane.pagerState").value as? String ?? ""
        return v.split(separator: " ").first { $0.hasPrefix(name + "=") }.map { String($0.dropFirst(name.count + 1)) } ?? ""
    }

    /// The pull's phase once `reached` holds for it while the finger of `touch` is down, else as it was when it lifted.
    func pull(_ touch: TouchPath.Running, until reached: (String) -> Bool) -> String {
        var s = debugState("pull")
        while !reached(s), !touch.done {
            RunLoop.current.run(until: Date().addingTimeInterval(0.05))
            s = debugState("pull")
        }
        return s
    }

    /// meadow's pane screen at its first tab (bench), from Home's list.
    @discardableResult
    func openMeadow() -> XCUIElement {
        let row = el("home.row.meadow").waitForExistence(timeout: 10) ? el("home.row.meadow") : el("home.row.Compaction")
        wait(row, 10, "meadow's row").tap()
        let capsule = wait(el("pane.tabCapsule"), 10, "the pane screen")
        XCTAssertTrue(waitFor(5) { self.tabTitle() == "bench" }, "bench: \(tabTitle())")
        return capsule
    }

    /// The two buttons stand in the bar's column beside the content, back over the pane button, clear of the tab
    /// capsule's row; the capsule's strip runs the content's width. A tap on each does what it does in the top row.
    func test1TheButtonsStandInTheBarOnTheSide() throws {
        try launch()
        let capsule = openMeadow().frame
        let back = wait(el("pane.back"), 5, "Back").frame
        let map = wait(el("pane.map"), 5, "the pane button").frame
        shot("sidebar-1-pane-screen")
        for (name, f) in [("back", back), ("the pane button", map)] {
            XCTAssertGreaterThanOrEqual(f.minX, bar.minX - 8, "\(name) in the bar's column: \(f), Home's tabs \(bar)")
            XCTAssertLessThanOrEqual(f.maxX, window.maxX, "\(name) on screen: \(f)")
            XCTAssertGreaterThanOrEqual(f.minX, capsule.maxX, "\(name) beside the tab capsule's row, not on it: \(f), \(capsule)")
            XCTAssertEqual(f.width, 44, accuracy: 0.5, "\(name): \(f)")
            XCTAssertEqual(f.height, 44, accuracy: 0.5, "\(name): \(f)")
        }
        XCTAssertEqual(back.midX, map.midX, accuracy: 0.5, "one column: \(back), \(map)")
        XCTAssertGreaterThanOrEqual(map.minY, back.maxY, "back over the pane button: \(back), \(map)")
        XCTAssertLessThanOrEqual(map.minY - back.maxY, 16, "next to each other: \(back), \(map)")
        // The content's width is the window's less the bar's column.
        XCTAssertGreaterThan(capsule.width, bar.minX - 40, "the capsule's strip runs the content's width: \(capsule)")

        // The pane button's tap: the pane menu, beside the button; Switch Pane… opens the switcher.
        el("pane.map").tap()
        let menu = wait(el("pane.menu"), 5, "the pane menu").frame
        XCTAssertLessThanOrEqual(menu.maxX, map.minX, "the menu in the content, beside the button: \(menu), \(map)")
        shot("sidebar-1-pane-menu")
        wait(el("pane.menu.switchPane"), 5, "Switch Pane…").tap()
        wait(el("switcher.done"), 5, "the pane switcher").tap()
        XCTAssertTrue(waitFor(3) { !self.el("switcher.done").exists }, "the switcher closed")

        // The capsule's swipe and its tap.
        let c = el("pane.tabCapsule")
        c.coordinate(withNormalizedOffset: CGVector(dx: 0.7, dy: 0.5))
            .press(forDuration: 0.05, thenDragTo: c.coordinate(withNormalizedOffset: CGVector(dx: 0.2, dy: 0.5)), withVelocity: 1200, thenHoldForDuration: 0)
        XCTAssertTrue(waitFor(5) { self.tabTitle() == "logs" }, "a swipe on the capsule: the next tab: \(tabTitle())")
        c.tap()
        wait(el("tablist"), 5, "the tab list")
        wait(el("tablist.bench"), 5, "bench's row").tap()
        XCTAssertTrue(waitFor(5) { self.tabTitle() == "bench" && !self.el("tablist").exists }, "bench again: \(tabTitle())")

        // Back: Home, and the bar on the side has Home's own buttons only, each time.
        for round in 1...2 {
            el("pane.back").tap()
            XCTAssertTrue(waitFor(10) { self.app.onHome && !self.el("pane.tabCapsule").exists }, "Home")
            sleep(2)
            XCTAssertFalse(app.buttons["BackButton"].exists, "no back button left in the bar on Home's first screen (round \(round))")
            guard round == 1 else { break }
            // A sheet over Home and away again lays the bar out anew: still none.
            app.showHomeTab("Settings")
            app.closeSettings()
            sleep(2)
            XCTAssertFalse(app.buttons["BackButton"].exists, "no back button in the bar after a sheet over Home")
            app.showHomeTab("Needs you")
            openMeadow()
        }
    }

    /// One press on the pane button: out into the content, the switcher open; back onto the button, closed; up the
    /// bar over the back circle to the status marks and down the bar under the button, still closed; let go there:
    /// no switcher, no menu, nothing asked for. Then out into the content again and let go beside the tiles: the
    /// switcher stays.
    func test2ThePaneButtonsDragLeavesTheBarForTheContent() throws {
        try launch()
        openMeadow()
        let map = wait(el("pane.map"), 5, "the pane button").frame
        let back = wait(el("pane.back"), 5, "Back").frame
        let start = CGPoint(x: map.midX, y: map.midY)
        let inContent = CGPoint(x: bar.minX - 160, y: start.y)
        let upTheBar = CGPoint(x: start.x, y: back.minY - 60)
        let downTheBar = CGPoint(x: start.x, y: map.maxY + 160)
        let last = debugState("last")

        var path = TouchPath(down: screen(start), hold: 0.1)
        path.move(to: screen(inContent), speed: 400, rest: 1.2)
        let touch = try path.start(in: app)
        XCTAssertEqual(pull(touch) { $0 == "open" }, "open", "out into the content: the switcher")
        try touch.wait()
        XCTAssertTrue(waitFor(3) { self.debugState("pull") == "none" }, "the pull ended")

        // Let go on the pane's tile: the switcher took it (the same pane) and closed. Again, staying down.
        _ = waitFor(3) { !self.el("switcher.done").exists }
        var round = TouchPath(down: screen(start), hold: 0.1)
        round.move(to: screen(inContent), speed: 400, rest: 0.8)
        round.move(to: screen(start), speed: 400, rest: 0.8)
        round.move(to: screen(upTheBar), speed: 300, rest: 1.0)
        round.move(to: screen(downTheBar), speed: 300, rest: 1.0)
        let touch2 = try round.start(in: app)
        XCTAssertEqual(pull(touch2) { $0 == "open" }, "open", "out into the content")
        XCTAssertEqual(pull(touch2) { $0 == "closed" }, "closed", "back on the button")
        var later: Set<String> = []
        while !touch2.done {
            later.insert(debugState("pull"))
            RunLoop.current.run(until: Date().addingTimeInterval(0.05))
        }
        try touch2.wait()
        XCTAssertFalse(later.contains("open"), "up and down the bar: never open again: \(later)")
        XCTAssertTrue(waitFor(3) { self.debugState("pull") == "none" && !self.el("switcher.done").exists }, "let go in the bar: no switcher")
        XCTAssertFalse(el("pane.menu").exists, "and no pane menu")
        XCTAssertEqual(debugState("last"), last, "nothing asked for")
        XCTAssertEqual(tabTitle(), "bench", "the same tab")

        // Out under the tiles and let go: the switcher stays, its panel in the content beside the bar.
        var out = TouchPath(down: screen(start), hold: 0.1)
        out.move(to: screen(CGPoint(x: bar.minX - 160, y: window.maxY - 60)), speed: 400, rest: 0.6)
        let touch3 = try out.start(in: app)
        try touch3.wait()
        wait(el("switcher.done"), 5, "the switcher stays")
        shot("sidebar-2-switcher")
        XCTAssertLessThan(el("switcher.done").frame.maxX, map.minX, "the switcher in the content: \(el("switcher.done").frame)")
        el("switcher.done").tap()
    }
}
