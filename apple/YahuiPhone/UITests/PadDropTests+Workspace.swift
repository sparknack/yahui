import UIKit
import XCTest

// A plate carried onto a workspace's row in the iPad's sidebar, on the debug build's made-up fleet (YAHUI_UITEST_DEMO,
// DemoClient: its runtime lists `pane.move:other_workspace`): meadow's notes shown beside the sidebar's Machines list,
// the repository yahui opened in place so its worktree tab-bar (studio's, the runtime meadow is on) shows; kingfish is
// build-box's, another machine. Let go on tab-bar's row, the chat plate goes into a new tab there and the window
// follows it. Resting there, tab-bar opens and the drag goes on onto its plate or its ＋; let go over nothing after
// that, the window is back on notes. kingfish takes no drop and does not open on a rest (it is dimmed meanwhile: the
// screenshot shows it). With the sidebar over the plates (portrait, the largest terminal font), a rest on a row also
// closes the sidebar, and the drag goes on onto the plates it uncovers.
extension PadDropTests {
    /// notes' chat plate, the grid's frame and a point over its shell plate, with the sidebar shown beside the window
    /// and `row` (tab-bar's by default) near the middle of its list (`centreInList`). The two plates are side by side,
    /// or stacked where the room beside the sidebar is too narrow for them side by side (the 11-inch iPad): the chat
    /// plate second either way.
    func notesBesideTheSidebar(row: String = "tab-bar") -> (web: XCUIElement, grid: CGRect, shell: CGPoint) {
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
        centreInList(el("home.row.\(row)"))
        let web = app.webViews.firstMatch
        XCTAssertTrue(web.waitForExistence(timeout: 20), "notes' chat plate")
        sleep(2)
        let w = web.frame, card = el("sidebar.beside").frame
        // Stacked: the chat plate the whole width under the shell plate, each with its header and the gap between.
        let stacked = w.width > (win.maxX - card.maxX) * 0.7
        let top = stacked ? w.minY - 52 - w.height : w.minY
        let grid = stacked ? CGRect(x: w.minX, y: top, width: w.width, height: w.maxY - top)
                           : CGRect(x: w.maxX - 2 * w.width, y: w.minY, width: 2 * w.width, height: w.height)
        let shell = stacked ? CGPoint(x: w.midX, y: top + w.height / 2) : CGPoint(x: grid.minX + w.width / 2, y: w.midY)
        XCTAssertTrue(text("notes").exists, "meadow's notes shown")
        print("PadDropTests notes: chat \(w) \(stacked ? "stacked" : "side by side") grid \(grid) card \(card)")
        return (web, grid, shell)
    }

    /// The sidebar's list scrolled, slowly and without coasting, until `row` is near the card's middle: a plate carried
    /// to rest near the list's top or bottom edge scrolls the list (the system's autoscroll of a drag), so the row
    /// would move away under the finger; and a row scrolled out of the card is not made at all.
    func centreInList(_ row: XCUIElement) {
        let cards = app.descendants(matching: .any).matching(NSPredicate(format: "identifier IN %@", ["sidebar.beside", "sidebar.over"]))
        let card = cards.firstMatch.frame
        for _ in 0..<10 {
            let y = row.exists ? row.frame.midY : card.maxY + 200
            if abs(y - card.midY) < 80 { break }
            let d = max(-200, min(200, y - card.midY))
            let from = at(card.midX, card.midY + d / 2)
            from.press(forDuration: 0.05, thenDragTo: from.withOffset(CGVector(dx: 0, dy: -d)), withVelocity: 250, thenHoldForDuration: 0.4)
            sleep(1)
            // The list is at its end (a short list in a tall card).
            if row.exists, abs(row.frame.midY - y) < 4 { break }
        }
        XCTAssertTrue(row.exists && row.frame.minY > card.minY + 120 && row.frame.maxY < card.maxY - 160,
                      "\(row.identifier) away from the list's edges: \(row.exists ? "\(row.frame)" : "-") in \(card)")
    }

    /// The row's picked mark, false while it is not on screen (reading `isSelected` then fails the test itself).
    func picked(_ e: XCUIElement) -> Bool {
        MainActor.assumeIsolated { (try? e.snapshot().isSelected) ?? false }
    }

    /// A point on the chat plate's header.
    func chatHeader(_ web: XCUIElement) -> CGPoint { CGPoint(x: web.frame.minX + 90, y: web.frame.minY - 22) }
    func centre(_ e: XCUIElement) -> CGPoint { CGPoint(x: e.frame.midX, y: e.frame.midY) }

    /// The chat plate lifted from its header and carried over notes' shell plate (`shell`) until the drag is under
    /// way (Swap there): a path to go on from.
    func liftedOverTheShellPlate(_ web: XCUIElement, _ shell: CGPoint) -> TouchPath {
        var path = TouchPath(down: screen(chatHeader(web)), hold: 1.2)
        path.move(to: screen(shell), rest: 2.0)
        return path
    }

    // MARK: - A workspace's row

    /// Let go on tab-bar's row (on the way, without a rest): the chat plate goes into a new tab of tab-bar, alone
    /// there, and the window follows it.
    func testLetGoOnAWorkspaceRowTheMoveGoesIntoANewTabThere() throws {
        let (web, grid, shell) = notesBesideTheSidebar()
        let row = el("home.row.tab-bar")
        var path = liftedOverTheShellPlate(web, shell)
        path.move(to: screen(centre(row)), speed: 900, rest: 0.25)
        try start(path).wait()
        XCTAssertTrue(waitFor(10) { picked(row) }, "the window followed the pane into tab-bar")
        XCTAssertTrue(waitFor(8) { web.exists && web.frame.width > grid.width * 0.8 && web.frame.height > grid.height * 0.8 },
                      "the chat plate alone in its new tab: \(frame(web)) in \(grid)")
        shot("dropped-on-workspace-row")
        nothingCarried("the drop")
    }

    /// Resting on tab-bar's row opens tab-bar under the finger; on its plate near the foot the glass says Move here
    /// over the lower half, and let go there the chat plate lands below tab-bar's plate. The window stays there.
    /// Pictures: the row under the finger with the drop target's mark, before it opens; tab-bar's plate held.
    func testARestOnARowOpensItAndTheDragGoesOnOntoItsPlate() throws {
        let (web, grid, shell) = notesBesideTheSidebar()
        let row = el("home.row.tab-bar"), meadow = el("home.row.meadow")
        var path = liftedOverTheShellPlate(web, shell)
        path.move(to: screen(centre(row)))
        let onRow = path.duration
        path.rest(2.5)
        path.move(to: screen(point(grid, 0.5, 0.92)), rest: 4.0)
        let running = try start(path)
        let marked = running.started.addingTimeInterval(onRow + 0.3)
        while Date() < marked { RunLoop.current.run(until: Date().addingTimeInterval(0.05)) }
        shot("carried-over-workspace-row")
        XCTAssertTrue(waitFor(12) { picked(row) && !picked(meadow) }, "tab-bar opened under the finger")
        XCTAssertFalse(running.done, "the finger is still down")
        let (held, seen) = glassHolds("Move here", where: { $0.midY > grid.midY && $0.width > grid.width * 0.8 })
        XCTAssertTrue(held, "over tab-bar's plate near its foot: Move here below it (the glass showed \(seen))")
        shot("held-other-workspace-plate")
        XCTAssertFalse(running.done, "the finger is still down")
        try running.wait()
        XCTAssertTrue(waitFor(8) { web.exists && web.frame.minY > grid.midY - 20 && web.frame.width > grid.width * 0.8 },
                      "the chat plate below tab-bar's plate, the whole width: \(frame(web)) in \(grid)")
        XCTAssertTrue(picked(row), "the window stays in tab-bar")
        nothingCarried("the drop")
    }

    /// Resting on tab-bar's row, then let go on ＋: a new tab of tab-bar (not of meadow) holds the chat plate.
    func testARestOnARowOpensItAndItsNewTabButtonTakesThePane() throws {
        let (web, grid, shell) = notesBesideTheSidebar()
        let row = el("home.row.tab-bar")
        let plus = app.buttons.matching(NSPredicate(format: "label == 'New Tab'")).firstMatch
        // ＋ follows the shown workspace's tabs: where it is in tab-bar's tab row, seen by showing tab-bar once.
        row.tap()
        XCTAssertTrue(waitFor(8) { self.picked(row) } && plus.waitForExistence(timeout: 5), "tab-bar shown, ＋ in its tab row")
        let plusAt = centre(plus)
        el("home.row.meadow").tap()
        XCTAssertTrue(text("notes").waitForExistence(timeout: 10), "meadow's tabs")
        text("notes").tap()
        XCTAssertTrue(waitFor(8) { web.exists && self.picked(self.el("home.row.meadow")) }, "back on notes")
        sleep(1)
        var path = liftedOverTheShellPlate(web, shell)
        path.move(to: screen(centre(row)), rest: 2.5)
        path.move(to: screen(plusAt), rest: 1.5)
        let running = try start(path)
        XCTAssertTrue(waitFor(12) { picked(row) }, "tab-bar opened under the finger")
        try running.wait()
        XCTAssertTrue(waitFor(8) { picked(row) && web.exists && web.frame.width > grid.width * 0.8 && web.frame.height > grid.height * 0.8 },
                      "the chat plate alone in a new tab of tab-bar: \(frame(web)) in \(grid)")
        nothingCarried("the drop")
    }

    /// Resting on tab-bar's row, then let go over nothing (the sidebar's Settings button): the drag took nothing, so
    /// the window is back on meadow's notes with both plates as before.
    func testLetGoOverNothingAfterARowOpenedGoesBack() throws {
        let (web, grid, shell) = notesBesideTheSidebar()
        let before = web.frame
        let row = el("home.row.tab-bar"), meadow = el("home.row.meadow")
        var path = liftedOverTheShellPlate(web, shell)
        path.move(to: screen(centre(row)), rest: 2.5)
        path.move(to: screen(centre(el("sidebar.settings"))), speed: 900, rest: 1.5)
        let running = try start(path)
        XCTAssertTrue(waitFor(12) { picked(row) }, "tab-bar opened under the finger")
        XCTAssertFalse(running.done, "the finger is still down")
        try running.wait()
        XCTAssertTrue(waitFor(8) { self.text("notes").exists }, "back on meadow (its tabs; its row may have scrolled away under the finger near the list's foot)")
        XCTAssertTrue(waitFor(8) { web.exists && abs(web.frame.midX - before.midX) < 2 && abs(web.frame.width - before.width) < 2 },
                      "back on notes, both plates as before: \(frame(web)) vs \(before)")
        nothingCarried("the release over nothing")
    }

    /// kingfish is on another machine: while the plate is carried it is dimmed (the screenshot), a rest on it opens
    /// nothing, and let go there nothing is taken: the window stays on notes with both plates as before.
    func testARowOfAnotherMachineTakesNoDropAndDoesNotOpen() throws {
        let (web, grid, shell) = notesBesideTheSidebar(row: "kingfish")
        let before = web.frame
        let kingfish = el("home.row.kingfish")
        XCTAssertTrue(kingfish.exists, "build-box's kingfish in the list")
        var path = liftedOverTheShellPlate(web, shell)
        path.move(to: screen(centre(kingfish)), rest: 3.0)
        let running = try start(path)
        // Well past the rest that would open a row it can go to, the finger still down.
        let late = running.started.addingTimeInterval(path.duration - 0.8)
        while Date() < late { RunLoop.current.run(until: Date().addingTimeInterval(0.1)) }
        shot("carried-rows-dimmed")
        XCTAssertFalse(running.done, "the finger is still down")
        XCTAssertFalse(picked(kingfish), "kingfish did not open")
        XCTAssertTrue(text("notes").exists, "meadow's notes still shown")
        try running.wait()
        XCTAssertTrue(waitFor(8) { web.exists && abs(web.frame.midX - before.midX) < 2 && abs(web.frame.width - before.width) < 2 },
                      "nothing taken: notes' plates as before: \(frame(web)) vs \(before)")
        nothingCarried("the release on a row it cannot go to")
    }

    // MARK: - The sidebar over the plates

    /// Settings › Terminal › Font Size at its largest: in portrait no plate at the fold threshold fits beside the
    /// sidebar, so it lies over the plates there (`SidebarFit`); in landscape it stays beside them.
    func largestTerminalFont() {
        el("sidebar.settings").tap()
        XCTAssertTrue(el("settings.terminal").waitForExistence(timeout: 5), "Settings › Terminal")
        el("settings.terminal").tap()
        XCTAssertTrue(el("settings.terminalFontSize").waitForExistence(timeout: 5), "Terminal › Font Size")
        let more = app.buttons.matching(NSPredicate(format: "label CONTAINS[c] 'increment'")).firstMatch
        XCTAssertTrue(more.exists, "the font size's + button")
        for _ in 0..<16 where more.isEnabled { more.tap() }
        print("PadDropTests font size: \(el("settings.terminalFontSize").debugDescription)")
        el("settings.done").tap()
        XCTAssertTrue(waitFor(5) { !self.el("settings.terminalFontSize").exists }, "Settings closed")
    }

    /// Portrait, the sidebar over the plates (`largestTerminalFont`): the chat plate lifted from its header, a
    /// second finger opens the sidebar by its button, and the carried plate rests on tab-bar's row: tab-bar opens
    /// and the sidebar closes under the finger, the row with it; the drag goes on onto tab-bar's plate (Move here
    /// near its foot), and let go there the chat plate lands below it. The sidebar stays closed; shown again, it has
    /// tab-bar's row picked. Pictures: portrait-carried-over-row, portrait-held-other-workspace-plate,
    /// portrait-dropped.
    func testInPortraitARestOnARowClosesTheSidebarOverThePlatesAndTheDragGoesOn() throws {
        app.launchArguments = ["-YahuiReset", "-appearanceTheme", env["YAHUI_THEME"] ?? "light"]
        app.launchEnvironment["YAHUI_UITEST_DEMO"] = "1"
        app.launch()
        let machines = el("sidebar.tab.machines")
        let toggle = app.buttons.matching(NSPredicate(format: "label == 'Hide Sidebar' OR label == 'Show Sidebar'")).firstMatch
        if !machines.waitForExistence(timeout: 20), toggle.exists, toggle.label == "Show Sidebar" { toggle.tap() }
        XCTAssertTrue(machines.waitForExistence(timeout: 10), "the sidebar")
        largestTerminalFont()
        machines.tap()
        XCTAssertTrue(el("home.row.meadow").waitForExistence(timeout: 20), "the demo workspace in the sidebar")
        el("home.row.meadow").tap()
        XCTAssertTrue(text("notes").waitForExistence(timeout: 15), "meadow's tabs")
        text("notes").tap()
        el("home.row.yahui").tap()
        XCTAssertTrue(el("home.row.tab-bar").waitForExistence(timeout: 5), "yahui's worktrees, in place")
        XCUIDevice.shared.orientation = .portrait
        sleep(3)
        defer { XCUIDevice.shared.orientation = .landscapeLeft }
        let over = el("sidebar.over"), row = el("home.row.tab-bar")
        XCTAssertTrue(waitFor(5) { !self.el("sidebar.beside").exists && !over.exists }, "portrait: the sidebar went away")
        XCTAssertTrue(toggle.waitForExistence(timeout: 5) && toggle.label == "Show Sidebar", "the sidebar button")
        let button = centre(toggle)
        // Shown once to find the row, and closed again by a tap beside it.
        toggle.tap()
        XCTAssertTrue(over.waitForExistence(timeout: 5), "portrait at \(win.width) pt: the sidebar over the plates")
        XCTAssertTrue(row.waitForExistence(timeout: 5), "tab-bar's row in it")
        centreInList(row)
        let rowAt = centre(row), card = over.frame
        at(card.maxX + (win.maxX - card.maxX) / 2 - win.minX, win.height * 0.6).tap()
        XCTAssertTrue(waitFor(5) { !over.exists }, "closed by a tap beside it")
        // At that font notes' two plates do not fit side by side upright: one is folded to its header; the chat
        // plate's header unfolds it.
        let web = app.webViews.firstMatch
        if !web.waitForExistence(timeout: 5) { text("Scratch").tap() }
        XCTAssertTrue(web.waitForExistence(timeout: 10), "notes' chat plate")
        sleep(1)
        let foot = CGPoint(x: win.midX, y: win.minY + win.height * 0.88)
        var path = TouchPath(down: screen(chatHeader(web)), hold: 1.2)
        path.move(to: screen(CGPoint(x: win.maxX - 120, y: win.midY)), rest: 1.0)
        path.tap(screen(button))
        path.rest(1.2)
        path.move(to: screen(rowAt))
        let onRow = path.duration
        path.rest(2.5)
        path.move(to: screen(foot), rest: 4.0)
        let running = try start(path)
        XCTAssertTrue(waitFor(8) { over.exists }, "the second finger's tap opened the sidebar over the plates, the plate carried")
        let marked = running.started.addingTimeInterval(onRow + 0.3)
        while Date() < marked { RunLoop.current.run(until: Date().addingTimeInterval(0.05)) }
        shot("portrait-carried-over-row")
        XCTAssertTrue(waitFor(10) { !over.exists }, "the rest on tab-bar's row closed the sidebar")
        XCTAssertFalse(running.done, "the finger is still down")
        let w = win
        let (held, seen) = glassHolds("Move here", where: { $0.midY > w.midY && $0.width > w.width * 0.7 })
        XCTAssertTrue(held, "over tab-bar's plate near its foot: Move here below it (the glass showed \(seen))")
        shot("portrait-held-other-workspace-plate")
        XCTAssertFalse(running.done, "the finger is still down")
        try running.wait()
        XCTAssertTrue(waitFor(8) { web.exists && web.frame.minY > w.midY - 40 && web.frame.width > w.width * 0.7 },
                      "the chat plate below tab-bar's plate, the whole width: \(frame(web)) in \(w)")
        nothingCarried("the drop")
        XCTAssertFalse(over.exists, "the sidebar stays closed after the drop")
        shot("portrait-dropped")
        toggle.tap()
        XCTAssertTrue(over.waitForExistence(timeout: 5) && row.waitForExistence(timeout: 5), "the sidebar shown again")
        XCTAssertTrue(picked(row), "tab-bar is the workspace shown")
    }
}
