import UIKit
import XCTest

// The pane screen on the debug build's made-up fleet (YAHUI_UITEST_DEMO, DemoClient: no hub; its
// commands are submitted and fail, the debug state names the last one): the tab list's "+" and its
// press-drag-release from the tab capsule, the recent workspaces under the tab list and the dim behind it,
// Rename Pane / Rename Tab and Copy Herdr Address in the pane menu, the system's interactive pop from the
// screen's left edge, quick swipes on the tab capsule, the capsule's lines (the pane's title, then the
// tab's), Home's tab bar on the way back, a pull from the tab capsule taken back up in one press (the list
// goes with the finger) and its selection ticks, a tab row carried to another place in the list at rest
// (drawn opaque), the new-tab capsule pulled out past the last tab, a long tab list scrolled by a swipe that
// starts on a row, a long tab list opened with the shown tab's row in view, and the pane switcher's pull from the
// pane button, which a finger on the button or up above it in the status bar does not count.
// meadow on studio has five tabs: bench (an agent waiting: a Needs-you row), logs, notes (two panes: a
// shell, zsh, and Scratch), deploy, docs. kingfish is on build-box.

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
        app.showHomeTab("Needs you")
        wait(el("home.row.Compaction"), 15, "bench's Needs-you row").tap()
        let capsule = wait(el("pane.tabCapsule"), 10, "the pane screen")
        XCTAssertTrue(waitFor(5) { self.tabTitle() == "bench" }, "bench: \(tabTitle())")
        return capsule
    }

    /// A tap beside the popup (it closes).
    func tapBeside() { point(window.midX, window.maxY - 120).tap() }

    /// How much of the dim over the content behind a popup is drawn (`dim` in the debug state; 0: none).
    func dim() -> Double { Double(debugState("dim")) ?? -1 }

    /// A point of the window as the screen's touches take it (`TouchPath`).
    func screen(_ p: CGPoint) -> CGPoint { point(p.x, p.y).screenPoint }

    /// The pull's phase and the dim once `reached` holds for them while the finger of `touch` is down, else as they
    /// were when it lifted. Waited for, not read at a time on the path: XCTest plays a path's moves slower than
    /// its timeline (each step takes longer than its share), so the finger is late by an amount that varies.
    func pullState(_ touch: TouchPath.Running, until reached: (_ pull: String, _ dim: Double) -> Bool) -> (pull: String, dim: Double) {
        var s = (pull: debugState("pull"), dim: dim())
        while !reached(s.pull, s.dim), !touch.done {
            RunLoop.current.run(until: Date().addingTimeInterval(0.05))
            s = (debugState("pull"), dim())
        }
        return s
    }

    /// One phase of the pull in a run of samples: when it was first and last seen, and the dim at each sample.
    struct PullStretch {
        let pull: String
        let from: Date
        var to: Date
        var dims: [(at: Date, dim: Double)]
        var seconds: TimeInterval { to.timeIntervalSince(from) }
        /// The longest time the dim stayed at 0 in this stretch.
        var longestUndimmed: TimeInterval {
            var best = 0.0, start: Date?
            for s in dims {
                if s.dim > 0.001 { start = nil; continue }
                if start == nil { start = s.at }
                best = max(best, s.at.timeIntervalSince(start!))
            }
            return best
        }
    }

    /// The pull's phases while the finger of `touch` is down, in turn (sampled until it lifts; `none`, before the
    /// pull begins and after it ends, left out).
    func pullStretches(_ touch: TouchPath.Running) -> [PullStretch] {
        var out: [PullStretch] = []
        while !touch.done {
            let now = Date(), pull = debugState("pull"), d = dim()
            if pull != "none" {
                if out.last?.pull == pull {
                    out[out.count - 1].to = now
                    out[out.count - 1].dims.append((now, d))
                } else {
                    out.append(PullStretch(pull: pull, from: now, to: now, dims: [(now, d)]))
                }
            }
            RunLoop.current.run(until: Date().addingTimeInterval(0.05))
        }
        return out
    }

    /// The selection ticks played on the pane screen so far.
    func ticks() -> Int { Int(debugState("ticks")) ?? -1 }

    /// The ticks once there are at least `count` while the finger of `touch` is down, else as they were when it
    /// lifted (waited for, as `pullState`).
    func ticks(_ touch: TouchPath.Running, reaching count: Int) -> Int {
        var n = ticks()
        while n < count, !touch.done {
            RunLoop.current.run(until: Date().addingTimeInterval(0.05))
            n = ticks()
        }
        return n
    }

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
        // Let go on the "+": a new tab asked for (the demo adds it). Last, so the other tabs' rows are as read.
        from.press(forDuration: 0.1, thenDragTo: point(add.midX, add.midY), withVelocity: .slow, thenHoldForDuration: 0.4)
        XCTAssertTrue(waitFor(5) { self.debugState("last") == "tab.create" }, "let go on +: New Tab (\(debugState("last")))")
        XCTAssertTrue(waitFor(3) { !self.el("tablist.add").exists }, "and the list closed")
    }

    /// The pane menu: Rename Pane… and Rename Tab… above the Close items; each asks for the new name. Copy Herdr
    /// Address after Mute Tab, above Close Pane; it copies and the menu closes.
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
        // Copy Herdr Address (the demo's panes carry Herdr's IDs): after Mute Tab, above Close Pane.
        let copy = wait(el("pane.menu.copyHerdrAddress"), 5, "Copy Herdr Address")
        XCTAssertTrue(copy.label.contains("Copy Herdr Address"), copy.label)
        XCTAssertGreaterThan(copy.frame.minY, wait(el("pane.menu.muteTab"), 5, "Mute Tab").frame.minY, "after Mute Tab")
        XCTAssertLessThanOrEqual(copy.frame.maxY, closePane.frame.minY + 1, "above Close Pane")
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
        // Copy Herdr Address: the menu closes, as after the phone's other copies, and the pasteboard changes; nothing
        // is sent. Its text is not read here (a read from the test runner asks to paste); the unit test reads the entry's.
        UIPasteboard.general.string = "nothing copied"
        let before = UIPasteboard.general.changeCount
        wait(el("pane.map"), 5).tap()
        wait(el("pane.menu.copyHerdrAddress"), 5, "Copy Herdr Address").tap()
        XCTAssertTrue(waitFor(3) { !self.el("pane.menu").exists }, "the menu closed after Copy")
        XCTAssertTrue(waitFor(3) { UIPasteboard.general.changeCount > before }, "the pasteboard changed")
        XCTAssertTrue(UIPasteboard.general.hasStrings, "a text on the pasteboard")
        XCTAssertEqual(debugState("last"), "tab.rename", "Copy sent nothing")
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
        XCTAssertTrue(waitFor(5) { self.app.onHome && self.el("home.row.Compaction").isHittable }, "swiped back to Needs you")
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
        XCTAssertTrue(el("home.row.Compaction").isHittable, "Needs you")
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

    /// Under the tabs and the "+", past a hairline: the recent workspaces (the pane switcher's section, each
    /// with its machine), and the content behind the list dimmed a little (not behind the pane menu). Letting
    /// go on one during the pull from the tab capsule opens that workspace, as letting go on a tab selects it.
    func test7TabListRecentWorkspaces() {
        launch()
        // kingfish shown, then meadow: kingfish is one of meadow's recent workspaces.
        app.showHomeTab("Machines")
        wait(el("home.row.kingfish"), 15, "kingfish").tap()
        wait(el("pane.tabCapsule"), 10, "kingfish's pane screen")
        el("pane.back").tap()
        XCTAssertTrue(waitFor(10) { self.app.onHome }, "Home")
        app.showHomeTab("Needs you")
        let capsule = openMeadow()
        XCTAssertEqual(dim(), 0, accuracy: 0.001, "at rest: no dim")
        el("pane.map").tap()
        wait(el("pane.menu.switchPane"), 5, "the pane menu")
        XCTAssertEqual(dim(), 0, accuracy: 0.001, "no dim behind the pane menu")
        tapBeside()
        XCTAssertTrue(waitFor(3) { !self.el("pane.menu").exists }, "the menu closed")
        // The tab list: the tabs, the "+", then the recent workspaces.
        capsule.tap()
        let add = wait(el("tablist.add"), 5, "the + under the tabs")
        let section = wait(el("tablist.recent.all"), 5, "the recent workspaces under the tab list")
        let kingfish = wait(el("tablist.recent.all.kingfish"), 5, "kingfish among them")
        XCTAssertGreaterThan(section.frame.minY, add.frame.maxY, "under the +")
        let title = section.descendants(matching: .any).matching(NSPredicate(format: "label == %@", "Recent Workspaces")).firstMatch
        XCTAssertTrue(title.exists, "the section's title")
        XCTAssertTrue(kingfish.label.contains("build-box"), "kingfish with its machine: \(kingfish.label)")
        XCTAssertTrue(waitFor(3) { self.dim() > 0 }, "the content behind the list dimmed: \(dim())")
        shot("panescreen-7-tab-list-recents")
        let entry = kingfish.frame
        tapBeside()
        XCTAssertTrue(waitFor(3) { !self.el("tablist.add").exists }, "the list closed")
        XCTAssertEqual(dim(), 0, accuracy: 0.001, "and the dim with it")
        // The first pull from the capsule, let go on kingfish: kingfish, not through Home.
        let from = capsule.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5))
        from.press(forDuration: 0.1, thenDragTo: point(entry.midX, entry.midY), withVelocity: .slow, thenHoldForDuration: 0.4)
        XCTAssertTrue(waitFor(5) { self.tabTitle() == "1" }, "let go on kingfish: kingfish (\(tabTitle()))")
        XCTAssertTrue(waitFor(3) { !self.el("tablist.add").exists }, "and the list closed")
        XCTAssertFalse(app.onHome, "not through Home")
    }

    /// The tab capsule's main line is the shown pane's (its agent's mark and title), the tab's title under it:
    /// VoiceOver reads them in that order (the value stays the tab's title), and both follow a tab or a pane switch.
    func test8CapsulePaneThenTab() {
        launch()
        let capsule = openMeadow()
        XCTAssertTrue(capsule.label.hasPrefix("Compaction, bench"), "the pane's title, then the tab's: \(capsule.label)")
        capsule.tap()
        wait(el("tablist.notes"), 5, "notes in the tab list").tap()
        XCTAssertTrue(waitFor(5) { self.tabTitle() == "notes" }, "notes: \(tabTitle())")
        for pane in ["Scratch", "zsh"] {
            wait(el("pane.map"), 5, "the pane button").tap()
            wait(el("pane.menu.switchPane"), 5, "Switch Pane…").tap()
            wait(el("switcher.tile.\(pane)"), 5, "\(pane)'s tile").tap()
            XCTAssertTrue(waitFor(5) { capsule.label.hasPrefix("\(pane), notes") }, "\(pane), then notes: \(capsule.label)")
            XCTAssertEqual(tabTitle(), "notes", "the value: the tab's title")
        }
        shot("panescreen-8-capsule-pane-then-tab")
    }

    /// One press on the tab capsule, pulled down, back up to where it came down and let go: the list came and
    /// went with the finger, the dim with it, and nothing changed. Then one press pulled down, back up, down
    /// again onto a row and let go: the list came back with the finger, and that row's tab is shown. Then one
    /// press down onto the first row, resting there, on down past the next row onto the third, let go: a
    /// selection tick on each row arrived on, none while resting on one.
    func test9TabListPullBackCloses() throws {
        launch()
        let capsule = openMeadow()
        // Where the rows are: open the list once to read them, then close it.
        capsule.tap()
        let deploy = wait(el("tablist.deploy"), 5).frame
        let bench = wait(el("tablist.bench"), 5).frame
        let notes = wait(el("tablist.notes"), 5).frame
        tapBeside()
        XCTAssertTrue(waitFor(3) { !self.el("tablist.deploy").exists }, "closed")
        let start = CGPoint(x: capsule.frame.midX, y: capsule.frame.midY)
        let below = CGPoint(x: start.x, y: deploy.maxY + 120)
        let last = debugState("last")

        // Down, held; back up to where it came down, held; let go.
        var path = TouchPath(down: screen(start), hold: 0.1)
        path.move(to: screen(below), speed: 400, rest: 1.5)
        path.move(to: screen(start), speed: 400, rest: 1.5)
        let touch = try path.start(in: app)
        let pulled = pullState(touch) { pull, dim in pull == "open" && dim > 0.9 }
        let returned = pullState(touch) { pull, _ in pull == "closed" }
        try touch.wait()
        XCTAssertEqual(pulled.pull, "open", "pulled down: the pull is open")
        XCTAssertGreaterThan(pulled.dim, 0.9, "pulled down: the dim in full: \(pulled.dim)")
        XCTAssertEqual(returned.pull, "closed", "back where it came down: closed")
        XCTAssertEqual(returned.dim, 0, accuracy: 0.001, "back where it came down: the dim gone with the list")
        XCTAssertTrue(waitFor(3) { !self.el("tablist.deploy").exists && self.debugState("pull") == "none" }, "let go there: the list closed")
        XCTAssertEqual(dim(), 0, accuracy: 0.001, "no dim")
        XCTAssertEqual(tabTitle(), "bench", "the same tab")
        XCTAssertEqual(debugState("last"), last, "nothing asked for")
        shot("panescreen-9-pulled-back")

        // Down, back up, down again onto deploy, let go: deploy.
        var again = TouchPath(down: screen(start), hold: 0.1)
        again.move(to: screen(below), speed: 400, rest: 0.6)
        again.move(to: screen(start), speed: 400, rest: 1.2)
        again.move(to: screen(CGPoint(x: deploy.midX, y: deploy.midY)), speed: 400, rest: 1.5)
        let touch2 = try again.start(in: app)
        let opened = pullState(touch2) { pull, _ in pull == "open" }
        let between = pullState(touch2) { pull, _ in pull == "closed" }
        let down = pullState(touch2) { pull, _ in pull == "open" }
        try touch2.wait()
        XCTAssertEqual(opened.pull, "open", "pulled down: open")
        XCTAssertEqual(between.pull, "closed", "back up in the same press: closed")
        XCTAssertEqual(between.dim, 0, accuracy: 0.001, "no dim then")
        XCTAssertEqual(down.pull, "open", "down again: open again")
        XCTAssertGreaterThan(down.dim, 0, "and the dim with it")
        XCTAssertTrue(waitFor(5) { self.tabTitle() == "deploy" }, "let go on deploy: deploy (\(tabTitle()))")
        XCTAssertTrue(waitFor(3) { !self.el("tablist.deploy").exists }, "and the list closed")

        // Down onto bench, resting; on down past logs onto notes, resting; let go: notes. A tick on bench, none
        // while resting there, then one each for logs and notes.
        let before = ticks()
        var third = TouchPath(down: screen(start), hold: 0.1)
        third.move(to: screen(CGPoint(x: bench.midX, y: bench.midY)), speed: 300, rest: 2.0)
        third.move(to: screen(CGPoint(x: notes.midX, y: notes.midY)), speed: 300, rest: 1.5)
        let touch3 = try third.start(in: app)
        let onBench = ticks(touch3, reaching: before + 1)
        // Well inside the rest on bench (the moves run late, the rests keep their length).
        RunLoop.current.run(until: Date().addingTimeInterval(0.8))
        let atRest = ticks()
        let past = ticks(touch3, reaching: before + 3)
        try touch3.wait()
        XCTAssertEqual(onBench, before + 1, "onto bench: one tick")
        XCTAssertEqual(atRest, onBench, "resting on bench: none more")
        XCTAssertEqual(past, before + 3, "past logs onto notes: one each")
        XCTAssertTrue(waitFor(5) { self.tabTitle() == "notes" }, "let go on notes: notes (\(tabTitle()))")
        XCTAssertEqual(ticks(), before + 3, "letting go adds none")
    }

    /// The list pulled open and left open; a long press on bench (the first row) lifts it, a drag below logs
    /// carries it there with a tick as it takes logs' place, and letting go moves it there (one `tab.move`), the
    /// list staying open with logs first; bench is still the shown tab, and a tap on a row still switches.
    func test10TabListLongPressReorder() throws {
        launch()
        let capsule = openMeadow()
        let from = capsule.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5))
        from.press(forDuration: 0.1, thenDragTo: point(window.midX, window.maxY - 100), withVelocity: .slow, thenHoldForDuration: 0.3)
        let bench = wait(el("tablist.bench"), 3, "let go beside the rows: the list stays open").frame
        let logs = wait(el("tablist.logs"), 3).frame
        XCTAssertLessThan(bench.minY, logs.minY, "bench first")
        XCTAssertTrue(waitFor(3) { self.debugState("pull") == "none" }, "the pull ended")
        let before = ticks()
        shot("panescreen-10-list-open")

        var carry = TouchPath(down: screen(CGPoint(x: bench.midX, y: bench.midY)), hold: 0.8)
        carry.move(to: screen(CGPoint(x: bench.midX, y: logs.midY + 14)), speed: 150, rest: 0.5)
        try carry.perform(in: app)
        XCTAssertTrue(waitFor(5) { self.el("tablist.logs").frame.minY < self.el("tablist.bench").frame.minY },
                      "logs, then bench: \(el("tablist.logs").frame) \(el("tablist.bench").frame)")
        XCTAssertTrue(waitFor(5) { self.debugState("last") == "tab.move" }, "one tab.move: \(debugState("last"))")
        XCTAssertEqual(ticks(), before + 1, "one tick: bench took logs' place")
        XCTAssertEqual(tabTitle(), "bench", "bench is still the shown tab")
        XCTAssertTrue(el("tablist.notes").exists, "the list stays open")
        shot("panescreen-10-reordered")

        // A tap still switches.
        el("tablist.notes").tap()
        XCTAssertTrue(waitFor(5) { self.tabTitle() == "notes" }, "a tap on notes: notes (\(tabTitle()))")
        XCTAssertTrue(waitFor(3) { !self.el("tablist.notes").exists }, "and the list closed")
    }

    /// On the last tab (docs), a short swipe toward a next tab springs back and opens nothing; a long one pulls the
    /// new-tab capsule out past its armed point (one tick) and letting go starts the new-tab flow.
    func test11NewTabPastTheLastTab() {
        launch()
        let capsule = openMeadow()
        capsule.tap()
        wait(el("tablist.docs"), 5, "docs, the last tab").tap()
        XCTAssertTrue(waitFor(5) { self.tabTitle() == "docs" }, "docs: \(tabTitle())")
        let last = debugState("last")
        let before = ticks()
        let c = capsule.coordinate(withNormalizedOffset: CGVector(dx: 0.7, dy: 0.5))

        c.press(forDuration: 0.05, thenDragTo: c.withOffset(CGVector(dx: -40, dy: 0)), withVelocity: .slow, thenHoldForDuration: 0.2)
        RunLoop.current.run(until: Date().addingTimeInterval(1))
        XCTAssertEqual(tabTitle(), "docs", "a short swipe: still docs")
        XCTAssertEqual(debugState("last"), last, "a short swipe: no new tab")
        XCTAssertEqual(ticks(), before, "short of the armed point: no tick")

        c.press(forDuration: 0.05, thenDragTo: c.withOffset(CGVector(dx: -220, dy: 0)), withVelocity: .slow, thenHoldForDuration: 0.2)
        XCTAssertTrue(waitFor(5) { self.debugState("last") == "tab.create" }, "a long swipe: the new-tab flow (\(debugState("last")))")
        XCTAssertEqual(ticks(), before + 1, "one tick as it was armed")
        shot("panescreen-11-new-tab")
    }

    /// A tab list longer than its room scrolls under a swipe that starts on a row (the long press that lifts a
    /// row does not hold the list still), and stays open: no tab change, nothing asked for.
    func test12LongTabListScrollsUnderARow() throws {
        launch()
        let capsule = openMeadow()
        // Six more tabs: more rows than the list has room for. The last is shown, so the list opens with its row in
        // view, the rows scrolled toward their end.
        addTabs(6)
        let shown = tabTitle()
        capsule.tap()
        let row = wait(el("tablist.\(shown)"), 5, "the shown tab's row").frame
        sleep(1)
        let last = debugState("last")
        func rowY() -> CGFloat? { let r = el("tablist.\(shown)"); return r.exists ? r.frame.minY : nil }

        // Down from the shown tab's row by 150 points, held there, then let go.
        var path = TouchPath(down: screen(CGPoint(x: row.midX, y: row.midY)), hold: 0.05)
        path.move(to: screen(CGPoint(x: row.midX, y: row.midY + 150)), speed: 300, rest: 1.5)
        let touch = try path.start(in: app)
        let moved = waitFor(path.duration + 2) { (rowY() ?? row.minY) > row.minY + 60 }
        try touch.wait()
        XCTAssertTrue(moved, "the rows went down with the finger: \(shown) at \(String(describing: rowY())), from \(row.minY)")
        sleep(1)
        XCTAssertTrue(el("tablist.docs").exists, "the list stays open")
        XCTAssertEqual(tabTitle(), shown, "no tab change")
        XCTAssertEqual(debugState("last"), last, "nothing asked for")
        shot("panescreen-12-long-list-scrolled")
    }

    /// `count` new tabs from the tab list's "+", one at a time (each new tab is shown). Once the rows scroll, the
    /// list opens at the shown tab with the "+" under its foot: the rows are swiped up to the "+" first.
    func addTabs(_ count: Int) {
        let capsule = el("pane.tabCapsule")
        for _ in 0..<count {
            capsule.tap()
            let add = wait(el("tablist.add"), 5, "the +")
            sleep(1)
            if add.frame.maxY > listRows().frame.maxY {
                listRows().swipeUp(velocity: .slow)
                sleep(1)
            }
            XCTAssertLessThanOrEqual(add.frame.maxY, listRows().frame.maxY + 1, "the + in view")
            add.tap()
            XCTAssertTrue(waitFor(3) { !self.el("tablist.add").exists }, "the list closed")
            sleep(1)
        }
    }

    /// With more tabs than the list has room for, it opens with the shown tab's row in view: the last of six new
    /// tabs shown (its row further down the rows than the list is tall), the list tapped open: that row is inside
    /// the rows' frame, scrolled to by the least (the list's padding under it). Pulled out of the tab capsule the
    /// list opens the same way: letting go on the row above it picks that tab.
    func test13ListOpensAtTheShownTab() {
        launch()
        let capsule = openMeadow()
        addTabs(6)
        let labels = ["bench", "logs", "notes", "deploy", "docs"] + (6...11).map { "\($0)" }
        XCTAssertEqual(tabTitle(), labels.last, "the last new tab shown")
        capsule.tap()
        let rows = listRows().frame
        let row = wait(el("tablist.\(labels[10])"), 5, "the shown tab's row").frame
        let first = wait(el("tablist.bench"), 5, "the first row").frame
        XCTAssertGreaterThan(row.maxY - first.minY, rows.height, "the shown tab's row further down the rows than the list is tall")
        XCTAssertGreaterThanOrEqual(row.minY, rows.minY - 1, "the shown tab's row inside the list: \(row) in \(rows)")
        XCTAssertLessThanOrEqual(row.maxY, rows.maxY + 1, "the shown tab's row inside the list: \(row) in \(rows)")
        XCTAssertEqual(row.maxY, rows.maxY - 8, accuracy: 2, "scrolled by the least: the list's padding under it")
        shot("panescreen-13-opens-at-the-shown-tab")
        let above = wait(el("tablist.\(labels[9])"), 5, "the row above it").frame
        tapBeside()
        XCTAssertTrue(waitFor(3) { !self.el("tablist").exists }, "closed")

        // Pulled out of the capsule onto the row above, let go there: that tab.
        capsule.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5))
            .press(forDuration: 0.1, thenDragTo: point(above.midX, above.midY), withVelocity: .slow, thenHoldForDuration: 0.4)
        XCTAssertTrue(waitFor(5) { self.tabTitle() == labels[9] }, "let go on \(labels[9]): \(tabTitle())")
        XCTAssertTrue(waitFor(3) { !self.el("tablist").exists }, "and the list closed")
    }

    /// The tab list's rows as they scroll: the scroll view in the list (the list itself when nothing else is in it).
    func listRows() -> XCUIElement {
        let list = wait(el("tablist"), 5, "the tab list")
        return list.elementType == .scrollView ? list : list.scrollViews.firstMatch
    }

    /// A row lifted and carried over the next one is opaque: down its empty end, where the next row lies under its
    /// lower part and nothing under its upper part, one colour (the row it passes over does not show through).
    func test14CarriedRowIsOpaque() throws {
        launch()
        let capsule = openMeadow()
        let from = capsule.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5))
        from.press(forDuration: 0.1, thenDragTo: point(window.midX, window.maxY - 100), withVelocity: .slow, thenHoldForDuration: 0.3)
        let bench = wait(el("tablist.bench"), 3, "let go beside the rows: the list stays open").frame
        let logs = wait(el("tablist.logs"), 3).frame
        XCTAssertTrue(waitFor(3) { self.debugState("pull") == "none" }, "the pull ended")
        sleep(1)

        // bench carried down short of logs' middle (logs stays in its place, under bench's lower part), held there.
        let dy = logs.midY - 10 - bench.midY
        var carry = TouchPath(down: screen(CGPoint(x: bench.midX, y: bench.midY)), hold: 0.8)
        carry.move(to: screen(CGPoint(x: bench.midX, y: bench.midY + dy)), speed: 120, rest: 2.5)
        let touch = try carry.start(in: app)
        RunLoop.current.run(until: touch.started.addingTimeInterval(carry.duration - 1.0))
        let screenshot = XCUIScreen.main.screenshot()
        try touch.wait()
        let carried = bench.offsetBy(dx: 0, dy: dy)
        XCTAssertGreaterThan(carried.maxY, logs.minY + 20, "logs under the carried row's lower part")
        let x = carried.minX + carried.width * 0.78
        let line = column(screenshot, x: x, from: carried.minY + 8, to: carried.maxY - 8)
        XCTAssertFalse(line.isEmpty, "the screen's pixels")
        let spread = (0..<3).map { c in (line.map { Int($0[c]) }.max() ?? 0) - (line.map { Int($0[c]) }.min() ?? 0) }.max() ?? 0
        XCTAssertLessThanOrEqual(spread, 3, "one colour down the carried row: \(line.first ?? []) to \(line.last ?? [])")
        let attachment = XCTAttachment(screenshot: screenshot)
        attachment.name = "panescreen-14-carried-row"
        add(attachment)
    }

    /// One press on the pane button: out down-left, the switcher open with the dim in full; back onto the button,
    /// closed; on up into the status bar and held there, still closed with no dim (up above the button is not a
    /// pull); down onto the button and out down-left again, open; then left along the bar onto the tab capsule, still
    /// open, and let go there: the switcher stays. Then one press straight up from the button into the status bar,
    /// let go there: the switcher closed, the pane menu not opened, nothing asked for.
    func test15PaneButtonPullNotAboveTheButton() throws {
        launch()
        let capsule = openMeadow()
        let button = wait(el("pane.map"), 5, "the pane button").frame
        let start = CGPoint(x: button.midX, y: button.midY)
        let out = CGPoint(x: start.x - 80, y: start.y + 140)
        let statusBar = CGPoint(x: start.x, y: button.minY * 0.4)
        XCTAssertGreaterThan(button.minY - statusBar.y, 24, "the status bar point well above the button: \(button)")
        let onCapsule = CGPoint(x: capsule.frame.midX, y: start.y)
        XCTAssertGreaterThan(start.x - onCapsule.x, 80, "the tab capsule left of the button: \(capsule.frame)")
        let last = debugState("last")

        var path = TouchPath(down: screen(start), hold: 0.1)
        path.move(to: screen(out), speed: 400, rest: 1.0)
        path.move(to: screen(start), speed: 400, rest: 0.6)
        path.move(to: screen(statusBar), speed: 400, rest: 3.0)
        path.move(to: screen(start), speed: 400, rest: 0.4)
        path.move(to: screen(out), speed: 400, rest: 0.8)
        path.move(to: screen(CGPoint(x: start.x - 60, y: start.y)), speed: 400)
        path.move(to: screen(onCapsule), speed: 400, rest: 1.0)
        let touch = try path.start(in: app)
        var stretches = pullStretches(touch)
        try touch.wait()
        // Before the finger is out of the start region the pull is closed: from its first opening on.
        if stretches.first?.pull == "closed" { stretches.removeFirst() }
        let phases = stretches.map(\.pull)
        XCTAssertEqual(phases, ["open", "closed", "open"],
                       "out, back and up into the status bar, out again: \(stretches.map { "\($0.pull) \(String(format: "%.1f", $0.seconds))s" })")
        guard phases == ["open", "closed", "open"] else { return }
        XCTAssertGreaterThan(stretches[0].dims.map(\.dim).max() ?? 0, 0.9, "out: the dim in full")
        // The closed stretch holds the 3 s in the status bar (rests keep their length; the moves only run late).
        XCTAssertGreaterThan(stretches[1].seconds, 2.5, "up in the status bar: still closed (\(stretches[1].seconds) s)")
        XCTAssertGreaterThan(stretches[1].longestUndimmed, 2.0, "up in the status bar: no dim (\(stretches[1].longestUndimmed) s)")
        XCTAssertGreaterThan(stretches[2].dims.last?.dim ?? 0, 0.9, "on the tab capsule: open in full")
        XCTAssertTrue(waitFor(3) { self.debugState("pull") == "none" }, "the pull ended")
        XCTAssertTrue(el("switcher.done").exists, "let go on the tab capsule: the switcher stays")
        shot("panescreen-15-switcher-stays")
        el("switcher.done").tap()
        XCTAssertTrue(waitFor(3) { !self.el("switcher.done").exists }, "the switcher closed")

        // Straight up into the status bar, let go there.
        var up = TouchPath(down: screen(start), hold: 0.1)
        up.move(to: screen(statusBar), speed: 400, rest: 1.0)
        let touch2 = try up.start(in: app)
        let held = pullStretches(touch2)
        try touch2.wait()
        XCTAssertFalse(held.contains { $0.pull == "open" }, "up above the button: never open: \(held.map(\.pull))")
        XCTAssertLessThanOrEqual(held.last?.dims.last?.dim ?? 0, 0.001, "in the status bar: no dim")
        XCTAssertTrue(waitFor(3) { self.debugState("pull") == "none" && !self.el("switcher.done").exists }, "let go there: the switcher closed")
        XCTAssertFalse(el("pane.menu").exists, "and the pane menu not opened")
        XCTAssertEqual(dim(), 0, accuracy: 0.001, "no dim")
        XCTAssertEqual(tabTitle(), "bench", "the same tab")
        XCTAssertEqual(debugState("last"), last, "nothing asked for")
    }

    /// One press on the pane button slid up into the status bar at about a point a step: up-left to where the
    /// signal is, along to the screen's top right corner, back down onto the button and straight up to the top,
    /// resting on the way: the switcher never comes (the pull never begins, so nothing is put up and nothing is
    /// dimmed), and letting go up there opens no menu and asks for nothing.
    func test16PaneButtonSlideUpToTheSignalNeverShowsTheSwitcher() throws {
        launch()
        openMeadow()
        let button = wait(el("pane.map"), 5, "the pane button").frame
        let start = CGPoint(x: button.midX, y: button.midY)
        // The status bar is the safe area over the bar; the button's top is 4 pt under it.
        let statusBar = button.minY - 4
        XCTAssertGreaterThan(statusBar, 30, "a status bar above the button: \(button)")
        let signal = CGPoint(x: window.width - 98, y: statusBar * 0.45)
        let corner = CGPoint(x: window.width - 2, y: 2)
        let up = CGPoint(x: start.x, y: 2)
        let last = debugState("last")

        var path = TouchPath(down: screen(start), hold: 0.1)
        path.move(to: screen(signal), speed: 50, rest: 0.6)
        path.move(to: screen(corner), speed: 50, rest: 0.6)
        path.move(to: screen(start), speed: 50, rest: 0.3)
        path.move(to: screen(up), speed: 50, rest: 0.6)
        let touch = try path.start(in: app)
        var pulls: Set<String> = [], dims = 0.0, switcher = false, samples = 0
        while !touch.done {
            let v = el("pane.pagerState").value as? String ?? ""
            for word in v.split(separator: " ") {
                if word.hasPrefix("pull=") { pulls.insert(String(word.dropFirst(5))) }
                if word.hasPrefix("dim="), let d = Double(word.dropFirst(4)) { dims = max(dims, d) }
            }
            if samples % 5 == 0, el("switcher.done").exists { switcher = true }
            samples += 1
            RunLoop.current.run(until: Date().addingTimeInterval(0.02))
        }
        try touch.wait()
        XCTAssertGreaterThan(samples, 10, "sampled on the way")
        XCTAssertEqual(pulls, ["none"], "the pull never began on the way up: \(pulls)")
        XCTAssertEqual(dims, 0, accuracy: 0.001, "nothing dimmed")
        XCTAssertFalse(switcher, "the switcher never there")
        shot("panescreen-16-slid-up-to-the-signal")
        XCTAssertTrue(waitFor(2) { self.debugState("pull") == "none" }, "no pull after the lift")
        XCTAssertFalse(el("switcher.done").exists, "no switcher")
        XCTAssertFalse(el("pane.menu").exists, "a slide, not a tap: no pane menu")
        XCTAssertEqual(tabTitle(), "bench", "the same tab")
        XCTAssertEqual(debugState("last"), last, "nothing asked for")
    }

    /// The screen's colours (red, green, blue) down the vertical line at `x` from `from` to `to` (window points), a
    /// pixel each.
    func column(_ shot: XCUIScreenshot, x: CGFloat, from: CGFloat, to: CGFloat) -> [[UInt8]] {
        guard let image = shot.image.cgImage, window.width > 0 else { return [] }
        let w = image.width, h = image.height, scale = CGFloat(w) / window.width
        var data = [UInt8](repeating: 0, count: w * h * 4)
        let drawn = data.withUnsafeMutableBytes { bytes -> Bool in
            guard let ctx = CGContext(data: bytes.baseAddress, width: w, height: h, bitsPerComponent: 8, bytesPerRow: w * 4,
                                      space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)
            else { return false }
            ctx.draw(image, in: CGRect(x: 0, y: 0, width: w, height: h))
            return true
        }
        guard drawn else { return [] }
        let px = min(max(Int(x * scale), 0), w - 1)
        return (Int(from * scale)..<Int(to * scale)).filter { $0 >= 0 && $0 < h }.map { y in
            let i = (y * w + px) * 4
            return [data[i], data[i + 1], data[i + 2]]
        }
    }
}
