import UIKit
import XCTest

// A plate carried onto a workspace's row in the iPad's sidebar, on the debug build's made-up fleet (YAHUI_UITEST_DEMO,
// DemoClient: its runtime lists `pane.move:other_workspace`): meadow's notes shown beside the sidebar's All list,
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
    /// plate second either way. `long`: a list longer than its room (a second Herdr on build-box, and studio's Home
    /// group open with two more workspaces, one of them named notes as meadow's tab is).
    func notesBesideTheSidebar(row: String = "tab-bar", long: Bool = false) -> (web: XCUIElement, grid: CGRect, shell: CGPoint) {
        app.launchArguments = ["-YahuiReset", "-appearanceTheme", env["YAHUI_THEME"] ?? "light"]
        app.launchEnvironment["YAHUI_UITEST_DEMO"] = "1"
        if long {
            app.launchEnvironment["YAHUI_UITEST_DEMO_LONG"] = "1"
            app.launchEnvironment["YAHUI_UITEST_DEMO_HOMES"] = "1"
        }
        app.launch()
        let allChip = el("sidebar.tab.all")
        if !allChip.waitForExistence(timeout: 20), app.buttons["Show Sidebar"].exists { app.buttons["Show Sidebar"].tap() }
        XCTAssertTrue(allChip.waitForExistence(timeout: 10), "the sidebar")
        allChip.tap()
        XCTAssertTrue(el("home.row.meadow").waitForExistence(timeout: 20), "the demo workspace in the sidebar")
        el("home.row.meadow").tap()
        XCTAssertTrue(notesTab.waitForExistence(timeout: 15), "meadow's tabs")
        notesTab.tap()
        let toggle = app.buttons.matching(NSPredicate(format: "label == 'Hide Sidebar' OR label == 'Show Sidebar'")).firstMatch
        if toggle.waitForExistence(timeout: 5), toggle.label == "Show Sidebar" { toggle.tap() }
        XCTAssertTrue(el("home.row.yahui").waitForExistence(timeout: 5), "the sidebar beside the window")
        el("home.row.yahui").tap()
        XCTAssertTrue(el("home.row.tab-bar").waitForExistence(timeout: 5), "yahui's worktrees, in place")
        let home = el("home.row.Home")
        if long, home.exists, (home.value as? String) == "collapsed" { home.tap() }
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
        XCTAssertTrue(notesTab.exists, "meadow's notes shown")
        print("PadDropTests notes: chat \(w) \(stacked ? "stacked" : "side by side") grid \(grid) card \(card)")
        return (web, grid, shell)
    }

    /// meadow's notes in the tab row.
    var notesTab: XCUIElement { el("tab.capsule.m-studio-w4-t2") }

    /// The sidebar's list scrolled, slowly and without coasting, until `row` is near the card's middle: a plate carried
    /// to rest within 64 points of the list's top or bottom edge scrolls the list (`CarryEdgeScroll.band`), so the row
    /// would move away under the finger; and a row scrolled out of the card is not made at all. A row already away
    /// from the edges (its middle more than the band and a margin inside the list's frame) is left where it is: a
    /// list at its end has nowhere to go.
    func centreInList(_ row: XCUIElement) {
        let cards = app.descendants(matching: .any).matching(NSPredicate(format: "identifier IN %@", ["sidebar.beside", "sidebar.over"]))
        let card = cards.firstMatch.frame
        let list = app.collectionViews.containing(NSPredicate(format: "identifier BEGINSWITH 'home.row.'")).firstMatch.frame
        let away = { row.exists && row.frame.midY > list.minY + 88 && row.frame.midY < list.maxY - 88 }
        for _ in 0..<10 {
            if away() { break }
            let y = row.exists ? row.frame.midY : card.maxY + 200
            if abs(y - card.midY) < 80 { break }
            let d = max(-200, min(200, y - card.midY))
            let from = at(card.midX, card.midY + d / 2)
            from.press(forDuration: 0.05, thenDragTo: from.withOffset(CGVector(dx: 0, dy: -d)), withVelocity: 250, thenHoldForDuration: 0.4)
            sleep(1)
            // The list is at its end (a short list in a tall card).
            if row.exists, abs(row.frame.midY - y) < 4 { break }
        }
        XCTAssertTrue(away(), "\(row.identifier) away from the list's edges: \(row.exists ? "\(row.frame)" : "-") in \(list)")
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
    /// Pictures: the carried plate resting on the row, the row with the drop target's mark and tab-bar shown beside;
    /// tab-bar's plate held; the drop.
    func testARestOnARowOpensItAndTheDragGoesOnOntoItsPlate() throws {
        let (web, grid, shell) = notesBesideTheSidebar()
        let row = el("home.row.tab-bar"), meadow = el("home.row.meadow")
        var path = liftedOverTheShellPlate(web, shell)
        path.move(to: screen(centre(row)), rest: 4.0)
        path.move(to: screen(point(grid, 0.5, 0.92)), rest: 4.0)
        let running = try start(path)
        XCTAssertTrue(waitFor(12) { picked(row) && !picked(meadow) }, "tab-bar opened under the finger")
        XCTAssertFalse(running.done, "the finger is still down")
        shot("carried-over-workspace-row")
        XCTAssertFalse(running.done, "the finger is still down")
        let (held, seen) = glassHolds("Move here", where: { $0.midY > grid.midY && $0.width > grid.width * 0.8 })
        XCTAssertTrue(held, "over tab-bar's plate near its foot: Move here below it (the glass showed \(seen))")
        shot("held-other-workspace-plate")
        XCTAssertFalse(running.done, "the finger is still down")
        try running.wait()
        // As it lands: the plates' pictures at one scale, none squashed.
        shot("landing-on-workspace-plate")
        sleep(1)
        shot("dropped-on-workspace-plate")
        // Back on notes the chat plate is below its shell plate too (stacked on the 11-inch): notes' tab is not shown.
        XCTAssertTrue(waitFor(8) { picked(row) && !self.text("notes").exists },
                      "the window stays in tab-bar: tab-bar \(picked(row) ? "" : "not ")picked, notes \(text("notes").exists ? "" : "not ")shown")
        XCTAssertTrue(waitFor(8) { web.exists && web.frame.minY > grid.midY - 20 && web.frame.width > grid.width * 0.8 },
                      "the chat plate below tab-bar's plate, the whole width: \(frame(web)) in \(grid)")
        nothingCarried("the drop")
    }

    /// The share of ＋'s round button, off the glyph's two strokes, drawn in ink (much darker than the button's own
    /// ground): none for the ＋ glyph on its glass; any other picture drawn there has ink all over.
    func inkOffThePlus(_ plus: XCUIElement) -> Double {
        plus.screenshot().image.cgImage.map(inkOffThePlus(in:)) ?? .nan
    }

    /// The same, read off the screen's picture at ＋'s rect `r` (window points) as it is drawn now, without waiting
    /// for the app to be idle. The picture is turned upright first: the screen's own pixels stay in the device's
    /// portrait order whichever way it is held.
    func inkOffThePlus(at r: CGRect) -> Double {
        let shot = upright()
        guard let full = shot.cgImage else { return .nan }
        let k = CGFloat(full.width) / shot.size.width
        return full.cropping(to: CGRect(x: r.minX * k, y: r.minY * k, width: r.width * k, height: r.height * k)).map(inkOffThePlus(in:)) ?? .nan
    }

    func inkOffThePlus(in cg: CGImage) -> Double {
        let n = min(cg.width, cg.height)
        guard n > 8, let square = cg.cropping(to: CGRect(x: (cg.width - n) / 2, y: (cg.height - n) / 2, width: n, height: n))
        else { return .nan }
        var px = [UInt8](repeating: 0, count: n * n)
        let drawn = px.withUnsafeMutableBytes { buf -> Bool in
            guard let g = CGContext(data: buf.baseAddress, width: n, height: n, bitsPerComponent: 8, bytesPerRow: n,
                                    space: CGColorSpaceCreateDeviceGray(), bitmapInfo: CGImageAlphaInfo.none.rawValue)
            else { return false }
            g.draw(square, in: CGRect(x: 0, y: 0, width: n, height: n))
            return true
        }
        guard drawn else { return .nan }
        let c = Double(n - 1) / 2, r = Double(n) * 0.4, stroke = Double(n) * 0.1
        var inside: [UInt8] = [], off: [UInt8] = []
        for y in 0..<n {
            for x in 0..<n {
                let dx = Double(x) - c, dy = Double(y) - c
                guard dx * dx + dy * dy <= r * r else { continue }
                inside.append(px[y * n + x])
                if abs(dx) > stroke && abs(dy) > stroke { off.append(px[y * n + x]) }
            }
        }
        guard !off.isEmpty else { return .nan }
        let ground = Int(inside.sorted()[inside.count / 2])
        return Double(off.filter { Int($0) < ground - 40 }.count) / Double(off.count)
    }

    /// ＋ in the tab row shows its glyph on its glass and nothing else, as launched and in tab-bar's row, before any
    /// drag.
    func testTheNewTabButtonShowsOnlyItsPlus() throws {
        _ = notesBesideTheSidebar()
        let plus = app.buttons.matching(NSPredicate(format: "label == 'New Tab'")).firstMatch
        XCTAssertTrue(plus.waitForExistence(timeout: 5), "＋ in meadow's tab row")
        sleep(1)
        let launched = inkOffThePlus(plus)
        shot("plus-launched")
        let row = el("home.row.tab-bar")
        row.tap()
        XCTAssertTrue(waitFor(8) { self.picked(row) } && plus.waitForExistence(timeout: 5), "tab-bar shown, ＋ in its tab row")
        sleep(1)
        let shown = inkOffThePlus(plus)
        shot("plus-before-drag")
        print("PadDropTests plus ink: launched \(launched), tab-bar \(shown), ＋ \(frame(plus))")
        XCTAssertLessThan(launched, 0.01, "only the ＋ glyph in meadow's ＋: ink \(launched)")
        XCTAssertLessThan(shown, 0.01, "only the ＋ glyph in tab-bar's ＋: ink \(shown)")
    }

    /// Resting on tab-bar's row, then let go on ＋: a new tab of tab-bar (not of meadow) holds the chat plate.
    func testARestOnARowOpensItAndItsNewTabButtonTakesThePane() throws {
        let (web, grid, shell) = notesBesideTheSidebar()
        let row = el("home.row.tab-bar")
        let plus = app.buttons.matching(NSPredicate(format: "label == 'New Tab'")).firstMatch
        // ＋ follows the shown workspace's tabs: where it is in tab-bar's tab row, seen by showing tab-bar once.
        row.tap()
        XCTAssertTrue(waitFor(8) { self.picked(row) } && plus.waitForExistence(timeout: 5), "tab-bar shown, ＋ in its tab row")
        let plusAt = centre(plus), plusRect = plus.frame
        el("home.row.meadow").tap()
        XCTAssertTrue(text("notes").waitForExistence(timeout: 10), "meadow's tabs")
        text("notes").tap()
        XCTAssertTrue(waitFor(8) { web.exists && self.picked(self.el("home.row.meadow")) }, "back on notes")
        sleep(1)
        let rowAt = frame(row)
        var path = liftedOverTheShellPlate(web, shell)
        path.move(to: screen(centre(row)), rest: 2.5)
        path.move(to: screen(plusAt), rest: 1.5)
        let running = try start(path)
        XCTAssertTrue(waitFor(12) { picked(row) }, "tab-bar opened under the finger")
        print("PadDropTests plus: tab-bar picked \(Date().timeIntervalSince(running.started)) s in; row \(rowAt) then \(frame(row)); ＋ at \(plusAt)")
        shot("plus-row-opened")
        let held = running.started.addingTimeInterval(path.duration - 0.4)
        while Date() < held { RunLoop.current.run(until: Date().addingTimeInterval(0.05)) }
        shot("plus-held")
        try running.wait()
        // A second after the drop, off the screen as drawn (no wait for the app to be idle): ＋ shows only its glyph,
        // no picture of the carried plate is left in it.
        let dropped = Date()
        while Date() < dropped.addingTimeInterval(1) { RunLoop.current.run(until: Date().addingTimeInterval(0.02)) }
        let ink = inkOffThePlus(at: plusRect)
        shot("plus-dropped")
        XCTAssertTrue(waitFor(8) { picked(row) && !self.text("notes").exists && web.exists && web.frame.width > grid.width * 0.8
                && web.frame.height > grid.height * 0.8 },
                      "the chat plate alone in a new tab of tab-bar: \(frame(web)) in \(grid)")
        nothingCarried("the drop")
        print("PadDropTests plus: ink a second after the drop \(ink)")
        XCTAssertLessThan(ink, 0.01, "only the ＋ glyph in ＋ a second after the drop: ink \(ink)")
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
    /// and the sidebar closes under the finger, the row with it; the drag goes on onto tab-bar's tab in the tab row
    /// (its plate is too small there for a half below it), and let go there the chat plate goes into that tab. The
    /// sidebar stays closed; shown again, it has tab-bar's row picked. Pictures: portrait-sidebar-closed,
    /// portrait-held-on-tab, portrait-dropped.
    func testInPortraitARestOnARowClosesTheSidebarOverThePlatesAndTheDragGoesOn() throws {
        app.launchArguments = ["-YahuiReset", "-appearanceTheme", env["YAHUI_THEME"] ?? "light"]
        app.launchEnvironment["YAHUI_UITEST_DEMO"] = "1"
        app.launch()
        let allChip = el("sidebar.tab.all")
        let toggle = app.buttons.matching(NSPredicate(format: "label == 'Hide Sidebar' OR label == 'Show Sidebar'")).firstMatch
        if !allChip.waitForExistence(timeout: 20), toggle.exists, toggle.label == "Show Sidebar" { toggle.tap() }
        XCTAssertTrue(allChip.waitForExistence(timeout: 10), "the sidebar")
        largestTerminalFont()
        allChip.tap()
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
        // tab-bar has one tab: once it shows, its capsule spans the tab row, where meadow's notes is now.
        XCTAssertTrue(text("notes").exists, "meadow's tab row")
        let tabRow = CGPoint(x: win.midX, y: text("notes").frame.midY)
        var path = TouchPath(down: screen(chatHeader(web)), hold: 1.2)
        path.move(to: screen(CGPoint(x: win.maxX - 120, y: win.midY)), rest: 1.0)
        path.tap(screen(button))
        path.rest(1.2)
        path.move(to: screen(rowAt))
        let onRow = path.duration
        path.rest(2.5)
        path.move(to: screen(tabRow), rest: 2.5)
        let running = try start(path)
        XCTAssertTrue(waitFor(8) { over.exists }, "the second finger's tap opened the sidebar over the plates, the plate carried")
        XCTAssertTrue(waitFor(10) { !over.exists }, "the rest on tab-bar's row closed the sidebar")
        print("PadDropTests portrait: the sidebar closed \(Date().timeIntervalSince(running.started)) s in (on the row at \(onRow) s)")
        shot("portrait-sidebar-closed")
        XCTAssertFalse(running.done, "the finger is still down")
        let onTab = running.started.addingTimeInterval(path.duration - 0.6)
        while Date() < onTab { RunLoop.current.run(until: Date().addingTimeInterval(0.05)) }
        shot("portrait-held-on-tab")
        XCTAssertFalse(running.done, "the finger is still down")
        try running.wait()
        sleep(1)
        XCTAssertTrue(waitFor(8) { web.exists && !self.text("notes").exists },
                      "the chat plate in tab-bar's tab, meadow's tabs not shown: chat \(frame(web)), notes \(text("notes").exists ? "" : "not ")shown")
        nothingCarried("the drop")
        XCTAssertFalse(over.exists, "the sidebar stays closed after the drop")
        shot("portrait-dropped")
        toggle.tap()
        XCTAssertTrue(over.waitForExistence(timeout: 5) && row.waitForExistence(timeout: 5), "the sidebar shown again")
        XCTAssertTrue(picked(row), "tab-bar is the workspace shown")
    }

    // MARK: - The list under a carried plate

    /// `e`'s frame read at each of `times` (seconds from the touch down of `running`), nil where it is not on screen.
    func frames(_ e: XCUIElement, _ running: TouchPath.Running, at times: [TimeInterval]) -> [(at: Date, frame: CGRect?)] {
        times.map { t in
            let when = running.started.addingTimeInterval(t)
            while Date() < when { RunLoop.current.run(until: Date().addingTimeInterval(0.05)) }
            let f = MainActor.assumeIsolated { try? e.snapshot().frame }
            return (Date(), f)
        }
    }

    /// While a plate is carried the sidebar's list (longer than its room) moves only near its top and bottom edges.
    /// Resting over a row in the list's middle, the rows stay where they are: kingfish (another machine's: it takes
    /// nothing and opens nothing), and tab-bar (it opens). Resting just inside the list's top edge (the list scrolled
    /// down a little first), the list scrolls back slowly, so the rows above come under the finger. Let go over
    /// nothing, the window is back on notes. Picture: the plate resting on tab-bar's row, the list still.
    func testTheListMovesOnlyNearItsEdgesUnderACarriedPlate() throws {
        let (web, _, shell) = notesBesideTheSidebar(row: "kingfish", long: true)
        let kingfish = el("home.row.kingfish"), row = el("home.row.tab-bar")
        let settings = centre(el("sidebar.settings"))
        func still(_ e: XCUIElement, _ before: CGRect, _ seen: [(at: Date, frame: CGRect?)], _ what: String) {
            for (i, s) in seen.enumerated() {
                XCTAssertTrue(s.frame.map { abs($0.minY - before.minY) < 2 } ?? false,
                              "\(what): the row stays under the finger (read \(i)): \(s.frame.map { "\($0)" } ?? "not on screen") vs \(before)")
            }
        }

        // kingfish: nothing opens, the list stays.
        let kingfishAt = kingfish.frame
        var path = liftedOverTheShellPlate(web, shell)
        path.move(to: screen(centre(kingfish)))
        let onKingfish = path.duration
        path.rest(5.0)
        path.move(to: screen(settings), speed: 900, rest: 1.0)
        var running = try start(path)
        let overKingfish = frames(kingfish, running, at: [onKingfish + 1.2, onKingfish + 2.4, onKingfish + 3.6])
        print("PadDropTests list: kingfish \(kingfishAt) then \(overKingfish.map { ($0.at.timeIntervalSince(running.started), $0.frame) })")
        still(kingfish, kingfishAt, overKingfish, "resting on kingfish")
        try running.wait()
        XCTAssertTrue(waitFor(8) { self.notesTab.exists && web.exists }, "back on notes")
        nothingCarried("the release over nothing")

        // tab-bar: it opens, the list stays; then near the list's top edge it scrolls back, slowly.
        centreInList(row)
        // The list at its start, then scrolled down 80 points, both slowly and without coasting, so near its top edge
        // it has somewhere to go back to; tab-bar stays away from the edges.
        let list = app.collectionViews.containing(NSPredicate(format: "identifier BEGINSWITH 'home.row.'")).firstMatch
        XCTAssertTrue(list.exists, "the sidebar's list")
        let atStart = at(list.frame.midX, list.frame.midY - 40)
        atStart.press(forDuration: 0.05, thenDragTo: atStart.withOffset(CGVector(dx: 0, dy: 240)), withVelocity: 250, thenHoldForDuration: 0.4)
        sleep(1)
        let before = row.frame
        let from = at(list.frame.midX, list.frame.midY + 40)
        from.press(forDuration: 0.05, thenDragTo: from.withOffset(CGVector(dx: 0, dy: -80)), withVelocity: 250, thenHoldForDuration: 0.4)
        sleep(1)
        let rowAt = row.frame
        XCTAssertGreaterThan(before.minY - rowAt.minY, 40, "the list scrolled down: \(before) then \(rowAt)")
        // Inside the list's top edge (its frame, under the search field and the chips), where it scrolls back slowly.
        let top = CGPoint(x: rowAt.midX, y: list.frame.minY + 44)
        path = liftedOverTheShellPlate(web, shell)
        path.move(to: screen(centre(row)))
        let onRow = path.duration
        path.rest(5.0)
        path.move(to: screen(top), speed: 900)
        let onEdge = path.duration
        path.rest(4.0)
        path.move(to: screen(settings), speed: 900, rest: 1.0)
        running = try start(path)
        let overRow = frames(row, running, at: [onRow + 1.2, onRow + 2.4, onRow + 3.6])
        shot("list-still-under-carried-plate")
        XCTAssertTrue(picked(row), "tab-bar opened under the finger")
        let atEdge = frames(row, running, at: [onEdge + 1.0, onEdge + 2.6])
        print("PadDropTests list: tab-bar \(rowAt) then \(overRow.map { ($0.at.timeIntervalSince(running.started), $0.frame) }); at the top \(top): \(atEdge.map { ($0.at.timeIntervalSince(running.started), $0.frame) })")
        still(row, rowAt, overRow, "resting on tab-bar")
        if let a = atEdge[0].frame, let b = atEdge[1].frame {
            let speed = (b.minY - a.minY) / atEdge[1].at.timeIntervalSince(atEdge[0].at)
            XCTAssertGreaterThan(b.minY - a.minY, 12, "near the list's top it scrolls back: \(a) then \(b)")
            XCTAssertLessThan(speed, 500, "slowly: \(speed) pt/s")
        } else {
            XCTFail("tab-bar's row on screen while resting near the top: \(atEdge.map { $0.frame })")
        }
        try running.wait()
        XCTAssertTrue(waitFor(8) { self.notesTab.exists && web.exists }, "back on notes")
        nothingCarried("the release over nothing")
    }
}
