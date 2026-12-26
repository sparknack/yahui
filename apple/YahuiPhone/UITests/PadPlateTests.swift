import UIKit
import XCTest

// The iPad's plates by touch on the debug build's made-up fleet (YAHUI_UITEST_DEMO, DemoClient: no hub),
// workspace meadow: bench, logs, notes (a shell plate, then a chat plate), deploy, docs; the sidebar hidden.
// A plate carried onto a tab that springs open and let go over the status bar (the system cancels the
// drag) leaves the app running with nothing carried, back on the tab it began in; let go over the status bar with its tab still shown,
// the plate is at its place once the finger is up; a long press on a header lifts the whole plate and shows no menu; a
// flick after a 1.2 s rest starts the drag, also after a release over nothing; every plate has •••, folded ones too, and •••
// on a plate that is not focused opens that pane's menu and leaves the focus where it is; a pointer's secondary click on a
// header opens the same menu as •••; a double tap on a header maximizes the plate and restores it; a disabled menu item
// says why under its title; Rename… asks in an alert and says when the name is taken; with two chat plates stacked
// (YAHUI_UITEST_DEMO_CHATS: kingfish's tab, the sidebar shown) and the keyboard up, the focused plate's box is above the
// keyboard and the other plate's header in view and tappable, whichever is focused. The app's recorded events and frames
// come from the debug bridge (YAHUI_CTL). With YAHUI_FRAMES set the moves are slow and the test writes what the
// finger does into `$YAHUI_FRAMES/filming` for frames taken from outside; YAHUI_THEME picks light or dark.

final class PadPlateTests: XCTestCase {
    let env = ProcessInfo.processInfo.environment
    var app: XCUIApplication!
    var film: Bool { env["YAHUI_FRAMES"] != nil }

    override func setUpWithError() throws {
        try XCTSkipIf(UIDevice.current.userInterfaceIdiom != .pad, "iPad only")
        continueAfterFailure = false
        app = XCUIApplication()
        XCUIDevice.shared.orientation = .landscapeLeft
    }

    func el(_ id: String) -> XCUIElement { app.descendants(matching: .any).matching(identifier: id).firstMatch }
    func text(_ label: String) -> XCUIElement {
        app.descendants(matching: .any).matching(NSPredicate(format: "label == %@", label)).firstMatch
    }
    /// Any element whose label or value contains `words` (an alert's message).
    func saying(_ words: String) -> XCUIElement {
        app.descendants(matching: .any).matching(NSPredicate(format: "label CONTAINS %@ OR value CONTAINS %@", words, words)).firstMatch
    }
    /// The title in a plate's header: the lowest text with that label outside the chat pages and left of the
    /// plates' right edge (the tab row and the inspector may show the same name).
    func title(_ name: String) -> XCUIElement? {
        let webs = app.webViews.allElementsBoundByIndex.map { $0.frame }
        let right = webs.map(\.maxX).max() ?? win.maxX
        return app.staticTexts.matching(NSPredicate(format: "label == %@", name)).allElementsBoundByIndex
            .filter { t in !t.frame.isEmpty && t.frame.minX < right && !webs.contains { $0.intersects(t.frame) } }
            .max { $0.frame.minY < $1.frame.minY }
    }
    var win: CGRect { app.windows.firstMatch.frame }
    func at(_ x: CGFloat, _ y: CGFloat) -> XCUICoordinate {
        app.windows.firstMatch.coordinate(withNormalizedOffset: .zero).withOffset(CGVector(dx: x, dy: y))
    }
    func waitFor(_ t: TimeInterval = 10, _ cond: () -> Bool) -> Bool {
        let end = Date().addingTimeInterval(t)
        while Date() < end { if cond() { return true }; RunLoop.current.run(until: Date().addingTimeInterval(0.2)) }
        return cond()
    }

    /// The screen as the user sees it, upright, into `$YAHUI_FRAMES/<name>.png` (or `$YAHUI_SHOTS`).
    func shot(_ name: String) {
        guard let dir = env["YAHUI_FRAMES"] ?? env["YAHUI_SHOTS"] else { return }
        let image = XCUIScreen.main.screenshot().image
        let format = UIGraphicsImageRendererFormat()
        format.scale = image.scale
        let (w, h) = (image.size.width, image.size.height)
        let turn = (h > w) != (win.height > win.width)
        let out = UIGraphicsImageRenderer(size: turn ? CGSize(width: h, height: w) : image.size, format: format).image { c in
            let g = c.cgContext
            if turn, XCUIDevice.shared.orientation == .landscapeRight { g.translateBy(x: h, y: 0); g.rotate(by: .pi / 2) }
            else if turn { g.translateBy(x: 0, y: w); g.rotate(by: -.pi / 2) }
            image.draw(at: .zero)
        }
        try? out.pngData()?.write(to: URL(fileURLWithPath: dir).appendingPathComponent(name + ".png"))
    }

    /// Writes what the finger does into the filming marker, for the frames taken from outside.
    func filming(_ what: String) {
        guard let dir = env["YAHUI_FRAMES"] else { return }
        try? what.write(to: URL(fileURLWithPath: dir).appendingPathComponent("filming"), atomically: true, encoding: .utf8)
    }

    /// meadow's `tab` shown, the sidebar hidden.
    func open(_ tab: String) {
        app.launchArguments = ["-YahuiReset", "-appearanceTheme", env["YAHUI_THEME"] ?? "light"]
        app.launchEnvironment["YAHUI_UITEST_DEMO"] = "1"
        app.launchEnvironment["YAHUI_UITEST_FRAMES"] = "1"
        if let ctl = env["YAHUI_CTL"] { app.launchEnvironment["YAHUI_CTL"] = ctl }
        app.launch()
        let allChip = el("sidebar.tab.all")
        if !allChip.waitForExistence(timeout: 20), app.buttons["Show Sidebar"].exists { app.buttons["Show Sidebar"].tap() }
        if allChip.waitForExistence(timeout: 10) { allChip.tap() }
        XCTAssertTrue(el("home.row.meadow").waitForExistence(timeout: 20), "the demo workspace in the sidebar")
        el("home.row.meadow").tap()
        XCTAssertTrue(text(tab).waitForExistence(timeout: 15), "meadow's tabs")
        text(tab).tap()
        let toggle = app.buttons.matching(NSPredicate(format: "label == 'Hide Sidebar' OR label == 'Show Sidebar'")).firstMatch
        if toggle.waitForExistence(timeout: 5), toggle.label == "Hide Sidebar" { toggle.tap() }
        sleep(2)
    }

    /// notes shown: its chat plate (the second pane, on the right) and the grid's frame.
    func notes() -> (web: XCUIElement, grid: CGRect) {
        open("notes")
        let web = app.webViews.firstMatch
        XCTAssertTrue(web.waitForExistence(timeout: 20), "notes' chat plate")
        sleep(1)
        let grid = CGRect(x: win.minX, y: web.frame.minY, width: win.width, height: web.frame.height)
        XCTAssertGreaterThan(web.frame.midX, grid.midX, "the chat plate is the tab's second pane: \(web.frame)")
        return (web, grid)
    }

    /// No carry left behind: no drop glass, no hole.
    func nothingCarried(_ why: String) {
        XCTAssertFalse(el("drop.glass").exists, "no drop glass after \(why)")
        XCTAssertFalse(el("drop.well").exists, "no empty well after \(why)")
    }

    /// The app's state as the debug bridge reports it (`geometry`), asked now: its answer is newer than the ask.
    func geometry() -> [String: Any] {
        guard let dir = env["YAHUI_CTL"] else { return [:] }
        let fm = FileManager.default
        let asked = Date()
        fm.createFile(atPath: dir + "/geometry", contents: Data())
        var answer: Data?
        _ = waitFor(10) {
            guard !fm.fileExists(atPath: dir + "/geometry"),
                  let at = (try? fm.attributesOfItem(atPath: dir + "/geometry.out"))?[.modificationDate] as? Date, at > asked
            else { return false }
            answer = fm.contents(atPath: dir + "/geometry.out")
            return answer != nil
        }
        return answer.flatMap { try? JSONSerialization.jsonObject(with: $0) as? [String: Any] } ?? [:]
    }

    /// The app's last events (`DebugFrames.event`; the bridge reports the last 12).
    func events() -> [String] {
        XCTAssertNotNil(env["YAHUI_CTL"], "the app's events come from the debug bridge: YAHUI_CTL")
        return geometry()["events"] as? [String] ?? []
    }

    /// The views' frames by `debugFrame` id, in the window's coordinates.
    func frames() -> [String: CGRect] {
        XCTAssertNotNil(env["YAHUI_CTL"], "the app's frames come from the debug bridge: YAHUI_CTL")
        guard let raw = geometry()["frames"] as? [String: [Double]] else { return [:] }
        return raw.mapValues { CGRect(x: $0[0], y: $0[1], width: $0[2], height: $0[3]) }
    }

    /// The plates' ••• (one on every plate), left to right.
    func mores() -> [XCUIElement] {
        app.buttons.matching(NSPredicate(format: "label == 'More'")).allElementsBoundByIndex
            .filter { !$0.frame.isEmpty }.sorted { $0.frame.minX < $1.frame.minX }
    }

    /// The plate over `content` is the focused one: its title is marked selected (only the focused plate's is).
    func focused(_ content: CGRect) -> Bool {
        app.staticTexts.matching(NSPredicate(format: "selected == true")).allElementsBoundByIndex
            .contains { $0.frame.midX > content.minX && $0.frame.midX < content.maxX && $0.frame.midY < content.minY && $0.frame.midY > content.minY - 60 }
    }

    /// The pane menu's Rename… item.
    var renameItem: XCUIElement { app.descendants(matching: .any).matching(NSPredicate(format: "label BEGINSWITH 'Rename'")).firstMatch }

    /// The pane menu's items while it shows: the buttons and menu items that were not on screen before `open`.
    func menuItems(_ open: () -> Void) -> Set<String> {
        func labels() -> Set<String> { Set((app.buttons.allElementsBoundByIndex + app.menuItems.allElementsBoundByIndex).map { $0.label }) }
        let before = labels()
        open()
        XCTAssertTrue(renameItem.waitForExistence(timeout: 5), "the pane menu")
        sleep(1)
        return labels().subtracting(before)
    }

    /// A tap outside an open menu closes it.
    func closeMenu() {
        at(win.maxX - 30, win.maxY - 30).tap()
        XCTAssertTrue(waitFor(5) { !self.renameItem.exists }, "the menu closed")
    }

    // MARK: -

    /// A plate carried up onto a tab capsule rests there until the tab springs open, then the finger goes on
    /// to the status bar and lets go: the system cancels the drag, whose header (in notes) is no longer on
    /// screen. The app keeps running, nothing stays carried, the drag took nothing so the window is back on
    /// notes with both plates, and the next drag works. (Before: the cancelled drag asked for a header that
    /// was gone and the app ended.)
    func testSpringOpenThenLetGoOverTheStatusBar() throws {
        let (web, grid) = notes()
        let deploy = text("deploy")
        XCTAssertTrue(deploy.exists, "the deploy tab")
        // Straight up from the chat plate's header, through deploy's capsule, to the status bar.
        let x = deploy.frame.midX
        XCTAssertGreaterThan(x, web.frame.minX + 60, "deploy's capsule lies above the chat plate: \(deploy.frame) \(web.frame)")
        filming("carry-spring-cancel")
        at(x, grid.minY - 22).press(forDuration: 1.2, thenDragTo: at(x, win.minY + 3), withVelocity: XCUIGestureVelocity(30),
                                    thenHoldForDuration: 0.4)
        filming("idle")
        sleep(3)
        XCTAssertEqual(app.state, .runningForeground, "the app still runs after the cancelled drag")
        // The drag took nothing: the window is back on notes, both plates as before; the chat plate swaps by a
        // drag as usual.
        XCTAssertTrue(waitFor(8) { web.exists && web.frame.midX > grid.midX && web.frame.width < grid.width * 0.7 },
                      "back on notes with its two plates: \(web.frame)")
        nothingCarried("the cancelled drag")
        let right = at(grid.minX + grid.width * 3 / 4, grid.minY - 22), left = at(grid.minX + grid.width / 4, grid.midY)
        right.press(forDuration: 1.2, thenDragTo: left, withVelocity: XCUIGestureVelocity(400), thenHoldForDuration: 1.0)
        XCTAssertTrue(waitFor(8) { web.exists && web.frame.midX < grid.midX }, "the next drag swaps: \(web.frame)")
        nothingCarried("the next drop")
        XCTAssertEqual(app.state, .runningForeground)
    }

    /// The chat plate carried from its header straight up to the status bar and let go there, its tab still
    /// shown: the system cancels the drag. The plate is at its place as soon as the finger is up (its place is
    /// not left an empty well while the system's cancel runs), nothing stays carried, and the next drag works.
    func testLetGoOverTheStatusBarShowsThePlateAtOnce() throws {
        let (web, grid) = notes()
        let x = web.frame.midX
        filming("carry-cancel")
        at(x, grid.minY - 22).press(forDuration: 1.2, thenDragTo: at(x, win.minY + 3), withVelocity: XCUIGestureVelocity(400),
                                    thenHoldForDuration: 0.2)
        let well = el("drop.well").exists
        filming("idle")
        XCTAssertFalse(well, "the plate's place is not an empty well once the finger is up")
        XCTAssertEqual(app.state, .runningForeground, "the app still runs after the cancelled drag")
        XCTAssertTrue(web.exists && web.frame.midX > grid.midX, "notes still shows the chat plate on the right: \(web.frame)")
        nothingCarried("the cancelled drag")
        let right = at(grid.minX + grid.width * 3 / 4, grid.minY - 22), left = at(grid.minX + grid.width / 4, grid.midY)
        right.press(forDuration: 1.2, thenDragTo: left, withVelocity: XCUIGestureVelocity(400), thenHoldForDuration: 1.0)
        XCTAssertTrue(waitFor(8) { web.exists && web.frame.midX < grid.midX }, "the next drag swaps: \(web.frame)")
        XCTAssertTrue(waitFor(5) { !self.el("drop.glass").exists && !self.el("drop.well").exists }, "nothing carried after the next drop")
    }

    /// The chat plate carried from its header over the shell plate (Swap there), back over its own place and let go
    /// there: nothing changes, so nothing travels. The app records that the carried picture ends where it was let go
    /// (no landing); in every reading after the release no plate's picture shows, no empty well, and the chat plate is
    /// at its place; both plates' frames are as before. Then a swap, for contrast: its picture lands in the shell
    /// plate's place. Pictures: own-place-held, own-place-released, swap-released.
    func testLetGoOverItsOwnPlaceEndsWithNoSecondMotion() throws {
        let (web, grid) = notes()
        let before = web.frame
        let plates = frames().filter { $0.key.hasPrefix("plate:") }
        XCTAssertEqual(plates.count, 2, "notes' two plates: \(plates)")
        func screen(_ x: CGFloat, _ y: CGFloat) -> CGPoint { at(x, y).screenPoint }
        let header = screen(before.minX + 90, grid.minY - 22), shell = screen(grid.minX + grid.width / 4, grid.midY)
        let seen = Set(events())
        var path = TouchPath(down: header, hold: 1.2)
        path.move(to: shell, rest: 1.5)
        path.move(to: screen(before.midX, before.midY), rest: 1.5)
        let running = try path.start(in: app)
        XCTAssertTrue(waitFor(6) { self.el("drop.well").exists }, "the plate is carried: its empty place")
        let held = running.started.addingTimeInterval(path.duration - 0.5)
        while Date() < held { RunLoop.current.run(until: Date().addingTimeInterval(0.05)) }
        shot("own-place-held")
        try running.wait()
        shot("own-place-released")
        var readings: [String] = []
        let end = Date().addingTimeInterval(1.5)
        while Date() < end {
            let f = MainActor.assumeIsolated { try? web.snapshot().frame }
            let picture = el("plate.picture").exists, well = el("drop.well").exists
            let placed = f.map { abs($0.minX - before.minX) < 1 && abs($0.minY - before.minY) < 1 && abs($0.width - before.width) < 1
                && abs($0.height - before.height) < 1 } ?? false
            readings.append("\(placed ? "placed" : "chat \(f.map { "\($0)" } ?? "-")")\(picture ? " picture" : "")\(well ? " well" : "")")
            RunLoop.current.run(until: Date().addingTimeInterval(0.05))
        }
        print("PadPlateTests own place: readings \(readings)")
        XCTAssertTrue(readings.allSatisfy { $0 == "placed" }, "after the release the chat plate is at its place, no picture, no well: \(readings)")
        let new = Set(events()).subtracting(seen)
        XCTAssertTrue(new.contains("drop picture ends where let go") && !new.contains { $0.hasPrefix("drop picture lands") },
                      "the carried picture ends where it was let go: \(new)")
        let after = frames().filter { $0.key.hasPrefix("plate:") }
        for (id, r) in plates {
            XCTAssertTrue(after[id].map { abs($0.minX - r.minX) < 1 && abs($0.minY - r.minY) < 1 && abs($0.width - r.width) < 1
                && abs($0.height - r.height) < 1 } ?? false, "\(id) as before: \(String(describing: after[id])) vs \(r)")
        }
        nothingCarried("the release over its own place")

        // The swap: something changes, its picture lands.
        let seenSwap = Set(events())
        var swap = TouchPath(down: header, hold: 1.2)
        swap.move(to: shell, rest: 1.5)
        try swap.start(in: app).wait()
        shot("swap-released")
        var pictured = false
        let until = Date().addingTimeInterval(1.0)
        while Date() < until, !pictured { pictured = el("plate.picture").exists }
        print("PadPlateTests own place: the swap's landing picture seen by the test: \(pictured)")
        XCTAssertTrue(waitFor(8) { web.exists && web.frame.midX < grid.midX }, "swapped: \(web.frame)")
        let landed = Set(events()).subtracting(seenSwap)
        XCTAssertTrue(landed.contains { $0.hasPrefix("drop picture lands ") }, "the swap's picture lands: \(landed)")
    }

    /// A long press on a header lifts the whole plate and nothing else: after a 1.2 s rest the system lifted the
    /// plate (the app recorded it), no menu shows, and once the finger is up without a move the plate is back at
    /// its place and nothing is carried; for the shell plate (left) and the chat plate (right). The app records
    /// the appearance the header's menu interaction reported for the finger, which it refused. (Before: the pane
    /// menu showed beside the lifted plate, over the other plate.)
    func testLongPressLiftsThePlateAndNothingElse() throws {
        let (web, grid) = notes()
        let content = web.frame
        let menu = app.descendants(matching: .any).matching(NSPredicate(format: "label BEGINSWITH 'Rename' OR label == 'Close Pane'")).firstMatch
        for left in [true, false] {
            let name = left ? "shell" : "chat"
            let before = Set(events())
            filming("lift-\(name)")
            at(left ? grid.minX + 90 : content.minX + 90, grid.minY - 22).press(forDuration: 1.2)
            filming("idle")
            let seen = events()
            print("PADPLATE lift \(name) events \(seen)")
            XCTAssertTrue(Set(seen).subtracting(before).contains { $0.hasPrefix("plate lifted ") }, "the long press lifted the \(name) plate: \(seen)")
            XCTAssertTrue(Set(seen).subtracting(before).contains { $0.hasPrefix("pane menu ") && $0.hasSuffix(" rich") },
                          "the menu interaction reported a finger (a rich menu): \(seen)")
            sleep(1)
            XCTAssertFalse(menu.exists, "no pane menu after a long press on the \(name) plate's header")
            nothingCarried("the \(name) plate put back")
            XCTAssertEqual(web.frame, content, "the plates stay where they were")
        }
    }

    /// A pointer's secondary click on a header opens the pane menu with the same items as the plate's •••. The
    /// runner's click connects a mouse while it lasts, so the header follows the pointer's rules and its context
    /// menu answers. Once the mouse is gone, a finger's long press lifts the plate again and shows no menu.
    func testAPointersSecondaryClickOpensTheMoreMenu() throws {
        let (_, grid) = notes()
        guard let more = mores().first, more.frame.midX < grid.midX else { return XCTFail("the shell plate's •••: \(mores().map { $0.frame })") }
        let fromMore = menuItems { more.tap() }
        closeMenu()
        let fromClick = menuItems { at(grid.minX + 90, grid.minY - 22).rightClick() }
        shot("plates-pointer-menu")
        closeMenu()
        XCTAssertTrue(fromMore.contains { $0.hasPrefix("Swap With") } && fromMore.contains("Close Pane"), "the pane menu's items: \(fromMore)")
        XCTAssertEqual(fromMore, fromClick, "one menu for ••• and the pointer's secondary click")
        let before = Set(events())
        at(grid.minX + 90, grid.minY - 22).press(forDuration: 1.2)
        let seen = events()
        print("PADPLATE pointer then finger events \(seen)")
        XCTAssertTrue(Set(seen).subtracting(before).contains { $0.hasPrefix("plate lifted ") }, "the finger's long press lifted the plate: \(seen)")
        sleep(1)
        XCTAssertFalse(renameItem.exists, "no pane menu after the finger's long press")
        nothingCarried("the plate put back")
    }

    /// ••• is on both plates, the one not focused too. With the chat plate focused, the shell plate's ••• opens
    /// the shell pane's menu and leaves the focus on the chat plate; its Rename… renames the shell pane, and the
    /// chat plate is still the focused one. (Before: only the focused plate had •••.)
    func testMoreOnAPlateNotFocusedLeavesTheFocus() throws {
        let (web, grid) = notes()
        let content = web.frame
        at(content.minX + 90, grid.minY - 22).tap()
        XCTAssertTrue(waitFor(5) { self.focused(content) }, "the chat plate focused")
        let both = mores()
        XCTAssertEqual(both.count, 2, "••• on both plates: \(both.map { $0.frame })")
        guard let shell = both.first, shell.frame.maxX <= content.minX else { return XCTFail("the shell plate's •••: \(both.map { $0.frame })") }
        shot("plates-more-on-both")
        _ = menuItems { shell.tap() }
        shot("plates-more-not-focused")
        renameItem.tap()
        let alert = app.alerts.firstMatch
        XCTAssertTrue(alert.waitForExistence(timeout: 5), "the rename alert")
        let field = alert.textFields.firstMatch
        XCTAssertTrue(field.waitForExistence(timeout: 5), "the alert's field")
        if !((field.value(forKey: "hasKeyboardFocus") as? Bool) ?? false) { field.tap() }
        field.typeText(String(repeating: XCUIKeyboardKey.delete.rawValue, count: 24) + "ledger")
        alert.buttons["Rename"].tap()
        XCTAssertTrue(waitFor(5) { !alert.exists }, "the alert closed")
        XCTAssertTrue(waitFor(5) { self.title("ledger").map { $0.frame.maxX <= content.minX } ?? false },
                      "the shell plate's header shows the new name")
        XCTAssertNotNil(title("Scratch"), "the chat pane keeps its name")
        XCTAssertTrue(focused(content), "the chat plate is still the focused one")
    }

    /// A folded plate has ••• too: the gap flicked toward the shell plate (the chat plate focused) folds the shell
    /// plate to its header line; ••• on that line opens the shell pane's menu, and the plate stays folded and the
    /// chat plate focused. The gap takes a drag only where the runtime offers `layout.set_ratio`.
    func testMoreOnAFoldedPlate() throws {
        let (web, grid) = notes()
        at(web.frame.minX + 90, grid.minY - 22).tap()
        XCTAssertTrue(waitFor(5) { self.focused(web.frame) }, "the chat plate focused")
        func folded() -> CGRect? { frames().first { $0.key.hasPrefix("plate:") && $0.value.height < 60 }?.value }
        var found: CGRect?
        // A flick is at least 800 pt/s over at most 80 pt. The speed the app measures for the runner's short drags
        // varies from try to try (76 pt asked at 1500 pt/s measured about 1000, at 3000 once 470), so 76 pt after
        // a rest, up to four tries.
        for speed in [1500.0, 2000.0, 1500.0, 2000.0] where found == nil {
            guard let g = frames().first(where: { $0.key.hasPrefix("gap:") })?.value else { return XCTFail("the gap between the plates") }
            filming("fold")
            at(g.midX, g.midY).press(forDuration: 0.3, thenDragTo: at(g.midX - 76, g.midY), withVelocity: XCUIGestureVelocity(speed),
                                      thenHoldForDuration: 0)
            filming("idle")
            _ = waitFor(4) { found = folded(); return found != nil }
        }
        XCTAssertNotNil(found, "the shell plate folded: \(frames().filter { $0.key.hasPrefix("plate:") })")
        guard let line = found else { return }
        shot("plates-more-folded")
        guard let more = mores().first(where: { line.insetBy(dx: 0, dy: -4).contains(CGPoint(x: $0.frame.midX, y: $0.frame.midY)) })
        else { return XCTFail("••• on the folded line \(line): \(mores().map { $0.frame })") }
        _ = menuItems { more.tap() }
        shot("plates-more-folded-menu")
        closeMenu()
        XCTAssertNotNil(folded(), "the shell plate is still folded")
        XCTAssertTrue(focused(web.frame), "the chat plate is still the focused one")
    }

    /// After a long press and a 1.2 s rest, a fast move toward the other plate carries the plate and the drop is
    /// taken, also right after a drag let go over nothing: flicks at 1500 pt/s, from each plate and in both
    /// directions, each swap the two plates; between them the shell plate is flicked onto the sidebar button and
    /// let go there (nothing changes). (Before: the long press showed the pane menu beside the plate, over the
    /// other plate; the flick went into the menu and picked its items, and nothing was carried.)
    func testFlickStartsTheDrag() throws {
        let (web, grid) = notes()
        func header(left: Bool) -> XCUICoordinate { at(left ? grid.minX + 90 : grid.midX + 90, grid.minY - 22) }
        func centre(left: Bool) -> XCUICoordinate { at(left ? grid.minX + grid.width / 4 : grid.minX + grid.width * 3 / 4, grid.midY) }
        func chatOnLeft() -> Bool { web.exists && web.frame.midX < grid.midX }
        func flick(_ n: Int, fromLeft: Bool) {
            let was = chatOnLeft()
            filming("flick-\(n)")
            header(left: fromLeft).press(forDuration: 1.2, thenDragTo: centre(left: !fromLeft), withVelocity: XCUIGestureVelocity(1500),
                                         thenHoldForDuration: 0.3)
            filming("idle")
            XCTAssertTrue(waitFor(8) { chatOnLeft() != was }, "flick \(n), from the \(fromLeft ? "left" : "right") plate, swaps: \(web.frame)")
            XCTAssertTrue(waitFor(3) { !self.el("drop.glass").exists && !self.el("drop.well").exists }, "nothing carried after flick \(n)")
        }
        // The chat plate (right) to the left and back.
        flick(1, fromLeft: false)
        flick(2, fromLeft: true)
        // The shell plate (left) onto the sidebar button, let go there: nothing changes, nothing stays carried.
        let before = web.frame
        filming("flick-nothing")
        header(left: true).press(forDuration: 1.2, thenDragTo: at(win.minX + 30, grid.minY - 70), withVelocity: XCUIGestureVelocity(1500),
                                 thenHoldForDuration: 0.5)
        filming("idle")
        sleep(2)
        XCTAssertEqual(web.frame, before, "let go over nothing: the plates stay")
        nothingCarried("a release over nothing")
        XCTAssertFalse(renameItem.exists, "no menu left open")
        // The shell plate to the right and back.
        flick(3, fromLeft: true)
        flick(4, fromLeft: false)
    }

    /// A double tap on the shell plate's header maximizes it (alone at the plate area), another restores
    /// both plates. The demo has no Herdr zoom: the plate is maximized in Yahui only.
    func testDoubleTapMaximizesAndRestores() throws {
        let (web, grid) = notes()
        let before = web.frame
        let header = at(grid.minX + 120, grid.minY - 22)
        filming("maximize")
        header.doubleTap()
        if film { sleep(1) }
        filming("idle")
        XCTAssertTrue(waitFor(5) { !web.exists }, "maximized: the chat plate is not shown")
        shot("plates-maximized")
        filming("restore")
        at(grid.minX + 120, grid.minY - 22).doubleTap()
        if film { sleep(1) }
        filming("idle")
        XCTAssertTrue(waitFor(5) { web.exists }, "restored: the chat plate is back")
        XCTAssertEqual(web.frame.minX, before.minX, accuracy: 2, "restored where it was: \(web.frame) \(before)")
        XCTAssertEqual(web.frame.width, before.width, accuracy: 2)
    }

    /// deploy has one pane: in its plate's ••• menu Swap With is disabled, and says why under its title (by
    /// touch there is no tooltip to hover).
    func testADisabledItemSaysWhy() throws {
        // The grid's top from notes' chat plate; deploy's one plate has its header on the same line.
        let (web, grid) = notes()
        text("deploy").tap()
        XCTAssertTrue(waitFor(8) { !web.exists }, "deploy shown")
        sleep(1)
        let more = mores()
        XCTAssertEqual(more.count, 1, "deploy's one plate's •••: \(more.map { $0.frame }) grid \(grid)")
        more.first?.tap()
        let swap = app.descendants(matching: .any).matching(NSPredicate(format: "label BEGINSWITH 'Swap With'")).firstMatch
        XCTAssertTrue(swap.waitForExistence(timeout: 5), "the pane menu from •••")
        sleep(1)
        shot("plates-disabled-reason")
        XCTAssertFalse(swap.isEnabled, "Swap With is disabled in a tab of one pane")
        // The system menu shows the reason as the item's subtitle but does not expose it to UI tests: the item
        // is a line taller than a one-line item (the screenshot shows the words).
        let rename = app.buttons.matching(NSPredicate(format: "label BEGINSWITH 'Rename'")).firstMatch
        XCTAssertTrue(rename.exists)
        XCTAssertGreaterThan(swap.frame.height, rename.frame.height + 10,
                             "a second line under Swap With: \(swap.frame) \(rename.frame)")
        closeMenu()
    }

    /// Rename… in the shell plate's ••• menu asks for the name in an alert; a name another pane of the tab has
    /// brings the alert back with "already used" under its title; another name is taken.
    func testPaneRenameAsksInAnAlert() throws {
        let (_, grid) = notes()
        let alert = app.alerts.firstMatch
        /// The alert's field emptied and `name` typed into it, then Rename.
        func type(_ name: String) {
            let field = alert.textFields.firstMatch
            XCTAssertTrue(field.waitForExistence(timeout: 5), "the alert's field")
            if !((field.value(forKey: "hasKeyboardFocus") as? Bool) ?? false) { field.tap() }
            field.typeText(String(repeating: XCUIKeyboardKey.delete.rawValue, count: 24) + name)
            alert.buttons["Rename"].tap()
        }
        guard let more = mores().first, more.frame.midX < grid.midX else { return XCTFail("the shell plate's •••: \(mores().map { $0.frame })") }
        more.tap()
        XCTAssertTrue(renameItem.waitForExistence(timeout: 5), "Rename… in the pane menu")
        renameItem.tap()
        XCTAssertTrue(alert.waitForExistence(timeout: 5), "the rename alert")
        shot("plates-rename-alert")
        // The chat plate's pane is "Scratch": the shell pane cannot take that name.
        type("Scratch")
        XCTAssertTrue(waitFor(5) { alert.exists && self.saying("is already used here").exists },
                      "the alert again, saying the name is taken")
        shot("plates-rename-taken")
        // Another name: accepted, the header shows it.
        type("shell")
        XCTAssertTrue(waitFor(5) { !alert.exists }, "the alert closed")
        XCTAssertTrue(waitFor(5) { self.text("shell").exists }, "the header shows the new name")
    }

    /// Two chat plates stacked, the keyboard up in the focused one's box: that box above the keyboard, the
    /// other plate's header between the tab row and the keyboard, and a tap on it moves the focus and the
    /// keyboard there; then the same the other way round. (Before: the plates moved up together, the upper
    /// header out of the window, or the lower one under the keyboard.)
    func testStackedPlatesKeepBothHeadersOverTheKeyboard() throws {
        app.launchArguments = ["-YahuiReset", "-appearanceTheme", env["YAHUI_THEME"] ?? "light"]
        app.launchEnvironment["YAHUI_UITEST_DEMO"] = "1"
        app.launchEnvironment["YAHUI_UITEST_DEMO_CHATS"] = "1"
        app.launchEnvironment["YAHUI_UITEST_FRAMES"] = "1"
        if let ctl = env["YAHUI_CTL"] { app.launchEnvironment["YAHUI_CTL"] = ctl }
        app.launch()
        let allChip = el("sidebar.tab.all")
        if !allChip.waitForExistence(timeout: 20), app.buttons["Show Sidebar"].exists { app.buttons["Show Sidebar"].tap() }
        if allChip.waitForExistence(timeout: 10) { allChip.tap() }
        XCTAssertTrue(el("home.row.kingfish").waitForExistence(timeout: 20), "kingfish in the sidebar")
        el("home.row.kingfish").tap()
        let names = ["claude", "Review"]
        let boxes = app.descendants(matching: .any).matching(identifier: "composer.box")
        /// `name`'s plate: the text `name` inside a plate's header (the tab row and the sidebar may show the same name)
        /// and that plate's frame (the debug bridge's `header:` and `plate:` frames of one pane).
        func plate(_ name: String) -> (title: XCUIElement, frame: CGRect)? {
            let f = frames()
            let texts = app.staticTexts.matching(NSPredicate(format: "label == %@", name)).allElementsBoundByIndex.filter { !$0.frame.isEmpty }
            for (key, header) in f where key.hasPrefix("header:") {
                guard let frame = f["plate:" + key.dropFirst("header:".count)],
                      let t = texts.first(where: { header.contains(CGPoint(x: $0.frame.midX, y: $0.frame.midY)) }) else { continue }
                return (t, frame)
            }
            return nil
        }
        func plateTitle(_ name: String) -> XCUIElement? { plate(name)?.title }
        XCTAssertTrue(waitFor(20) { boxes.count == 2 && names.allSatisfy { plateTitle($0) != nil } }, "two chat plates")
        sleep(1)
        // Stacked: beside the sidebar the grid is too narrow for the two side by side (a smaller iPad in landscape,
        // a larger one in portrait).
        let stacked = { abs(plateTitle(names[0])!.frame.minY - plateTitle(names[1])!.frame.minY) > 200 }
        if !stacked() {
            XCUIDevice.shared.orientation = .portrait
            _ = waitFor(10) { stacked() }
            sleep(2)
        }
        defer { XCUIDevice.shared.orientation = .landscapeLeft }
        XCTAssertTrue(stacked(), "stacked: \(names.map { plateTitle($0)!.frame })")
        let order = names.sorted { plateTitle($0)!.frame.minY < plateTitle($1)!.frame.minY }
        let (upper, lower) = (order[0], order[1])
        let top = plateTitle(upper)!.frame.minY
        let keyboard = app.keyboards.firstMatch
        /// The box of `name`'s plate (its middle inside the plate's frame).
        func box(_ name: String) -> XCUIElement? {
            guard let p = plate(name) else { return nil }
            return boxes.allElementsBoundByIndex.first { p.frame.contains(CGPoint(x: $0.frame.midX, y: $0.frame.midY)) }
        }
        func field(_ name: String) -> XCUIElement? { box(name)?.descendants(matching: .any).matching(identifier: "composer.field").firstMatch }
        func holdsKeyboard(_ name: String) -> Bool { field(name).map { ($0.value(forKey: "hasKeyboardFocus") as? Bool) ?? false } ?? false }
        /// `name`'s header between the tab row and the keyboard, and tappable.
        func inView(_ name: String) -> Bool {
            guard let t = plateTitle(name), keyboard.exists else { return false }
            return t.isHittable && t.frame.minY >= top - 1 && t.frame.maxY <= keyboard.frame.minY
        }
        func report() -> String {
            "keyboard \(keyboard.exists ? "\(keyboard.frame)" : "-"); " + names.map { n in
                "\(n): title \(plateTitle(n).map { "\($0.frame) hittable \($0.isHittable)" } ?? "-") box \(box(n).map { "\($0.frame)" } ?? "-") keyboard \(holdsKeyboard(n))"
            }.joined(separator: "; ")
        }
        for (focus, other) in [(upper, lower), (lower, upper)] {
            if keyboard.exists, let t = plateTitle(focus) { t.tap() } else { field(focus)?.tap() }
            XCTAssertTrue(waitFor(8) { keyboard.exists && holdsKeyboard(focus) }, "the keyboard in \(focus)'s box: \(report())")
            sleep(1)
            shot("plates-keyboard-stacked-\(focus == upper ? "upper" : "lower")")
            XCTAssertTrue(waitFor(5) { (box(focus)?.frame.maxY ?? .infinity) <= keyboard.frame.minY + 1 },
                          "\(focus)'s box above the keyboard: \(report())")
            XCTAssertTrue(inView(other), "\(other)'s header in view and tappable: \(report())")
            XCTAssertTrue(inView(focus), "\(focus)'s header in view: \(report())")
        }
    }
}
