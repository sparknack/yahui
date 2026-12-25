import UIKit
import XCTest

// The Needs you tab's column on the debug build's made-up fleet (YAHUI_UITEST_DEMO, DemoClient): a tap on the Needs
// you item (from another tab, or when shown over its list) selects it and puts up the column of Needs you and
// Recent over the item, moved in no further than keeps it inside the tab bar's edges; a second tap and a tap beside
// it take it down. Recent renames the item, with the clock symbol, and lists only the workspaces this device showed,
// by machine; the search field lists hits from everything instead; with none it says "No workspaces"; the choice comes back after a
// relaunch. On the iPad the same column stands over the sidebar's Needs you item, inside its bar's edges, before and
// after a rotation, and a workspace picked in the window is listed under Recent (YAHUI_SHOTS: needs-*.png;
// YAHUI_THEME=dark: the dark shots).

final class NeedsRecentTests: XCTestCase {
    let env = ProcessInfo.processInfo.environment
    var app: XCUIApplication!
    var pad: Bool { UIDevice.current.userInterfaceIdiom == .pad }

    override func setUpWithError() throws {
        continueAfterFailure = false
        app = XCUIApplication()
        if pad { XCUIDevice.shared.orientation = .landscapeLeft }
    }

    override func tearDown() {
        if pad { XCUIDevice.shared.orientation = .landscapeLeft }
        super.tearDown()
    }

    var theme: String { env["YAHUI_THEME"] ?? "light" }

    func launch(reset: Bool = true) {
        app.launchArguments = (reset ? ["-YahuiReset"] : []) + ["-appearanceTheme", theme]
        app.launchEnvironment["YAHUI_UITEST_DEMO"] = "1"
        app.launch()
    }

    func shot(_ name: String) {
        guard let dir = env["YAHUI_SHOTS"] else { return }
        try? XCUIScreen.main.screenshot().pngRepresentation.write(to: URL(fileURLWithPath: dir).appendingPathComponent(name + "-\(theme).png"))
    }

    func el(_ id: String) -> XCUIElement { app.descendants(matching: .any).matching(identifier: id).firstMatch }

    @discardableResult
    func wait(_ e: XCUIElement, _ t: TimeInterval = 15, _ what: String = "", file: StaticString = #filePath, line: UInt = #line) -> XCUIElement {
        XCTAssertTrue(e.waitForExistence(timeout: t), "missing \(what.isEmpty ? e.description : what)", file: file, line: line)
        return e
    }

    func gone(_ e: XCUIElement, _ t: TimeInterval = 5, _ what: String, file: StaticString = #filePath, line: UInt = #line) {
        XCTAssertTrue(e.waitForNonExistence(timeout: t), "still there: \(what)", file: file, line: line)
    }

    func waitFor(_ t: TimeInterval = 10, _ cond: () -> Bool) -> Bool {
        let end = Date().addingTimeInterval(t)
        while Date() < end { if cond() { return true }; RunLoop.current.run(until: Date().addingTimeInterval(0.25)) }
        return cond()
    }

    func text(_ s: String) -> XCUIElement { app.staticTexts.matching(NSPredicate(format: "label ==[c] %@", s)).firstMatch }

    var column: XCUIElement { el("needs.picker") }

    /// The column's capsules, together.
    var capsules: CGRect {
        app.descendants(matching: .any).matching(NSPredicate(format: "identifier BEGINSWITH 'needs.pick.'"))
            .allElementsBoundByIndex.reduce(CGRect.null) { $0.union($1.frame) }
    }

    /// The tab bar's capsule's edges, the column's limits: the iPhone's floating bar 21 pt inside the screen; the iPad's
    /// sidebar bar from its first item's capsule edge to the Settings button's.
    var bar: (lead: CGFloat, trail: CGFloat) {
        if pad { return (el("sidebar.tab.needsYou").frame.minX - 4, el("sidebar.settings").frame.maxX) }
        let w = app.windows.firstMatch.frame
        return (w.minX + 21, w.maxX - 21)
    }

    /// The column stands over `item`, as close to its centre as the bar's edges let it: centred on it, or its edge at
    /// the bar's edge.
    func standsOver(_ item: XCUIElement) -> Bool {
        let c = capsules, (lead, trail) = bar
        guard !c.isNull else { return false }
        let want = min(max(item.frame.midX, lead + c.width / 2), trail - c.width / 2)
        return abs(c.midX - want) <= 4 && c.minX >= lead - 1 && c.maxX <= trail + 1
    }

    func placement(_ item: XCUIElement) -> String { "capsules \(capsules), item \(item.frame), bar \(bar)" }

    /// The item shows the clock symbol: an image in it named so (the system tab bar names its images by symbol).
    func showsClock(_ item: XCUIElement) -> Bool {
        item.images.allElementsBoundByIndex.contains { $0.identifier == "clock" || $0.label.localizedCaseInsensitiveContains("clock") }
            || item.debugDescription.contains("clock")
    }

    /// Check 1: the column over the item, every way it goes, Recent picked and Needs you picked back.
    func test1NeedsColumn() throws {
        try XCTSkipIf(pad, "iPhone: the iPad's column is test3")
        launch()
        wait(el("home.row.Tab bar · review"), 15, "Needs you's list")
        app.showHomeTab("Machines")
        wait(el("home.row.kingfish"), 10, "the Machines list")
        XCTAssertFalse(column.exists, "no column over another tab")

        // From another tab: the tab shown, its column over its item.
        let needs = app.homeTabButton("Needs you")
        needs.tap()
        wait(column, 5, "the column on a tap from another tab")
        XCTAssertTrue(waitFor(5) { needs.isSelected }, "Needs you selected")
        let pickNeeds = wait(el("needs.pick.needsYou"), 3, "Needs you in the column")
        let pickRecent = wait(el("needs.pick.recent"), 3, "Recent in the column")
        XCTAssertEqual(pickNeeds.value as? String, "current")
        XCTAssertNotEqual(pickRecent.value as? String, "current")
        XCTAssertLessThan(pickNeeds.frame.midY, pickRecent.frame.midY, "Needs you on top")
        XCTAssertTrue(waitFor(3) { self.standsOver(needs) }, "over the item, inside the bar's edges: \(placement(needs))")
        XCTAssertLessThan(pickRecent.frame.maxY, needs.frame.minY, "above the tab bar")
        for p in [pickNeeds, pickRecent] { XCTAssertGreaterThanOrEqual(p.frame.height, 44, "a 44 pt target: \(p.frame)") }
        shot("needs-1-column")

        // A second tap on the item takes it down, the list stays.
        needs.tap()
        gone(column, 5, "the column after a second tap")
        wait(el("home.row.Tab bar · review"), 5, "Needs you's list under it")
        // Shown: a tap puts it up again; a tap beside it takes it down.
        needs.tap()
        wait(column, 5, "the column on a tap when shown")
        app.coordinate(withNormalizedOffset: CGVector(dx: 0.75, dy: 0.25)).tap()
        gone(column, 5, "the column after a tap beside it")
        XCTAssertTrue(el("home.row.Tab bar · review").exists, "the list unchanged")
        // A tap on another tab takes it down too.
        needs.tap()
        wait(column, 5)
        app.homeTabButton("Machines").tap()
        gone(column, 5, "the column after a tap on another tab")
        app.homeTabButton("Needs you").tap()
        wait(column, 5)

        // Recent: the item renamed, the clock symbol; nothing shown yet: "No workspaces".
        el("needs.pick.recent").tap()
        gone(column, 5, "the column after a pick")
        let recent = wait(app.homeTabButton("Recent"), 5, "the item named Recent")
        XCTAssertFalse(app.homeTabButton("Needs you").exists, "no item named Needs you")
        if !showsClock(recent) { print("RECENT ITEM \(recent.debugDescription)") }
        XCTAssertTrue(showsClock(recent), "the clock symbol on the item")
        wait(text("No workspaces"), 5, "an empty Recent")
        XCTAssertFalse(el("home.row.Tab bar · review").exists, "not the agents")
        shot("needs-2-recent-empty")

        // Needs you picked back: the item and the list as before.
        recent.tap()
        wait(column, 5, "the column over the Recent item")
        XCTAssertEqual(el("needs.pick.recent").value as? String, "current")
        XCTAssertTrue(waitFor(3) { self.standsOver(recent) }, "over the item: \(placement(recent))")
        el("needs.pick.needsYou").tap()
        gone(column, 5, "the column after a pick")
        wait(app.homeTabButton("Needs you"), 5, "the item named Needs you again")
        XCTAssertFalse(showsClock(app.homeTabButton("Needs you")), "its own symbol")
        wait(el("home.row.Tab bar · review"), 5, "Needs you's list")
    }

    /// Check 2: a workspace opened and left is listed under Recent, under its machine; the search field filters;
    /// the choice and the list come back after a relaunch.
    func test2RecentLists() throws {
        try XCTSkipIf(pad, "iPhone: the iPad's list is test3")
        launch()
        app.showHomeTab("Machines")
        for name in ["kingfish", "meadow"] {
            wait(el("home.row.\(name)"), 10, name).tap()
            wait(el("pane.tabCapsule"), 10, "\(name)'s pane screen")
            wait(el("pane.back"), 5).tap()
            XCTAssertTrue(waitFor(10) { self.app.onHome }, "Home")
        }
        app.homeTabButton("Needs you").tap()
        wait(el("needs.pick.recent"), 5, "the column").tap()
        gone(column, 5, "the column after a pick")
        let kingfish = wait(el("home.row.kingfish"), 5, "kingfish under Recent")
        let meadow = wait(el("home.row.meadow"), 5, "meadow under Recent")
        XCTAssertTrue(text("build-box").exists && text("studio").exists, "each under its machine")
        XCTAssertLessThan(text("studio").frame.minY, text("build-box").frame.minY, "the machines' order")
        XCTAssertGreaterThan(kingfish.frame.minY, text("build-box").frame.minY)
        for w in ["yahui", "carousel", "sensors", "fix-sync"] { XCTAssertFalse(el("home.row.\(w)").exists, "\(w) not shown here") }
        XCTAssertFalse(text("pi-lab").exists, "no machine without a visit")
        shot("needs-3-recent")

        let field = app.homeSearchField()
        XCTAssertTrue(field.waitForExistence(timeout: 5), "Recent's search field")
        field.tap()
        field.typeText("king")
        XCTAssertTrue(meadow.waitForNonExistence(timeout: 5), "the hits in place of the list")
        XCTAssertTrue(el("home.hit.build-box/kingfish").waitForExistence(timeout: 5), "the workspace that matches")
        shot("needs-4-recent-search")

        app.terminate()
        launch(reset: false)
        let item = wait(app.homeTabButton("Recent"), 15, "the item still Recent after a relaunch")
        XCTAssertTrue(showsClock(item), "with the clock")
        wait(el("home.row.kingfish"), 10, "kingfish under Recent after a relaunch")
        XCTAssertTrue(el("home.row.meadow").exists, "meadow too")
        XCTAssertFalse(column.exists, "no column at launch")
    }

    /// Check 9: the iPad's sidebar: the column over its Needs you item (also after a rotation), Recent picked, a
    /// workspace picked in the window listed there.
    func test3PadColumnAndRecent() throws {
        try XCTSkipIf(!pad, "iPad only")
        launch()
        let machines = el("sidebar.tab.machines")
        if !machines.waitForExistence(timeout: 20), app.buttons["Show Sidebar"].exists { app.buttons["Show Sidebar"].tap() }
        wait(machines, 10, "the sidebar's tab bar").tap()
        wait(el("home.row.kingfish"), 15, "kingfish in the sidebar").tap()
        XCTAssertTrue(app.buttons["New Tab"].waitForExistence(timeout: 15), "the window shows kingfish")

        let needs = el("sidebar.tab.needsYou")
        needs.tap()
        wait(column, 5, "the column over the sidebar's Needs you")
        XCTAssertTrue(waitFor(3) { self.standsOver(needs) }, "over the item, inside the bar's edges: \(placement(needs))")
        XCTAssertLessThan(el("needs.pick.recent").frame.maxY, needs.frame.minY + 1, "above the bar")
        XCTAssertGreaterThanOrEqual(el("needs.pick.recent").frame.height, 44)
        XCTAssertGreaterThanOrEqual(needs.frame.height, 44, "the item: \(needs.frame)")
        shot("needs-5-pad-column")
        // A tap on the item takes it down; one beside it (in the list) too.
        needs.tap()
        gone(column, 5, "the column after a second tap")
        needs.tap()
        wait(column, 5)
        let list = app.windows.firstMatch.frame
        app.coordinate(withNormalizedOffset: .zero).withOffset(CGVector(dx: needs.frame.midX + 60, dy: list.minY + 160)).tap()
        gone(column, 5, "the column after a tap beside it")

        // Rotated with the column up: it follows the item.
        needs.tap()
        wait(column, 5)
        XCUIDevice.shared.orientation = .portrait
        sleep(2)
        if column.exists && needs.exists && needs.isHittable {
            XCTAssertTrue(waitFor(5) { self.standsOver(needs) }, "after a rotation: \(placement(needs))")
            shot("needs-6-pad-column-portrait")
        } else {
            // The sidebar folded away in portrait: shown again, the column put up again stands over the item.
            if app.buttons["Show Sidebar"].exists { app.buttons["Show Sidebar"].tap() }
            wait(needs, 5, "the sidebar's Needs you in portrait")
            if !column.exists { needs.tap() }
            wait(column, 5, "the column in portrait")
            XCTAssertTrue(waitFor(5) { self.standsOver(needs) }, "in portrait: \(placement(needs))")
            shot("needs-6-pad-column-portrait")
        }
        XCUIDevice.shared.orientation = .landscapeLeft
        sleep(2)
        if !column.exists {
            if !needs.exists, app.buttons["Show Sidebar"].exists { app.buttons["Show Sidebar"].tap() }
            wait(needs, 5).tap()
        }
        wait(column, 5)
        XCTAssertTrue(waitFor(5) { self.standsOver(needs) }, "back in landscape: \(placement(needs))")

        // Recent: the item says so; kingfish, picked in the window, is listed.
        el("needs.pick.recent").tap()
        gone(column, 5, "the column after a pick")
        XCTAssertTrue(waitFor(5) { needs.label.contains("Recent") }, "the item named Recent: \(needs.label)")
        wait(el("home.row.kingfish"), 5, "kingfish under Recent")
        XCTAssertFalse(el("home.row.meadow").exists, "meadow was not shown")
        // meadow picked in the window (from Machines) joins it.
        machines.tap()
        wait(el("home.row.meadow"), 10).tap()
        XCTAssertTrue(waitFor(10) { self.el("tab.capsule.m-studio-w4-t0").exists }, "the window shows meadow")
        needs.tap()
        if column.waitForExistence(timeout: 3) { el("needs.pick.recent").tap(); gone(column, 5, "the column") }
        wait(el("home.row.meadow"), 5, "meadow under Recent")
        XCTAssertTrue(el("home.row.kingfish").exists)
        shot("needs-7-pad-recent")
    }
}
