import UIKit
import XCTest

// The iPad's tab row by touch on the debug build's made-up fleet (YAHUI_UITEST_DEMO, DemoClient: no hub),
// workspace meadow: bench, logs, notes (two panes), deploy, docs. The tab overview pulled down from the
// tab capsule: a tap on empty space and ⌘. close it; scrolling the cards does not; a pull let go early
// goes back; a tap on a pane's tile opens its tab focused on that pane, and so does letting go over it
// after the pull; a swipe left on a card shows Rename and Close. Esc is pressed too, but the test
// runner's Esc does not always reach the app's key commands, so whether it closed is printed and ⌘.
// is asserted. The tab capsule by touch: the selected tab dragged along the row past its neighbour's
// middle moves there (one `tab.move`, which the demo carries out; the window's debug state names the
// last command and counts them); released short, or a drag from a tab that is not selected, moves
// nothing; a rest first brings the tab menu and then nothing moves, and a pull down brings the overview,
// not the menu; a tap selects, a double tap renames; the tabs share the row down to their minimums and
// scroll past them. With YAHUI_FRAMES set,
// the slow pull is filmed from outside: the test writes what it does into `$YAHUI_FRAMES/filming`
// while the finger moves ("stop" after); `shot` saves the screen as the user sees it.

final class PadTabTests: XCTestCase {
    let env = ProcessInfo.processInfo.environment
    var app: XCUIApplication!

    /// The demo's ids: meadow is the fifth workspace of the studio machine.
    let notes = "m-studio-w4-t2"

    override func setUpWithError() throws {
        try XCTSkipIf(UIDevice.current.userInterfaceIdiom != .pad, "iPad only")
        continueAfterFailure = false
        app = XCUIApplication()
        XCUIDevice.shared.orientation = .landscapeLeft
    }

    func el(_ id: String) -> XCUIElement { app.descendants(matching: .any).matching(identifier: id).firstMatch }
    var win: CGRect { app.windows.firstMatch.frame }
    /// The overview is shown: its first card is there.
    var shown: Bool { card("bench").exists }
    /// A tab's card: by its identifier, or as VoiceOver reads it (the tab's name, its pane count).
    func card(_ label: String) -> XCUIElement {
        app.descendants(matching: .any).matching(NSPredicate(
            format: "identifier == %@ OR (label == %@ AND value CONTAINS 'pane')", "overview.card.\(label)", label)).firstMatch
    }
    func tile(_ paneId: String) -> XCUIElement { el("overview.tile.\(paneId)") }
    func at(_ x: CGFloat, _ y: CGFloat) -> XCUICoordinate {
        app.windows.firstMatch.coordinate(withNormalizedOffset: .zero).withOffset(CGVector(dx: x, dy: y))
    }

    func waitFor(_ t: TimeInterval = 10, _ cond: () -> Bool) -> Bool {
        let end = Date().addingTimeInterval(t)
        while Date() < end { if cond() { return true }; RunLoop.current.run(until: Date().addingTimeInterval(0.2)) }
        return cond()
    }

    func launch() {
        // YAHUI_THEME: dark for the dark run.
        app.launchArguments = ["-YahuiReset", "-appearanceTheme", env["YAHUI_THEME"] ?? "light"]
        app.launchEnvironment["YAHUI_UITEST_DEMO"] = "1"
        app.launch()
        let machines = el("sidebar.tab.machines")
        if !machines.waitForExistence(timeout: 20), app.buttons["Show Sidebar"].exists { app.buttons["Show Sidebar"].tap() }
        if machines.waitForExistence(timeout: 10) { machines.tap() }
        let row = el("home.row.meadow")
        XCTAssertTrue(row.waitForExistence(timeout: 20), "the demo workspace in the sidebar")
        row.tap()
        XCTAssertTrue(app.buttons["New Tab"].waitForExistence(timeout: 15), "the tab row")
        sleep(1)
    }

    /// A point on the tab capsule (between the sidebar button and New Tab): `x` if it lies on it, else
    /// as near as it gets; by default on its first tab.
    func capsule(x: CGFloat? = nil) -> CGPoint {
        let plus = app.buttons["New Tab"].frame
        let toggle = app.buttons.matching(NSPredicate(format: "label == 'Hide Sidebar' OR label == 'Show Sidebar'")).firstMatch
        let left = (toggle.exists ? toggle.frame.maxX : win.minX) + 40, right = plus.minX - 30
        return CGPoint(x: min(max(x ?? (left + 30), left), right), y: plus.midY)
    }

    /// A pull down from the capsule of `dy`, at `velocity`, the finger held `hold` seconds at its end.
    func pull(_ dy: CGFloat, dx: CGFloat = 0, from x: CGFloat? = nil, velocity: CGFloat = 400, hold: TimeInterval = 0) {
        let p = capsule(x: x)
        at(p.x, p.y).press(forDuration: 0.05, thenDragTo: at(p.x + dx, p.y + dy),
                           withVelocity: XCUIGestureVelocity(velocity), thenHoldForDuration: hold)
    }

    /// Pulled to 90 pt (past half the travel, not past it): it settles open.
    func open(card first: String = "bench") {
        pull(90)
        XCTAssertTrue(card(first).waitForExistence(timeout: 5), "the tab overview: \(first)'s card")
        sleep(1)
    }

    func closed(_ why: String) {
        XCTAssertTrue(waitFor(5) { !self.shown }, "the overview closed: \(why)")
    }

    /// The screen as the user sees it, upright, into `$YAHUI_FRAMES/<name>.png`.
    func shot(_ name: String) {
        guard let dir = env["YAHUI_FRAMES"] else { return }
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

    /// meadow's tabs in the demo's order (bench, logs, notes, deploy, docs); a tab New Tab adds is the next number.
    func tabId(_ n: Int) -> String { "m-studio-w4-t\(n)" }
    var tabIds: [String] { (0..<5).map { tabId($0) } }
    /// A tab's capsule in the tab row.
    func capsuleTab(_ id: String) -> XCUIElement { el("tab.capsule.\(id)") }
    /// `ids` in the order the row draws them.
    func rowOrder(_ ids: [String]? = nil) -> [String] {
        (ids ?? tabIds).map { ($0, capsuleTab($0).frame.midX) }.sorted { $0.1 < $1.1 }.map(\.0)
    }
    func centre(_ r: CGRect) -> CGPoint { CGPoint(x: r.midX, y: r.midY) }

    /// The window's debug state (`pad.debugState`): `last`, the kind of the last command asked for; `count`, how many.
    func debugState(_ name: String) -> String {
        let v = el("pad.debugState").value as? String ?? ""
        return v.split(separator: " ").first { $0.hasPrefix(name + "=") }.map { String($0.dropFirst(name.count + 1)) } ?? ""
    }
    var commandCount: Int { Int(debugState("count")) ?? -1 }

    /// A point of the window (as frames give it) as the screen's touches take it.
    func screen(_ p: CGPoint) -> CGPoint { at(p.x - win.minX, p.y - win.minY).screenPoint }

    /// One finger down on `from`, resting `hold`, then along the row by `dx`, resting `rest`, and lifted.
    func slide(_ from: CGPoint, by dx: CGFloat, hold: TimeInterval = 0.05, rest: TimeInterval = 0.3) throws {
        var path = TouchPath(down: screen(from), hold: hold)
        path.move(to: screen(CGPoint(x: from.x + dx, y: from.y)), speed: 300, rest: rest)
        try path.perform(in: app)
    }

    /// New Tab, and the tab it adds (`id`) shown selected.
    func newTab(_ id: String) {
        app.buttons["New Tab"].tap()
        XCTAssertTrue(capsuleTab(id).waitForExistence(timeout: 5), "New Tab added \(id)")
        XCTAssertTrue(waitFor(5) { self.capsuleTab(id).isSelected }, "\(id) selected")
        sleep(1)
    }

    // MARK: -

    /// Empty space between the cards and below them closes the overview (it took two finger lifts before).
    func testTapOnEmptySpaceCloses() {
        launch()
        open()
        let a = card("bench").frame, b = card("logs").frame
        XCTAssertLessThan(a.maxX, b.minX, "bench and logs side by side")
        at((a.maxX + b.minX) / 2, a.midY).tap()
        closed("a tap between two cards")
        open()
        let lowest = ["bench", "logs", "notes", "deploy", "docs"].map { card($0).frame.maxY }.max() ?? 0
        let bottom = win.maxY - 30
        XCTAssertLessThan(lowest + 40, bottom, "room below the cards: \(lowest) in \(win)")
        at(a.midX, (lowest + bottom) / 2).tap()
        closed("a tap below the cards")
    }

    /// Esc, then ⌘. if Esc did not close it (see the note at the top); prints which one did.
    func escape(_ tag: String) {
        app.typeKey(XCUIKeyboardKey.escape.rawValue, modifierFlags: [])
        let byEsc = waitFor(3) { !self.shown }
        print("PADTABS \(tag) esc=\(byEsc)")
        if !byEsc { app.typeKey(".", modifierFlags: .command) }
        closed("Esc or ⌘.")
    }

    /// ⌘., and once more if it did not close within 3 s; prints whether one press did. `once`: one press must.
    func commandPeriod(_ tag: String, once: Bool = true) {
        app.typeKey(".", modifierFlags: .command)
        let one = waitFor(3) { !self.shown }
        print("PADTABS \(tag) cmd-period-once=\(one)")
        if once { XCTAssertTrue(one, "one ⌘. closed it (\(tag))") }
        if !one { app.typeKey(".", modifierFlags: .command) }
        closed("⌘.")
    }

    /// Esc and ⌘. with a hardware keyboard. The session's first key is printed, not asserted (the runner's
    /// first key may set up its keyboard); the next ⌘. must close it at once.
    func testEscapeAndCommandPeriodClose() {
        launch()
        open()
        commandPeriod("first key", once: false)
        open()
        commandPeriod("second key")
        open()
        escape("overview")
    }

    /// A drag on the cards scrolls them (or does nothing when they fit); it never closes the overview.
    func testScrollingTheCardsDoesNotClose() {
        launch()
        open()
        let c = card("logs").coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.6))
        c.press(forDuration: 0.05, thenDragTo: c.withOffset(CGVector(dx: 0, dy: -220)), withVelocity: 900, thenHoldForDuration: 0)
        sleep(1)
        XCTAssertTrue(shown, "still open after a push up on the cards")
        c.press(forDuration: 0.05, thenDragTo: c.withOffset(CGVector(dx: 0, dy: 160)), withVelocity: 900, thenHoldForDuration: 0)
        sleep(1)
        XCTAssertTrue(shown, "still open after a pull down on the cards")
    }

    /// A pull let go short of half the travel goes back.
    func testShortPullGoesBack() {
        launch()
        pull(36, velocity: 120, hold: 0.4)
        sleep(1)
        XCTAssertFalse(shown, "a short pull let go: no overview")
    }

    /// A tap on the second pane's tile of notes: notes is selected, focused on that pane.
    func testTileTapOpensItsTabFocusedOnThePane() {
        launch()
        open()
        let t = tile("\(notes)-p2")
        XCTAssertTrue(t.waitForExistence(timeout: 5), "notes's second pane in its card")
        XCTAssertFalse(t.isSelected, "notes is focused on its first pane at first")
        t.tap()
        closed("a tile picked")
        open()
        XCTAssertTrue(card("notes").isSelected, "notes is the current tab")
        XCTAssertTrue(tile("\(notes)-p2").isSelected, "its second pane is the focused one")
        XCTAssertFalse(tile("\(notes)-p").isSelected)
    }

    /// The pull goes on over a tile, the finger rests there, and lets go: that pane is picked.
    func testPullAndLetGoOverATilePicksIt() {
        launch()
        open()
        let target = tile("\(notes)-p2").frame
        el("overview.edge").tap()
        closed("a tap on the top edge")
        let start = capsule(x: target.midX)
        filming("pull")
        pull(target.midY - start.y, dx: target.midX - start.x, from: start.x, velocity: 45, hold: 2)
        filming("stop")
        closed("a tile picked by letting go over it")
        open()
        XCTAssertTrue(card("notes").isSelected, "notes is the current tab")
        XCTAssertTrue(tile("\(notes)-p2").isSelected, "its second pane is the focused one")
    }

    /// A swipe left on a card: Rename and Close; Rename asks the name in the alert.
    func testSwipeLeftOnACardRenames() {
        launch()
        open()
        card("logs").swipeLeft()
        let rename = el("overview.card.rename")
        XCTAssertTrue(rename.waitForExistence(timeout: 3), "Rename uncovered")
        XCTAssertTrue(el("overview.card.close").exists, "Close beside it")
        rename.tap()
        // The overview itself is modal (accessibility reads it as an alert): the rename alert is found by its field.
        let field = app.alerts.textFields.firstMatch
        XCTAssertTrue(field.waitForExistence(timeout: 5), "the rename alert's name field")
        XCTAssertTrue(app.staticTexts["Rename Tab"].exists, "its title")
        app.buttons["Cancel"].tap()
        XCTAssertTrue(waitFor(3) { !field.exists }, "the rename alert went away")
        XCTAssertFalse(el("overview.card.rename").exists, "the card slid back")
        XCTAssertTrue(shown, "the overview stays")
    }

    // MARK: The tab capsule by touch

    /// The selected tab dragged along the row past its neighbour's middle: logs makes room, the release sends one
    /// `tab.move` (the demo carries it out), and the new order stays once the catalog brings it; bench stays selected.
    func testDraggingTheSelectedTabMovesIt() throws {
        launch()
        let bench = capsuleTab(tabId(0)), b = bench.frame, l = capsuleTab(tabId(1)).frame
        XCTAssertTrue(bench.isSelected, "bench, the first tab, is selected")
        XCTAssertEqual(rowOrder(), tabIds)
        let sent = commandCount
        try slide(centre(b), by: b.width / 2 + l.width / 2 + 24)
        XCTAssertTrue(waitFor(5) { self.debugState("last") == "tab.move" }, "a tab.move sent: \(debugState("last"))")
        let moved: [String] = [tabId(1), tabId(0)] + tabIds.dropFirst(2)
        XCTAssertTrue(waitFor(5) { self.rowOrder() == moved }, "logs, then bench: \(rowOrder())")
        XCTAssertEqual(commandCount, sent + 1, "one command")
        shot("strip-moved")
        // Longer than an order is held without the catalog bringing it: the catalog's order now.
        sleep(4)
        XCTAssertEqual(rowOrder(), moved, "the order stays")
        XCTAssertTrue(bench.isSelected, "bench still selected")
        XCTAssertEqual(commandCount, sent + 1, "still one command")
    }

    /// Released short of logs' middle, or carried past it and back: bench goes back to its place, nothing is sent.
    func testADragReleasedShortMovesNothing() throws {
        launch()
        let bench = capsuleTab(tabId(0)), b = bench.frame, l = capsuleTab(tabId(1)).frame
        let sent = commandCount
        try slide(centre(b), by: b.width / 2 + l.width / 2 - 24)
        sleep(1)
        XCTAssertEqual(rowOrder(), tabIds, "released short: the order as it was")
        XCTAssertEqual(bench.frame.minX, b.minX, accuracy: 1, "bench back in its place")
        var path = TouchPath(down: screen(centre(b)), hold: 0.05)
        path.move(to: screen(CGPoint(x: b.midX + b.width / 2 + l.width / 2 + 24, y: b.midY)), speed: 300, rest: 0.3)
        path.move(to: screen(CGPoint(x: b.midX + 8, y: b.midY)), speed: 300, rest: 0.3)
        try path.perform(in: app)
        sleep(1)
        XCTAssertEqual(rowOrder(), tabIds, "past logs' middle and back: the order as it was")
        XCTAssertEqual(commandCount, sent, "nothing sent")
    }

    /// A sideways drag from a tab that is not selected neither selects nor moves anything; where the tabs fit the
    /// row, the row gives under the finger, a light bounce of at most 48 pt, and comes back (where they do not,
    /// it scrolls: `testADragFromATabNotSelectedScrollsTheRow`).
    func testADragFromATabNotSelectedMovesNothing() throws {
        launch()
        let logs = capsuleTab(tabId(1)), l = logs.frame
        let sent = commandCount
        var path = TouchPath(down: screen(centre(l)), hold: 0.05)
        path.move(to: screen(CGPoint(x: l.midX + 200, y: l.midY)), speed: 300, rest: 1.5)
        let touch = try path.start(in: app)
        RunLoop.current.run(until: touch.started.addingTimeInterval(1.1))
        let held = logs.frame
        try touch.wait()
        print("PADTABS give \(held.minX - l.minX)")
        XCTAssertGreaterThan(held.minX, l.minX + 4, "the row gives under the finger: \(held)")
        XCTAssertLessThanOrEqual(held.minX, l.minX + 48.5, "a light bounce, 48 pt at most: \(held)")
        sleep(1)
        XCTAssertEqual(rowOrder(), tabIds, "the order as it was")
        XCTAssertTrue(capsuleTab(tabId(0)).isSelected, "bench still selected")
        XCTAssertFalse(logs.isSelected, "logs not selected")
        XCTAssertEqual(logs.frame.minX, l.minX, accuracy: 1, "the row back where it was")
        XCTAssertEqual(commandCount, sent, "nothing sent")
    }

    /// Where the tabs do not fit the row, a sideways drag from a tab that is not selected scrolls the row, and
    /// selects, moves and sends nothing. New Tab adds tabs until bench is out at the start.
    func testADragFromATabNotSelectedScrollsTheRow() throws {
        launch()
        let bench = capsuleTab(tabId(0)), start = bench.frame.minX
        var ids = tabIds
        while bench.frame.minX > start - 1, ids.count < 14 {
            ids.append(tabId(ids.count))
            newTab(ids[ids.count - 1])
        }
        XCTAssertLessThan(bench.frame.minX, start - 1, "the row scrolls, bench out at the start: \(bench.frame)")
        let last = capsuleTab(ids[ids.count - 1])
        XCTAssertTrue(last.isSelected, "the last new tab selected")
        let order = rowOrder(ids), sent = commandCount
        try slide(centre(capsuleTab(ids[ids.count - 2]).frame), by: 300)
        sleep(1)
        XCTAssertEqual(bench.frame.minX, start, accuracy: 1, "scrolled back to bench: \(bench.frame)")
        XCTAssertTrue(last.isSelected, "the last new tab still selected")
        XCTAssertEqual(rowOrder(ids), order, "nothing moved")
        XCTAssertEqual(commandCount, sent, "nothing sent")
    }

    /// A finger resting 0.8 s on the selected tab brings the tab menu; moving along the row after that moves
    /// and scrolls nothing, and the overview does not open. A tap beside the menu closes it.
    func testARestBringsTheMenuAndThenNothingMoves() throws {
        launch()
        let b = capsuleTab(tabId(0)).frame
        let sent = commandCount
        var path = TouchPath(down: screen(centre(b)), hold: 0.8)
        path.move(to: screen(CGPoint(x: b.midX + 200, y: b.midY)), speed: 300, rest: 0.3)
        try path.perform(in: app)
        let menu = app.buttons["Close Other Tabs"]
        XCTAssertTrue(menu.waitForExistence(timeout: 3), "the tab menu")
        XCTAssertFalse(shown, "no overview")
        shot("strip-menu")
        at(win.width / 2, win.height - 60).tap()
        XCTAssertTrue(waitFor(5) { !menu.exists }, "the menu closed")
        XCTAssertEqual(rowOrder(), tabIds, "nothing moved")
        XCTAssertEqual(capsuleTab(tabId(0)).frame.minX, b.minX, accuracy: 1, "nothing scrolled")
        XCTAssertTrue(capsuleTab(tabId(0)).isSelected, "bench still selected")
        XCTAssertEqual(commandCount, sent, "nothing sent")
    }

    /// A pull down from the selected tab, and from one that is not, opens the overview and not the tab menu.
    func testAPullOpensTheOverviewNotTheMenu() {
        launch()
        open()
        XCTAssertFalse(app.buttons["Close Other Tabs"].exists, "no tab menu")
        el("overview.edge").tap()
        closed("a tap on the top edge")
        pull(90, from: capsuleTab(tabId(1)).frame.midX)
        XCTAssertTrue(card("bench").waitForExistence(timeout: 5), "a pull from logs: the overview")
        XCTAssertFalse(app.buttons["Close Other Tabs"].exists, "no tab menu")
    }

    /// A tap on a tab selects it at once; a double tap asks the tab's new name. The drag along the row delays
    /// neither and takes neither.
    func testATapSelectsAndADoubleTapRenames() {
        launch()
        let logs = capsuleTab(tabId(1))
        logs.tap()
        XCTAssertTrue(waitFor(1) { logs.isSelected }, "a tap selected logs at once")
        logs.doubleTap()
        let field = app.alerts.textFields.firstMatch
        XCTAssertTrue(field.waitForExistence(timeout: 5), "a double tap: the rename alert's name field")
        XCTAssertTrue(app.staticTexts["Rename Tab"].exists, "its title")
        app.buttons["Cancel"].tap()
        XCTAssertTrue(waitFor(3) { !field.exists }, "the rename alert went away")
        XCTAssertTrue(logs.isSelected, "logs still selected")
        XCTAssertEqual(rowOrder(), tabIds, "nothing moved")
    }

    /// By touch the tabs share the row equally, none narrower than its minimum: the selected tab 148 pt, the others
    /// 114 (padding 14, tile 22, gaps 7, the name's first 8 or 6 characters at 7 pt, status mark 8, and the selected
    /// tab's close 20). The row with the sidebar hidden (its room is printed with the sidebar shown too): New Tab
    /// adds tabs (the demo adds them) up to as many as fit at the minimums, more than fitted at 148 pt each. The row
    /// does not scroll, and each name starts after its tile and ends before the status mark's place. One more tab:
    /// the row scrolls, the new tab (selected) in view at its minimum and bench out at the start. A drag from a tab
    /// that is not selected scrolls it back without selecting or moving anything; a tap on bench picks it, and the
    /// wider minimum goes with the selection.
    func testTheTabsShareTheRowDownToTheirMinimums() throws {
        let (selectedMinimum, otherMinimum): (CGFloat, CGFloat) = (148, 114)
        launch()
        var ids = tabIds
        let frames = { (ids: [String]) in ids.map { self.capsuleTab($0).frame } }
        // At their minimums: the tabs do not fit the row (or just).
        let atMinimums = { (f: [CGRect]) in
            abs(f.map(\.width).reduce(0, +) - (selectedMinimum + otherMinimum * CGFloat(f.count - 1))) < 1
        }
        // The room as laid out, for the record: the sidebar hidden, then shown.
        for sidebar in [false, true] {
            let button = app.buttons[sidebar ? "Show Sidebar" : "Hide Sidebar"]
            if button.exists { button.tap(); sleep(2) }
            let f = frames(ids)
            print("PADTABS room sidebar=\(sidebar) window=\(win.width) room=\(f.map(\.width).reduce(0, +)) atMinimums=\(atMinimums(f))")
        }
        app.buttons["Hide Sidebar"].tap()
        sleep(2)
        let first = frames(ids)
        XCTAssertFalse(atMinimums(first), "the five tabs fit the row: \(first)")
        let start = first[0].minX, room = first.map(\.width).reduce(0, +)
        let fit = 1 + Int((room - selectedMinimum) / otherMinimum), fitBefore = Int(room / selectedMinimum)
        print("PADTABS row room=\(room) fit=\(fit) at148=\(fitBefore)")
        XCTAssertGreaterThan(fit, fitBefore, "more tabs fit than at 148 pt each")
        while ids.count < fit {
            ids.append(tabId(ids.count))
            newTab(ids[ids.count - 1])
        }
        let full = frames(ids)
        shot("strip-1-minimums")
        XCTAssertEqual(full.map(\.minX).min() ?? 0, start, accuracy: 1, "no scroll: bench where it was")
        XCTAssertLessThanOrEqual(full.map(\.maxX).max() ?? 0, start + room + 1, "every tab in the row")
        let names = ["bench", "logs", "notes", "deploy", "docs"]
        for (n, (id, r)) in zip(ids, full).enumerated() {
            let selected = capsuleTab(id).isSelected
            XCTAssertGreaterThanOrEqual(r.width, (selected ? selectedMinimum : otherMinimum) - 0.5, "\(id) at least its minimum: \(r)")
            let name = capsuleTab(id).staticTexts[n < names.count ? names[n] : "\(n + 1)"]
            XCTAssertTrue(name.exists, "\(id): its name")
            let t = name.frame
            // Some tabs (notes here) report their name's text as large as the tab: where the name is drawn
            // cannot be read there.
            if t == r { print("PADTABS name \(id): read as the whole tab"); continue }
            XCTAssertGreaterThanOrEqual(t.minX, r.minX + 14 + 22 + 7 - 1, "\(id): the tile before the name: \(t) in \(r)")
            XCTAssertGreaterThanOrEqual(t.width, 7, "\(id): the start of the name: \(t)")
            XCTAssertLessThanOrEqual(t.maxX, r.maxX - 14 - (selected ? 20 : 0) - 8 - 7 + 2,
                                     "\(id): the status mark's place after the name: \(t) in \(r)")
        }
        let extra = tabId(ids.count)
        ids.append(extra)
        newTab(extra)
        shot("strip-2-scrolls")
        let bench = capsuleTab(tabId(0)), last = capsuleTab(extra).frame
        XCTAssertLessThan(bench.frame.minX, start - 1, "one more tab: the row scrolls, bench out at the start: \(bench.frame)")
        XCTAssertLessThanOrEqual(last.maxX, start + room + 1, "the new tab in view: \(last)")
        XCTAssertEqual(last.width, selectedMinimum, accuracy: 0.5, "the selected tab at its minimum")
        XCTAssertEqual(bench.frame.width, otherMinimum, accuracy: 0.5, "the others at theirs")
        // A drag to the right from a tab that is not selected (the one before the new tab): the row scrolls back.
        let order = rowOrder(ids), sent = commandCount
        try slide(centre(capsuleTab(ids[ids.count - 2]).frame), by: 300)
        sleep(1)
        shot("strip-3-scrolled-back")
        XCTAssertEqual(bench.frame.minX, start, accuracy: 1, "scrolled back to bench: \(bench.frame)")
        XCTAssertTrue(capsuleTab(extra).isSelected, "the new tab still selected")
        XCTAssertEqual(rowOrder(ids), order, "nothing moved")
        XCTAssertEqual(commandCount, sent, "nothing sent")
        bench.tap()
        XCTAssertTrue(waitFor(2) { bench.isSelected }, "a tap picked bench")
        XCTAssertTrue(waitFor(2) {
            abs(bench.frame.width - selectedMinimum) < 0.5 && abs(self.capsuleTab(extra).frame.width - otherMinimum) < 0.5
        }, "the wider minimum went with the selection: \(bench.frame)")
    }

    /// A tile of notes (two panes) carried onto ＋ New Tab in the overview and let go there: its pane goes into a new
    /// tab, one command. Picture: overview-tile-on-new-tab.
    func testATileLetGoOnNewTabMovesItsPaneIntoANewTab() {
        launch()
        open()
        let tiles = app.descendants(matching: .any)
            .matching(NSPredicate(format: "identifier BEGINSWITH %@", "overview.tile.\(notes)")).allElementsBoundByIndex
        XCTAssertEqual(tiles.count, 2, "notes' two tiles: \(tiles.map { $0.identifier })")
        let plus = el("overview.newTab")
        guard let tile = tiles.last, plus.waitForExistence(timeout: 3) else { return XCTFail("a tile of notes and ＋ in the overview") }
        let sent = commandCount
        tile.press(forDuration: 1.2, thenDragTo: plus, withVelocity: 300, thenHoldForDuration: 1.0)
        XCTAssertTrue(waitFor(8) { self.commandCount == sent + 1 },
                      "let go on ＋: one command (last \(debugState("last")), \(commandCount - sent) sent)")
        sleep(1)
        shot("overview-tile-on-new-tab")
        print("PadTabTests overview ＋: last \(debugState("last"))")
    }

    /// A chat pane shown for a moment has its thumbnail in the overview's tile (kingfish: a chat pane).
    func testTheOverviewShowsAPanesThumbnail() {
        launch()
        el("home.row.kingfish").tap()
        XCTAssertTrue(app.webViews.firstMatch.waitForExistence(timeout: 20), "kingfish's chat page")
        sleep(4)
        open(card: "1")
        shot("overview-thumbnail")
        XCTAssertTrue(tile("m-build-w1-t0-p").exists, "the chat pane's tile")
    }
}
