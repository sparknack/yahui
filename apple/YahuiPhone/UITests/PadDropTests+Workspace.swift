import UIKit
import XCTest

// A plate carried onto a workspace's row in the iPad's sidebar, on the debug build's made-up fleet (YAHUI_UITEST_DEMO,
// DemoClient: its runtime lists `pane.move:other_workspace`): meadow's notes shown beside the sidebar's Machines list,
// the repository yahui opened in place so its worktree tab-bar (studio's, the runtime meadow is on) shows; kingfish is
// build-box's, another machine. Let go on tab-bar's row, the chat plate goes into a new tab there and the window
// follows it. Resting there, tab-bar opens and the drag goes on onto its plate or its ＋; let go over nothing after
// that, the window is back on notes. kingfish takes no drop and does not open on a rest (it is dimmed meanwhile: the
// screenshot shows it).
extension PadDropTests {
    /// notes' chat plate and the grid's frame (its two plates side by side), with the sidebar shown beside the window
    /// and tab-bar's row in it.
    func notesBesideTheSidebar() -> (web: XCUIElement, grid: CGRect) {
        app.launchArguments = ["-YahuiReset", "-appearanceTheme", env["YAHUI_THEME"] ?? "light"]
        app.launchEnvironment["YAHUI_UITEST_DEMO"] = "1"
        app.launch()
        let machines = el("sidebar.tab.machines")
        if !machines.waitForExistence(timeout: 20), app.buttons["Show Sidebar"].exists { app.buttons["Show Sidebar"].tap() }
        XCTAssertTrue(machines.waitForExistence(timeout: 10), "the sidebar")
        machines.tap()
        XCTAssertTrue(el("home.row.meadow").waitForExistence(timeout: 20), "the demo workspace in the sidebar")
        el("home.row.meadow").tap()
        XCTAssertTrue(text("notes").waitForExistence(timeout: 15), "meadow's tabs")
        text("notes").tap()
        let toggle = app.buttons.matching(NSPredicate(format: "label == 'Hide Sidebar' OR label == 'Show Sidebar'")).firstMatch
        if toggle.waitForExistence(timeout: 5), toggle.label == "Show Sidebar" { toggle.tap() }
        XCTAssertTrue(el("home.row.yahui").waitForExistence(timeout: 5), "the sidebar beside the window")
        el("home.row.yahui").tap()
        XCTAssertTrue(el("home.row.tab-bar").waitForExistence(timeout: 5), "yahui's worktrees, in place")
        let web = app.webViews.firstMatch
        XCTAssertTrue(web.waitForExistence(timeout: 20), "notes' chat plate")
        sleep(2)
        let w = web.frame
        let grid = CGRect(x: w.maxX - 2 * w.width, y: w.minY, width: 2 * w.width, height: w.height)
        XCTAssertTrue(el("home.row.meadow").isSelected, "meadow is shown")
        return (web, grid)
    }

    /// A point on the chat plate's header.
    func chatHeader(_ web: XCUIElement) -> CGPoint { CGPoint(x: web.frame.minX + 90, y: web.frame.minY - 22) }
    func centre(_ e: XCUIElement) -> CGPoint { CGPoint(x: e.frame.midX, y: e.frame.midY) }

    /// The chat plate lifted from its header and carried over notes' shell plate until the drag is under way (Swap
    /// there): a path to go on from.
    func liftedOverTheShellPlate(_ web: XCUIElement, _ grid: CGRect) -> TouchPath {
        var path = TouchPath(down: screen(chatHeader(web)), hold: 1.2)
        path.move(to: screen(point(grid, 0.25, 0.5)), rest: 2.0)
        return path
    }

    // MARK: - A workspace's row

    /// Let go on tab-bar's row (on the way, without a rest): the chat plate goes into a new tab of tab-bar, alone
    /// there, and the window follows it.
    func testLetGoOnAWorkspaceRowTheMoveGoesIntoANewTabThere() throws {
        let (web, grid) = notesBesideTheSidebar()
        let row = el("home.row.tab-bar")
        var path = liftedOverTheShellPlate(web, grid)
        path.move(to: screen(centre(row)), speed: 900, rest: 0.25)
        try start(path).wait()
        XCTAssertTrue(waitFor(10) { row.isSelected }, "the window followed the pane into tab-bar")
        XCTAssertTrue(waitFor(8) { web.exists && web.frame.width > grid.width * 0.8 },
                      "the chat plate alone in its new tab: \(frame(web)) in \(grid)")
        shot("dropped-on-workspace-row")
        nothingCarried("the drop")
    }

    /// Resting on tab-bar's row opens tab-bar under the finger; on its plate near the foot the glass says Move here
    /// over the lower half, and let go there the chat plate lands below tab-bar's plate. The window stays there.
    func testARestOnARowOpensItAndTheDragGoesOnOntoItsPlate() throws {
        let (web, grid) = notesBesideTheSidebar()
        let row = el("home.row.tab-bar"), meadow = el("home.row.meadow")
        var path = liftedOverTheShellPlate(web, grid)
        path.move(to: screen(centre(row)), rest: 2.5)
        path.move(to: screen(point(grid, 0.5, 0.92)), rest: 4.0)
        let running = try start(path)
        XCTAssertTrue(waitFor(12) { row.isSelected && !meadow.isSelected }, "tab-bar opened under the finger")
        XCTAssertFalse(running.done, "the finger is still down")
        let (held, seen) = glassHolds("Move here", where: { $0.midY > grid.midY && $0.width > grid.width * 0.8 })
        XCTAssertTrue(held, "over tab-bar's plate near its foot: Move here below it (the glass showed \(seen))")
        shot("held-other-workspace-plate")
        XCTAssertFalse(running.done, "the finger is still down")
        try running.wait()
        XCTAssertTrue(waitFor(8) { web.exists && web.frame.minY > grid.midY - 20 && web.frame.width > grid.width * 0.8 },
                      "the chat plate below tab-bar's plate, the whole width: \(frame(web)) in \(grid)")
        XCTAssertTrue(row.isSelected, "the window stays in tab-bar")
        nothingCarried("the drop")
    }

    /// Resting on tab-bar's row, then let go on ＋: a new tab of tab-bar (not of meadow) holds the chat plate.
    func testARestOnARowOpensItAndItsNewTabButtonTakesThePane() throws {
        let (web, grid) = notesBesideTheSidebar()
        let row = el("home.row.tab-bar")
        let plus = app.buttons.matching(NSPredicate(format: "label == 'New Tab'")).firstMatch
        XCTAssertTrue(plus.exists, "＋ in the tab row")
        var path = liftedOverTheShellPlate(web, grid)
        path.move(to: screen(centre(row)), rest: 2.5)
        path.move(to: screen(centre(plus)), rest: 1.5)
        let running = try start(path)
        XCTAssertTrue(waitFor(12) { row.isSelected }, "tab-bar opened under the finger")
        try running.wait()
        XCTAssertTrue(waitFor(8) { row.isSelected && web.exists && web.frame.width > grid.width * 0.8 },
                      "the chat plate alone in a new tab of tab-bar: \(frame(web)) in \(grid)")
        nothingCarried("the drop")
    }

    /// Resting on tab-bar's row, then let go over nothing (the sidebar's Settings button): the drag took nothing, so
    /// the window is back on meadow's notes with both plates as before.
    func testLetGoOverNothingAfterARowOpenedGoesBack() throws {
        let (web, grid) = notesBesideTheSidebar()
        let before = web.frame
        let row = el("home.row.tab-bar"), meadow = el("home.row.meadow")
        var path = liftedOverTheShellPlate(web, grid)
        path.move(to: screen(centre(row)), rest: 2.5)
        path.move(to: screen(centre(el("sidebar.settings"))), speed: 900, rest: 1.5)
        let running = try start(path)
        XCTAssertTrue(waitFor(12) { row.isSelected }, "tab-bar opened under the finger")
        XCTAssertFalse(running.done, "the finger is still down")
        try running.wait()
        XCTAssertTrue(waitFor(8) { meadow.isSelected && !row.isSelected }, "back on meadow")
        XCTAssertTrue(waitFor(8) { web.exists && abs(web.frame.midX - before.midX) < 2 && abs(web.frame.width - before.width) < 2 },
                      "back on notes, both plates as before: \(frame(web)) vs \(before)")
        nothingCarried("the release over nothing")
    }

    /// kingfish is on another machine: while the plate is carried it is dimmed (the screenshot), a rest on it opens
    /// nothing, and let go there nothing is taken: the window stays on notes with both plates as before.
    func testARowOfAnotherMachineTakesNoDropAndDoesNotOpen() throws {
        let (web, grid) = notesBesideTheSidebar()
        let before = web.frame
        let kingfish = el("home.row.kingfish"), meadow = el("home.row.meadow")
        XCTAssertTrue(kingfish.exists, "build-box's kingfish in the list")
        var path = liftedOverTheShellPlate(web, grid)
        path.move(to: screen(centre(kingfish)), rest: 3.0)
        let running = try start(path)
        // Well past the rest that would open a row it can go to, the finger still down.
        let late = running.started.addingTimeInterval(path.duration - 0.8)
        while Date() < late { RunLoop.current.run(until: Date().addingTimeInterval(0.1)) }
        shot("carried-rows-dimmed")
        XCTAssertFalse(running.done, "the finger is still down")
        XCTAssertFalse(kingfish.isSelected, "kingfish did not open")
        XCTAssertTrue(meadow.isSelected, "meadow still shown")
        try running.wait()
        XCTAssertTrue(waitFor(8) { web.exists && abs(web.frame.midX - before.midX) < 2 && abs(web.frame.width - before.width) < 2 },
                      "nothing taken: notes' plates as before: \(frame(web)) vs \(before)")
        nothingCarried("the release on a row it cannot go to")
    }
}
