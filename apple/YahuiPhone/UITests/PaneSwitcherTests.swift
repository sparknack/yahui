import UIKit
import XCTest

// The pane switcher on the debug build's made-up fleet (YAHUI_UITEST_DEMO, DemoClient: no hub; commands are
// submitted and fail, the debug state names the last one): the long-press menu on a pane's tile, the
// recent workspaces under the layout (one column, or the workspace's group beside it), a capsule tapped
// or let go on from the pane button, and the keyboard put away when the switcher opens.
// meadow (studio) and carousel (build-box) are in the group Release; kingfish (build-box, a chat pane) in Lab.

final class PaneSwitcherTests: XCTestCase {
    let env = ProcessInfo.processInfo.environment
    var app: XCUIApplication!

    override func setUpWithError() throws {
        try XCTSkipIf(UIDevice.current.userInterfaceIdiom == .pad, "iPhone only")
        continueAfterFailure = false
        app = XCUIApplication()
    }

    func launch() {
        app.launchArguments = ["-YahuiReset", "-appearanceTheme", "light"]
        app.launchEnvironment["YAHUI_UITEST_DEMO"] = "1"
        app.launch()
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

    var window: CGRect { app.windows.firstMatch.frame }
    func tabTitle() -> String { el("pane.tabCapsule").value as? String ?? "" }

    func debugState(_ name: String) -> String {
        let v = el("pane.pagerState").value as? String ?? ""
        return v.split(separator: " ").first { $0.hasPrefix(name + "=") }.map { String($0.dropFirst(name.count + 1)) } ?? ""
    }

    func openSwitcher() {
        wait(el("pane.map"), 10, "the pane button").tap()
        wait(el("pane.menu.switchPane"), 5, "Switch Pane…").tap()
        wait(el("switcher.done"), 5, "the pane switcher")
    }

    func back() {
        wait(el("pane.back"), 5, "Back").tap()
        XCTAssertTrue(waitFor(10) { self.app.onHome }, "Home")
    }

    /// meadow from its Needs-you row (bench, Compaction's tab).
    func openMeadow() {
        app.showHomeTab("Needs you")
        wait(el("home.row.Compaction · bench"), 15, "bench's Needs-you row").tap()
        wait(el("pane.tabCapsule"), 10, "meadow's pane screen")
        XCTAssertTrue(waitFor(5) { self.tabTitle() == "bench" }, "bench: \(tabTitle())")
    }

    /// A long press on a tile: Show Terminal / Show Chat and the pane's Split Right, Split Down, Rename Pane…,
    /// Close Pane; Rename Pane… asks for that pane's name; a tap on the tile still switches.
    func test1LongPressMenu() {
        launch()
        openMeadow()
        openSwitcher()
        let tile = wait(el("switcher.tile.Compaction"), 5, "Compaction's tile")
        tile.press(forDuration: 1.0)
        for title in ["Split Right", "Split Down", "Rename Pane…", "Close Pane"] {
            wait(app.buttons[title], 5, "\(title) in the long-press menu")
        }
        XCTAssertTrue(app.buttons["Split Right"].frame.minY < app.buttons["Close Pane"].frame.minY, "Close Pane last")
        shot("switcher-1-long-press")
        app.buttons["Rename Pane…"].tap()
        let alert = wait(app.alerts.firstMatch, 5, "the rename alert")
        XCTAssertEqual(alert.textFields.firstMatch.value as? String, "Compaction", "the long-pressed pane's title")
        XCTAssertFalse(el("switcher.done").exists, "the switcher closed")
        alert.buttons["Cancel"].tap()
        XCTAssertTrue(waitFor(3) { !self.app.alerts.firstMatch.exists })
        // Close Pane: the pane menu's own flow (a confirmation, or the command).
        openSwitcher()
        wait(el("switcher.tile.Compaction"), 5).press(forDuration: 1.0)
        wait(app.buttons["Close Pane"], 5).tap()
        XCTAssertTrue(waitFor(5) { self.app.alerts.firstMatch.exists || self.debugState("last").hasPrefix("pane.close") || self.debugState("last").hasPrefix("tab.close") },
                      "Close Pane asked for a confirmation or the close: \(debugState("last"))")
        if app.alerts.firstMatch.exists { app.alerts.firstMatch.buttons["Cancel"].tap() }
        // A tap on the tile switches (and closes the switcher).
        openSwitcher()
        el("switcher.tile.Compaction").tap()
        XCTAssertTrue(waitFor(3) { !self.el("switcher.done").exists }, "a tap switches and closes")
    }

    /// The recent capsules: one column outside any group; in a group, the group's column beside it. A tap on a
    /// capsule opens that workspace on the pane it showed last, without Home in between.
    func test2RecentCapsules() {
        launch()
        // sensors is not reachable; kingfish (Lab), carousel (Release), then meadow (Release).
        app.showHomeTab("Machines")
        wait(el("home.row.kingfish"), 15, "kingfish").tap()
        wait(el("pane.tabCapsule"), 10)
        back()
        app.showHomeTab("Groups")
        if el("groups.pick.Release").waitForExistence(timeout: 3) { el("groups.pick.Release").tap() }
        wait(el("home.row.carousel"), 10, "Release's carousel").tap()
        wait(el("pane.tabCapsule"), 10)
        back()
        openMeadow()
        openSwitcher()
        let all = wait(el("switcher.recent.all"), 5, "the recent column")
        let group = wait(el("switcher.recent.group"), 5, "Release's column (meadow is in Release)")
        XCTAssertLessThan(all.frame.maxX, group.frame.minX + 1, "Recent on the left, the group on the right")
        let carousel = wait(el("switcher.recent.all.carousel"), 5, "carousel under Recent")
        XCTAssertTrue(el("switcher.recent.all.kingfish").exists, "kingfish under Recent")
        XCTAssertTrue(el("switcher.recent.group.carousel").exists, "carousel under Release")
        XCTAssertFalse(el("switcher.recent.group.kingfish").exists, "kingfish is not in Release")
        XCTAssertFalse(el("switcher.recent.all.meadow").exists, "not the current workspace")
        XCTAssertLessThan(carousel.frame.minY, el("switcher.recent.all.kingfish").frame.minY, "most recent first")
        shot("switcher-2-recents-two-columns")
        // A capsule: its workspace at once, Home not shown on the way.
        el("switcher.recent.all.kingfish").tap()
        XCTAssertTrue(waitFor(5) { self.tabTitle() == "1" && !self.el("switcher.done").exists }, "kingfish: \(tabTitle())")
        XCTAssertFalse(app.onHome, "not through Home")
        // kingfish is in Lab, where nothing else was visited: Lab's column empty, Recent with meadow first.
        openSwitcher()
        wait(el("switcher.recent.all.meadow"), 5, "meadow, now the most recent")
        shot("switcher-2-recents-kingfish")
        // Back from the workspace opened in place: where the replaced one led (Needs you's list).
        el("switcher.done").tap()
        back()
        XCTAssertTrue(el("home.row.Compaction · bench").waitForExistence(timeout: 5), "Needs you's list")
    }

    /// From the pane button, drag onto a recent capsule and let go: that workspace. The keyboard goes when the
    /// switcher opens, by the drag or from the menu.
    func test3DragToCapsuleAndKeyboard() {
        launch()
        openMeadow()
        back()
        app.showHomeTab("Machines")
        wait(el("home.row.kingfish"), 15, "kingfish").tap()
        let field = wait(el("composer.field"), 15, "kingfish's message box")
        field.tap()
        wait(app.keyboards.firstMatch, 10, "the keyboard")
        // The menu's Switch Pane…: the keyboard goes.
        openSwitcher()
        XCTAssertTrue(waitFor(5) { !self.app.keyboards.firstMatch.exists }, "the keyboard put away (menu)")
        let meadow = wait(el("switcher.recent.all.meadow"), 5, "meadow's capsule").frame
        el("switcher.done").tap()
        // A drag from the pane button: the keyboard goes as the switcher comes; letting go on meadow opens it.
        field.tap()
        wait(app.keyboards.firstMatch, 10, "the keyboard again")
        let from = el("pane.map").coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5))
        from.press(forDuration: 0.1, thenDragTo: point(window.midX, window.maxY - 60), withVelocity: .slow, thenHoldForDuration: 0.3)
        XCTAssertTrue(el("switcher.done").waitForExistence(timeout: 3), "let go beside: the switcher stays")
        XCTAssertTrue(waitFor(5) { !self.app.keyboards.firstMatch.exists }, "the keyboard put away (drag)")
        el("switcher.done").tap()
        from.press(forDuration: 0.1, thenDragTo: point(meadow.midX, meadow.midY), withVelocity: .slow, thenHoldForDuration: 0.4)
        XCTAssertTrue(waitFor(5) { self.tabTitle() == "bench" }, "let go on meadow: meadow (\(tabTitle()))")
        XCTAssertFalse(el("switcher.done").exists, "and the switcher closed")
    }
}
