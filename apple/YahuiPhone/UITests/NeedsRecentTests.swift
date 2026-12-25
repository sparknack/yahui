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
        wait(el("home.row.yahui"), 15, "All's list, the first launch's")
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
        wait(el("home.row.Tab bar"), 5, "Needs you's list under it")
        // Shown: a tap puts it up again; a tap beside it takes it down.
        needs.tap()
        wait(column, 5, "the column on a tap when shown")
        app.coordinate(withNormalizedOffset: CGVector(dx: 0.75, dy: 0.25)).tap()
        gone(column, 5, "the column after a tap beside it")
        XCTAssertTrue(el("home.row.Tab bar").exists, "the list unchanged")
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
        XCTAssertFalse(el("home.row.Tab bar").exists, "not the agents")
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
        wait(el("home.row.Tab bar"), 5, "Needs you's list")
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

    /// The Needs you list (iPhone tab, iPad chip): every agent in its group, Active, Done, Idle (folded at first), the
    /// waiting ones first with their words at the end; a header's tap folds and unfolds its group, kept after a relaunch;
    /// a tap on a waiting agent opens its workspace on its tab (YAHUI_UITEST_DEMO_DONE: a done agent and an idle one).
    func test4NeedsYouGroups() throws {
        app.launchEnvironment["YAHUI_UITEST_DEMO_DONE"] = "1"
        launch()
        showNeedsYou()
        let active = wait(el("needs.group.active"), 15, "Active's header")
        let tabBar = wait(el("home.row.Tab bar"), 5, "the waiting yahui agent")
        XCTAssertTrue(tabBar.label.contains("Needs you"), "it says it waits: \(tabBar.label)")
        XCTAssertLessThanOrEqual(el("home.row.Index build").frame.maxY, el("home.row.Sync").frame.minY, "the waiting agents before the working one")
        shot("needs-8-groups")
        // The iPad's sidebar can be shorter than the list: the rest is brought up under the finger.
        let done = reveal(el("needs.group.done"), "Done's header")
        XCTAssertLessThan(active.frame.maxY, done.frame.minY, "Active, then Done")
        reveal(el("home.row.Scratch"), "the done agent")
        XCTAssertGreaterThan(el("home.row.Scratch").frame.midY, done.frame.midY, "the done agent under Done")
        XCTAssertFalse(el("home.row.Scratch").label.contains("Needs you"), "Done says it: no words of its own")
        let idle = reveal(el("needs.group.idle"), "Idle's header")
        XCTAssertLessThan(el("home.row.Scratch").frame.maxY, idle.frame.minY, "Done, then Idle")
        XCTAssertEqual(idle.value as? String, "collapsed", "Idle starts folded")
        XCTAssertFalse(el("home.row.Docs").exists, "Idle's agent not listed while folded")

        // Idle unfolded, then Active folded (back at the list's top).
        idle.tap()
        reveal(el("home.row.Docs"), "Idle unfolded: meadow's idle agent")
        XCTAssertEqual(idle.value as? String, "expanded")
        reveal(active, "Active's header", up: false)
        active.tap()
        XCTAssertTrue(waitFor(5) { !self.el("home.row.Tab bar").exists }, "Active folded")
        XCTAssertEqual(active.value as? String, "collapsed")
        wait(el("home.row.Docs"), 5, "Idle still open")
        shot("needs-9-folded")

        app.terminate()
        launch(reset: false)
        showNeedsYou()
        XCTAssertEqual(wait(el("needs.group.active"), 15, "Active after a relaunch").value as? String, "collapsed", "Active stays folded")
        XCTAssertEqual(el("needs.group.idle").value as? String, "expanded", "Idle stays open")
        el("needs.group.active").tap()
        wait(el("home.row.Compaction"), 5, "bench's waiting agent").tap()
        if pad {
            XCTAssertTrue(waitFor(10) { self.el("tab.capsule.m-studio-w4-t0").exists }, "the window shows meadow")
            XCTAssertTrue(el("tab.capsule.m-studio-w4-t0").isSelected, "on bench, the agent's tab")
        } else {
            wait(el("pane.tabCapsule"), 10, "meadow's pane screen")
            XCTAssertTrue(waitFor(5) { (self.el("pane.tabCapsule").value as? String ?? self.el("pane.tabCapsule").label).contains("bench") },
                          "on bench, the agent's tab: \(el("pane.tabCapsule").label)")
        }
        shot("needs-10-opened")
        // Idle back to folded, as a fresh launch has it.
        app.terminate()
        launch(reset: true)
    }

    /// `e` in the visible part of the list, which is moved under the finger until it is (up: towards its end); a list
    /// that already shows it is not moved.
    @discardableResult
    func reveal(_ e: XCUIElement, _ what: String, up: Bool = true, file: StaticString = #filePath, line: UInt = #line) -> XCUIElement {
        let list = app.collectionViews.containing(NSPredicate(format: "identifier BEGINSWITH 'needs.group.'")).firstMatch
        for _ in 0..<4 where !(e.exists && e.isHittable) && list.exists {
            if up { list.swipeUp(velocity: .slow) } else { list.swipeDown(velocity: .slow) }
        }
        XCTAssertTrue(e.exists && e.isHittable, "not in view: \(what)", file: file, line: line)
        return e
    }

    /// Needs you's list shown: the iPad's chip, the iPhone's tab (its column taken down).
    func showNeedsYou() {
        if pad {
            let needs = el("sidebar.tab.needsYou")
            if !needs.waitForExistence(timeout: 20), app.buttons["Show Sidebar"].exists { app.buttons["Show Sidebar"].tap() }
            wait(needs, 10, "the Needs you chip").tap()
        } else {
            app.showHomeTab("Needs you")
        }
    }

    /// Check 9: the iPad's sidebar: Recent and Needs you are chips under the search field (no column); a workspace
    /// picked in the window is listed under Recent, also after a rotation.
    func test3PadRecentChip() throws {
        try XCTSkipIf(!pad, "iPad only")
        launch()
        let machines = el("sidebar.tab.machines")
        if !machines.waitForExistence(timeout: 20), app.buttons["Show Sidebar"].exists { app.buttons["Show Sidebar"].tap() }
        wait(machines, 10, "the sidebar's chips").tap()
        wait(el("home.row.kingfish"), 15, "kingfish in the sidebar").tap()
        XCTAssertTrue(app.buttons["New Tab"].waitForExistence(timeout: 15), "the window shows kingfish")

        let needs = el("sidebar.tab.needsYou"), recent = el("sidebar.tab.recent")
        XCTAssertLessThan(recent.frame.midX, needs.frame.midX, "Recent before Needs you, as on the Mac")
        XCTAssertTrue(needs.label.contains("waiting"), "Needs you says its count: \(needs.label)")
        needs.tap()
        XCTAssertFalse(column.waitForExistence(timeout: 2), "no column on the iPad")
        wait(el("home.row.Tab bar"), 5, "the agents waiting")
        XCTAssertTrue(needs.isSelected)
        shot("needs-5-pad-chips")

        // Recent: kingfish, picked in the window, is listed.
        recent.tap()
        wait(el("home.row.kingfish"), 5, "kingfish under Recent")
        XCTAssertFalse(el("home.row.meadow").exists, "meadow was not shown")
        XCTAssertTrue(recent.isSelected && !needs.isSelected)
        // meadow picked in the window (from Machines) joins it.
        machines.tap()
        wait(el("home.row.meadow"), 10).tap()
        XCTAssertTrue(waitFor(10) { self.el("tab.capsule.m-studio-w4-t0").exists }, "the window shows meadow")
        XCUIDevice.shared.orientation = .portrait
        sleep(2)
        if !(recent.exists && recent.isHittable), app.buttons["Show Sidebar"].exists { app.buttons["Show Sidebar"].tap() }
        wait(recent, 5, "the chips in portrait").tap()
        wait(el("home.row.meadow"), 5, "meadow under Recent")
        XCTAssertTrue(el("home.row.kingfish").exists)
        shot("needs-7-pad-recent")
        XCUIDevice.shared.orientation = .landscapeLeft
    }
}
