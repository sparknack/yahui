import UIKit
import XCTest

// The pane screen on the debug build's made-up fleet (YAHUI_UITEST_DEMO, DemoClient: no hub; its
// commands are submitted and fail, the debug state names the last one): the tab list's "+" and its
// press-drag-release from the tab capsule, Rename Pane / Rename Tab in the pane menu, the system's
// interactive pop from the screen's left edge, quick swipes on the tab capsule, and Home's tab bar on
// the way back. meadow on studio has five tabs: bench (an agent waiting: a Needs-you row), logs, notes, deploy, docs.

final class PaneScreenTests: XCTestCase {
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

    /// The pane screen's debug state (`pane.pagerState`): `name=value` words.
    func debugState(_ name: String) -> String {
        let v = el("pane.pagerState").value as? String ?? ""
        return v.split(separator: " ").first { $0.hasPrefix(name + "=") }.map { String($0.dropFirst(name.count + 1)) } ?? ""
    }

    /// meadow's pane screen at its first tab (bench, from its Needs-you row).
    @discardableResult
    func openMeadow() -> XCUIElement {
        wait(el("home.row.Compaction · bench"), 15, "bench's Needs-you row").tap()
        let capsule = wait(el("pane.tabCapsule"), 10, "the pane screen")
        XCTAssertTrue(waitFor(5) { self.tabTitle() == "bench" }, "bench: \(tabTitle())")
        return capsule
    }

    /// A tap beside the popup (it closes).
    func tapBeside() { point(window.midX, window.maxY - 120).tap() }

    /// The tab list ends with a "+" capsule like the tabs' own; it asks for a new tab.
    func test1TabListNewTab() {
        launch()
        let capsule = openMeadow()
        capsule.tap()
        let last = wait(el("tablist.docs"), 5, "the last tab")
        let add = wait(el("tablist.add"), 5, "the + under the tabs")
        XCTAssertGreaterThanOrEqual(add.frame.minY, last.frame.maxY - 1, "under the last tab")
        XCTAssertEqual(add.frame.width, last.frame.width, accuracy: 1, "as wide as a tab")
        XCTAssertEqual(add.frame.height, last.frame.height, accuracy: 1, "as tall as a tab")
        XCTAssertEqual(add.label, "New Tab")
        shot("panescreen-1-tab-list-add")
        add.tap()
        XCTAssertTrue(waitFor(3) { !self.el("tablist.add").exists }, "the list closed")
        XCTAssertTrue(waitFor(5) { self.debugState("last") == "tab.create" }, "New Tab asked for: \(debugState("last"))")
    }

    /// Press on the tab capsule, slide down onto a tab, let go: that tab at once. Let go beside the rows:
    /// the list stays open; tap, then tap still works.
    func test2TabListPressDragRelease() {
        launch()
        let capsule = openMeadow()
        // Where the rows are: open the list once to read them, then close it.
        capsule.tap()
        let deploy = wait(el("tablist.deploy"), 5).frame
        let add = wait(el("tablist.add"), 5).frame
        tapBeside()
        XCTAssertTrue(waitFor(3) { !self.el("tablist.deploy").exists }, "closed")
        let from = capsule.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5))
        from.press(forDuration: 0.1, thenDragTo: point(deploy.midX, deploy.midY), withVelocity: .slow, thenHoldForDuration: 0.4)
        XCTAssertTrue(waitFor(5) { self.tabTitle() == "deploy" }, "let go on deploy: deploy (\(tabTitle()))")
        XCTAssertTrue(waitFor(3) { !self.el("tablist.deploy").exists }, "and the list closed")
        shot("panescreen-2-dragged-to-deploy")
        // Let go beside the rows: the list stays; a tap on a row switches.
        from.press(forDuration: 0.1, thenDragTo: point(window.midX, window.maxY - 100), withVelocity: .slow, thenHoldForDuration: 0.3)
        XCTAssertTrue(el("tablist.bench").waitForExistence(timeout: 3), "let go beside the rows: the list stays open")
        shot("panescreen-2-list-stays")
        el("tablist.bench").tap()
        XCTAssertTrue(waitFor(5) { self.tabTitle() == "bench" }, "a tap on bench: bench (\(tabTitle()))")
        // Tap, then tap.
        capsule.tap()
        wait(el("tablist.logs"), 5).tap()
        XCTAssertTrue(waitFor(5) { self.tabTitle() == "logs" }, "tap, then tap: logs (\(tabTitle()))")
        // Let go on the "+": a new tab asked for. Last: the demo refuses it, and its notice ("Couldn't open a
        // new tab") stays over the capsule.
        from.press(forDuration: 0.1, thenDragTo: point(add.midX, add.midY), withVelocity: .slow, thenHoldForDuration: 0.4)
        XCTAssertTrue(waitFor(5) { self.debugState("last") == "tab.create" }, "let go on +: New Tab (\(debugState("last")))")
        XCTAssertTrue(waitFor(3) { !self.el("tablist.add").exists }, "and the list closed")
    }

    /// The pane menu: Rename Pane… and Rename Tab… above the Close items; each asks for the new name.
    func test3PaneMenuRename() {
        launch()
        openMeadow()
        wait(el("pane.map"), 5, "the pane button").tap()
        let renamePane = wait(el("pane.menu.renamePane"), 5, "Rename Pane")
        let renameTab = wait(el("pane.menu.renameTab"), 5, "Rename Tab")
        let closePane = wait(el("pane.menu.closePane"), 5, "Close Pane")
        let closeTab = wait(el("pane.menu.closeTab"), 5, "Close Tab")
        XCTAssertLessThan(renamePane.frame.minY, renameTab.frame.minY, "Rename Pane, then Rename Tab (as the Close items)")
        XCTAssertLessThanOrEqual(renameTab.frame.maxY, closePane.frame.minY + 1, "above Close Pane")
        XCTAssertLessThan(closePane.frame.minY, closeTab.frame.minY)
        shot("panescreen-3-pane-menu")
        renameTab.tap()
        let alert = wait(app.alerts.firstMatch, 5, "the rename alert")
        let field = alert.textFields.firstMatch
        XCTAssertEqual(field.value as? String, "bench", "the tab's name, to edit")
        shot("panescreen-3-rename-tab")
        field.typeText("-2")
        alert.buttons["Rename"].tap()
        XCTAssertTrue(waitFor(5) { self.debugState("last") == "tab.rename" }, "the tab renamed: \(debugState("last"))")
        // Rename Pane: the pane's title; Cancel asks for nothing.
        XCTAssertTrue(waitFor(5) { !self.app.alerts.firstMatch.exists })
        wait(el("pane.map"), 5).tap()
        wait(el("pane.menu.renamePane"), 5).tap()
        let alert2 = wait(app.alerts.firstMatch, 5, "the rename alert")
        XCTAssertEqual(alert2.textFields.firstMatch.value as? String, "Compaction", "the pane's title, to edit")
        alert2.buttons["Cancel"].tap()
        XCTAssertTrue(waitFor(3) { !self.app.alerts.firstMatch.exists })
        XCTAssertEqual(debugState("last"), "tab.rename", "Cancel sent nothing")
    }

    /// From the screen's left edge, over the terminal's or the chat's pane: the system's back swipe, which
    /// follows the finger (let go early and slowly: it goes back) and, carried through, returns Home.
    func test4EdgeSwipeBack() {
        launch()
        openMeadow()
        func edge(to x: CGFloat, _ v: XCUIGestureVelocity) {
            let y = window.height * 0.55
            point(1, y).press(forDuration: 0.05, thenDragTo: point(window.width * x, y), withVelocity: v, thenHoldForDuration: 0.15)
        }
        edge(to: 0.3, .slow)
        XCTAssertTrue(waitFor(3) { self.el("pane.tabCapsule").exists && !self.app.onHome }, "let go early: still the pane screen")
        edge(to: 0.9, .fast)
        XCTAssertTrue(waitFor(5) { self.app.onHome && self.el("home.row.Compaction · bench").isHittable }, "swiped back to Needs you")
        shot("panescreen-4-swiped-back")
        // Over the chat page (kingfish's agent): the web view does not take the edge.
        app.showHomeTab("Machines")
        wait(el("home.row.kingfish"), 10).tap()
        wait(app.webViews.firstMatch, 15, "the chat page")
        edge(to: 0.9, .fast)
        XCTAssertTrue(waitFor(5) { self.app.onHome && self.el("home.row.kingfish").isHittable }, "swiped back from the chat page")
    }

    /// Home's tab bar on the way back (it comes in alongside the transition): not over the pane, back under
    /// it after a swipe let go short, there with Home after the back circle and after a swipe carried through.
    func test6TabBarAlongsideBack() {
        launch()
        openMeadow()
        let bar = app.homeTabButton("Machines")
        XCTAssertFalse(bar.exists && bar.isHittable, "no tab bar over the pane")
        func edge(to x: CGFloat, _ v: XCUIGestureVelocity) {
            let y = window.height * 0.55
            point(1, y).press(forDuration: 0.05, thenDragTo: point(window.width * x, y), withVelocity: v, thenHoldForDuration: 0.15)
        }
        edge(to: 0.3, .slow)
        XCTAssertTrue(waitFor(3) { self.el("pane.tabCapsule").isHittable }, "let go short: still the pane screen")
        XCTAssertTrue(waitFor(2) { !(bar.exists && bar.isHittable) }, "let go short: the bar back under the pane")
        el("pane.back").tap()
        XCTAssertTrue(waitFor(5) { bar.exists && bar.isHittable }, "the back circle: the bar with Home")
        XCTAssertTrue(el("home.row.Compaction · bench").isHittable, "Needs you")
        openMeadow()
        edge(to: 0.9, .fast)
        XCTAssertTrue(waitFor(5) { bar.exists && bar.isHittable && !self.el("pane.tabCapsule").exists }, "a swipe carried through: the bar with Home")
        shot("panescreen-6-tab-bar-back")
    }

    /// Quick swipes on the tab capsule, one after another: one tab each.
    func test5QuickSwipes() {
        launch()
        let capsule = openMeadow()
        let before = Int(debugState("commits")) ?? -1
        for _ in 0..<3 {
            let c = capsule.coordinate(withNormalizedOffset: CGVector(dx: 0.7, dy: 0.5))
            c.press(forDuration: 0.02, thenDragTo: c.withOffset(CGVector(dx: -110, dy: 0)), withVelocity: XCUIGestureVelocity(2000), thenHoldForDuration: 0)
        }
        XCTAssertTrue(waitFor(5) { self.tabTitle() == "deploy" }, "three swipes: bench → deploy (\(tabTitle()))")
        XCTAssertEqual(Int(debugState("commits")), before + 3, "one tab change per swipe")
    }
}
