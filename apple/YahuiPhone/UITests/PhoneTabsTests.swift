import UIKit
import XCTest

// Home's tab bar on the debug build's made-up fleet (YAHUI_UITEST_DEMO, DemoClient:
// no hub, no gateway): the five tabs (Settings detached at the end), each list's search field, Needs you by project with "pane · tab" titles, rows that open in
// place, the machine order dragged in Settings › Machines and followed by the Machines tab, the status
// slot above the tab bar; a screenshot of every tab, light and dark (YAHUI_SHOTS, tabs-*.png).

final class PhoneTabsTests: XCTestCase {
    let env = ProcessInfo.processInfo.environment
    var app: XCUIApplication!

    override func setUpWithError() throws {
        try XCTSkipIf(UIDevice.current.userInterfaceIdiom == .pad, "iPhone only")
        continueAfterFailure = false
        app = XCUIApplication()
    }

    func launch(dark: Bool = false, netDebug: Bool = false) {
        app.launchArguments = ["-YahuiReset", "-appearanceTheme", dark ? "dark" : "light"]
        app.launchEnvironment["YAHUI_UITEST_DEMO"] = "1"
        if netDebug { app.launchEnvironment["YAHUI_UITEST_NETDEBUG"] = "1" }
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

    func text(_ s: String) -> XCUIElement { app.staticTexts.matching(NSPredicate(format: "label ==[c] %@", s)).firstMatch }

    /// The five tabs, Settings detached at the trailing end, each screen in light and dark; the Machines
    /// list's search field.
    func test1EveryTab() {
        for dark in [false, true] {
            let mode = dark ? "dark" : "light"
            launch(dark: dark)
            for name in ["Needs you", "Projects", "Machines", "Settings"] {
                XCTAssertTrue(app.homeTabButton(name).waitForExistence(timeout: 15), "the \(name) tab")
            }
            XCTAssertFalse(app.tabBars.buttons["Search"].exists, "no search tab: each list has its field")
            XCTAssertLessThan(app.homeTabButton("Machines").frame.maxX, app.homeTabButton("Settings").frame.minX, "Settings last")
            // Needs you first: one section per project, each row "pane · tab".
            wait(el("home.row.Tab bar · review"), 15, "the yahui agent waiting on the user")
            shot("tabs-1-needs-you-\(mode)")
            for t in ["yahui", "meadow", "carousel"] { XCTAssertTrue(text(t).exists, "the \(t) section") }
            XCTAssertTrue(el("home.row.codex · 1").exists && el("home.row.Compaction · bench").exists && el("home.row.Index build · index").exists)
            XCTAssertLessThan(el("home.row.Tab bar · review").frame.minY, el("home.row.codex · 1").frame.minY, "the worktree's agent under yahui")
            XCTAssertLessThan(el("home.row.codex · 1").frame.maxY, text("meadow").frame.minY, "yahui's rows together, before meadow")
            // The old header: the title "Yahui", its settings button, the search field under them.
            XCTAssertFalse(app.navigationBars["Yahui"].exists, "no title above the list")
            XCTAssertFalse(el("home.settings").exists, "no settings button above the list")
            XCTAssertFalse(app.searchFields.firstMatch.exists && app.searchFields.firstMatch.isHittable, "the search field hides until pulled down")

            app.showHomeTab("Projects")
            let carousel = wait(el("home.row.carousel"), 10, "the project on two machines")
            XCTAssertEqual(carousel.value as? String, "collapsed")
            carousel.tap()
            wait(el("home.row.build-box"), 5, "its machines, in place")
            shot("tabs-2-projects-\(mode)")

            app.showHomeTab("Machines")
            let yahui = wait(el("home.row.yahui"), 10, "the repository with its worktrees")
            yahui.tap()
            wait(el("home.row.tab-bar"), 5, "its worktrees, in place")
            XCTAssertTrue(el("home.row.meadow").exists && el("home.row.kingfish").exists)
            shot("tabs-3-machines-\(mode)")

            app.showHomeTab("Settings")
            wait(el("settings.machines"), 10, "Settings")
            shot("tabs-4-settings-\(mode)")
            XCTAssertFalse(app.searchFields.firstMatch.exists && app.searchFields.firstMatch.isHittable, "no search field in Settings")

            app.showHomeTab("Machines")
            let field = app.homeSearchField()
            if field.waitForExistence(timeout: 5) {
                field.tap()
                field.typeText("king")
            }
            let found = el("home.row.kingfish").waitForExistence(timeout: 5)
            XCTAssertFalse(el("home.row.meadow").exists, "only what matches")
            shot("tabs-5-search-\(mode)")
            XCTAssertTrue(found, "the Machines list's search finds a workspace")
            app.terminate()
        }
    }

    /// A row that opens its panes goes straight to them (no chevron); the pane screen has no tab bar.
    func test2RowsOpenPanesOrInPlace() {
        launch()
        el("home.row.Compaction · bench").tap()
        let capsule = wait(el("pane.tabCapsule"), 10, "the pane screen")
        XCTAssertEqual(capsule.value as? String, "bench", "the agent's tab")
        XCTAssertFalse(app.homeTabButton("Machines").isHittable, "no tab bar over the pane")
        el("pane.back").tap()
        wait(el("home.row.Compaction · bench"), 5, "back in Needs you")
        app.terminate()
    }

    /// Settings › Machines: dragged to the top, build-box leads the Machines tab; kept across a relaunch.
    func test3MachineOrder() {
        launch()
        app.showHomeTab("Machines")
        let studio = wait(el("home.row.meadow"), 10), build = wait(el("home.row.kingfish"), 10)
        XCTAssertLessThan(studio.frame.minY, build.frame.minY, "studio first by default")
        app.showHomeTab("Settings")
        wait(el("settings.machines"), 10).tap()
        let first = wait(el("machine.studio"), 10, "studio in the list")
        let row = wait(el("machine.build-box"), 10, "build-box in the list")
        let handles = app.buttons.matching(NSPredicate(format: "label BEGINSWITH 'Reorder'"))
        let handle = handles.matching(NSPredicate(format: "label CONTAINS 'build-box'")).firstMatch
        let grip = handle.exists ? handle : row
        if !handle.exists { print("REORDER handles: \(handles.allElementsBoundByIndex.map { $0.label })") }
        grip.press(forDuration: 0.6, thenDragTo: first, withVelocity: .slow, thenHoldForDuration: 0.4)
        XCTAssertTrue(waitFor(5) { self.el("machine.build-box").frame.minY < self.el("machine.studio").frame.minY }, "dragged above studio")
        shot("tabs-6-machine-order")
        app.showHomeTab("Machines")
        XCTAssertTrue(waitFor(5) { self.el("home.row.kingfish").frame.minY < self.el("home.row.meadow").frame.minY },
                      "build-box leads the Machines tab")
        shot("tabs-7-machines-reordered")
        app.terminate()
        app.launchArguments = ["-appearanceTheme", "light"]
        app.launch()
        app.showHomeTab("Machines")
        wait(el("home.row.kingfish"), 10)
        XCTAssertLessThan(el("home.row.kingfish").frame.minY, el("home.row.meadow").frame.minY, "kept")
        app.terminate()
    }

    /// Network debug on: its capsule above the tab bar, on every tab.
    func test4StatusSlotAboveTheTabBar() {
        for dark in [false, true] {
            launch(dark: dark, netDebug: true)
            let cap = wait(el("netCapsule"), 10, "the Network debug capsule")
            let bar = app.homeTabButton("Machines")
            XCTAssertLessThan(cap.frame.maxY, bar.frame.minY + 1, "above the tab bar")
            shot("tabs-8-network-debug-\(dark ? "dark" : "light")")
            app.showHomeTab("Machines")
            XCTAssertTrue(el("netCapsule").waitForExistence(timeout: 5), "on the other tabs too")
            app.terminate()
        }
    }

    /// Needs you's search field, pulled down from the top of the list: its rows that match, by agent and tab.
    func test5NeedsYouSearches() {
        launch()
        wait(el("home.row.Tab bar · review"), 15, "Needs you")
        sleep(1)
        XCTAssertFalse(app.searchFields.firstMatch.exists && app.searchFields.firstMatch.isHittable, "at rest after launch: the search field hidden")
        let field = app.homeSearchField()
        XCTAssertTrue(field.waitForExistence(timeout: 5), "the search field, pulled down")
        XCTAssertTrue(waitFor(3) { field.isHittable }, "a pull-down shows it")
        field.tap()
        field.typeText("bench")
        XCTAssertTrue(el("home.row.Compaction · bench").waitForExistence(timeout: 5), "the row that matches")
        XCTAssertTrue(el("home.row.Tab bar · review").waitForNonExistence(timeout: 5), "only what matches")
        shot("tabs-9-needs-you-search")
        app.terminate()
    }

    func waitFor(_ t: TimeInterval = 15, _ cond: () -> Bool) -> Bool {
        let end = Date().addingTimeInterval(t)
        while Date() < end { if cond() { return true }; RunLoop.current.run(until: Date().addingTimeInterval(0.25)) }
        return cond()
    }
}
