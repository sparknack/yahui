import UIKit
import XCTest

// The pane switcher on the debug build's made-up fleet (YAHUI_UITEST_DEMO, DemoClient: no hub; commands are
// submitted and fail, the debug state names the last one): the long-press menu on a pane's tile, the
// recent workspaces under the layout (one column, or the workspace's group beside it when the group has one to
// show; each with its machine), a capsule tapped or let go on from the pane button, the dim behind the switcher, the keyboard put
// away when the switcher opens, a drag from the pane button taken back to it (the switcher goes with the
// finger) in one press, and the selection ticks of a drag over the tiles.
// meadow (studio) and carousel (build-box) are in the group Release; kingfish (build-box, a chat pane) in Lab.
// studio has a carousel too.

final class PaneSwitcherTests: XCTestCase {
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

    /// A point of the window as the screen's touches take it (`TouchPath`).
    func screen(_ p: CGPoint) -> CGPoint { point(p.x, p.y).screenPoint }

    /// The pull's phase and how much of the dim is drawn once `reached` holds for them while the finger of `touch`
    /// is down, else as they were when it lifted. Waited for, not read at a time on the path: XCTest plays a path's
    /// moves slower than its timeline (each step takes longer than its share), so the finger is late by an amount
    /// that varies.
    func pullState(_ touch: TouchPath.Running, until reached: (_ pull: String, _ dim: Double) -> Bool) -> (pull: String, dim: Double) {
        func read() -> (pull: String, dim: Double) { (debugState("pull"), Double(debugState("dim")) ?? -1) }
        var s = read()
        while !reached(s.pull, s.dim), !touch.done {
            RunLoop.current.run(until: Date().addingTimeInterval(0.05))
            s = read()
        }
        return s
    }

    func debugState(_ name: String) -> String {
        let v = el("pane.pagerState").value as? String ?? ""
        return v.split(separator: " ").first { $0.hasPrefix(name + "=") }.map { String($0.dropFirst(name.count + 1)) } ?? ""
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

    func openSwitcher() {
        wait(el("pane.map"), 10, "the pane button").tap()
        wait(el("pane.menu.switchPane"), 5, "Switch Pane…").tap()
        wait(el("switcher.done"), 5, "the pane switcher")
    }

    func back() {
        wait(el("pane.back"), 5, "Back").tap()
        XCTAssertTrue(waitFor(10) { self.app.onHome }, "Home")
    }

    /// meadow from its Needs-you row (bench, Compaction's tab).
    func openMeadow() {
        app.showHomeTab("Needs you")
        wait(el("home.row.Compaction"), 15, "bench's Needs-you row").tap()
        wait(el("pane.tabCapsule"), 10, "meadow's pane screen")
        XCTAssertTrue(waitFor(5) { self.tabTitle() == "bench" }, "bench: \(tabTitle())")
    }

    /// A long press on a tile: Show Terminal / Show Chat and the pane's Split Right, Split Down, Rename Pane…,
    /// Close Pane; Rename Pane… asks for that pane's name; a tap on the tile still switches.
    func test1LongPressMenu() {
        launch()
        openMeadow()
        openSwitcher()
        let tile = wait(el("switcher.tile.Compaction"), 5, "Compaction's tile")
        tile.press(forDuration: 1.0)
        for title in ["Split Right", "Split Down", "Rename Pane…", "Close Pane"] {
            wait(app.buttons[title], 5, "\(title) in the long-press menu")
        }
        XCTAssertTrue(app.buttons["Split Right"].frame.minY < app.buttons["Close Pane"].frame.minY, "Close Pane last")
        shot("switcher-1-long-press")
        app.buttons["Rename Pane…"].tap()
        let alert = wait(app.alerts.firstMatch, 5, "the rename alert")
        XCTAssertEqual(alert.textFields.firstMatch.value as? String, "Compaction", "the long-pressed pane's title")
        XCTAssertFalse(el("switcher.done").exists, "the switcher closed")
        alert.buttons["Cancel"].tap()
        XCTAssertTrue(waitFor(3) { !self.app.alerts.firstMatch.exists })
        // Close Pane: the pane menu's own flow (a confirmation, or the command).
        openSwitcher()
        wait(el("switcher.tile.Compaction"), 5).press(forDuration: 1.0)
        wait(app.buttons["Close Pane"], 5).tap()
        XCTAssertTrue(waitFor(5) { self.app.sheets.firstMatch.exists || self.debugState("last").hasPrefix("pane.close") || self.debugState("last").hasPrefix("tab.close") },
                      "Close Pane asked for a confirmation or the close: \(debugState("last"))")
        if app.sheets.firstMatch.exists {
            // Cancel where the dialog draws one; a dialog drawn as a popover at the touch has none and goes with
            // a tap outside it.
            let cancel = el("confirm.cancel"), outside = app.otherElements["PopoverDismissRegion"]
            if cancel.exists && cancel.isHittable { cancel.tap() } else if outside.exists { outside.tap() } else { point(window.midX, window.height * 0.25).tap() }
            XCTAssertTrue(waitFor(3) { !self.app.sheets.firstMatch.exists }, "the confirmation went: \(app.sheets.firstMatch.debugDescription.prefix(800))")
        }
        // A tap on the tile switches (and closes the switcher).
        openSwitcher()
        el("switcher.tile.Compaction").tap()
        XCTAssertTrue(waitFor(3) { !self.el("switcher.done").exists }, "a tap switches and closes")
    }

    /// Workspace Groups not offered: the recent capsules under "Recent Workspaces", each with its machine, most recent
    /// first, in one column across the panel (no group's column); the content behind the switcher dimmed a little. A
    /// tap on a capsule opens that workspace on the pane it showed last, without Home in between.
    func test2aRecentCapsulesInOneColumn() {
        launch()
        // kingfish (build-box), fix-sync (studio, under yahui), then meadow.
        app.showHomeTab("All")
        wait(el("home.row.kingfish"), 15, "kingfish").tap()
        wait(el("pane.tabCapsule"), 10)
        back()
        if !el("home.row.fix-sync").waitForExistence(timeout: 3) { el("home.row.yahui").tap() }
        wait(el("home.row.fix-sync"), 10, "fix-sync on studio").tap()
        wait(el("pane.tabCapsule"), 10)
        back()
        openMeadow()
        openSwitcher()
        let recent = wait(el("switcher.recent.all"), 5, "the recent column")
        let fixSync = wait(el("switcher.recent.all.fix-sync"), 5, "fix-sync under Recent")
        let kingfish = wait(el("switcher.recent.all.kingfish"), 5, "kingfish under Recent")
        XCTAssertFalse(el("switcher.recent.group").exists, "no group's column")
        XCTAssertGreaterThan(recent.frame.width, window.width * 0.7, "one column across the panel: \(recent.frame) in \(window)")
        XCTAssertFalse(el("switcher.recent.all.meadow").exists, "not the current workspace")
        XCTAssertLessThan(fixSync.frame.minY, kingfish.frame.minY, "most recent first")
        let title = recent.descendants(matching: .any).matching(NSPredicate(format: "label == %@", "Recent Workspaces")).firstMatch
        XCTAssertTrue(title.exists, "the section's title")
        XCTAssertTrue(fixSync.label.contains("studio"), "fix-sync with its machine: \(fixSync.label)")
        XCTAssertTrue(kingfish.label.contains("build-box"), "kingfish with its machine: \(kingfish.label)")
        XCTAssertGreaterThan(Double(debugState("dim")) ?? 0, 0, "the content behind the switcher dimmed")
        shot("switcher-2-recents-one-column")
        // A capsule: its workspace at once, Home not shown on the way.
        kingfish.tap()
        XCTAssertTrue(waitFor(5) { self.tabTitle() == "1" && !self.el("switcher.done").exists }, "kingfish: \(tabTitle())")
        XCTAssertFalse(app.onHome, "not through Home")
        XCTAssertEqual(Double(debugState("dim")) ?? -1, 0, accuracy: 0.001, "no dim once the switcher closed")
        // Back from the workspace opened in place: where the replaced one led (Needs you's list).
        back()
        XCTAssertTrue(el("home.row.Compaction").waitForExistence(timeout: 5), "Needs you's list")
    }

    /// The recent capsules under "Recent Workspaces", each with its machine: one column outside any group; in a
    /// group, the group's column beside it, none when the group has nothing else to show; the content behind the
    /// switcher dimmed a little. A tap on a capsule opens that workspace on the pane it showed last, without Home
    /// in between.
    func test2RecentCapsules() throws {
        throw XCTSkip("Workspace Groups are not offered")
        launch()
        // sensors is not reachable; kingfish (Lab), carousel (Release), then meadow (Release).
        app.showHomeTab("All")
        wait(el("home.row.kingfish"), 15, "kingfish").tap()
        wait(el("pane.tabCapsule"), 10)
        back()
        app.showHomeTab("Groups")
        if el("groups.pick.Release").waitForExistence(timeout: 3) { el("groups.pick.Release").tap() }
        wait(el("home.row.carousel"), 10, "Release's carousel").tap()
        wait(el("pane.tabCapsule"), 10)
        back()
        openMeadow()
        openSwitcher()
        let all = wait(el("switcher.recent.all"), 5, "the recent column")
        let group = wait(el("switcher.recent.group"), 5, "Release's column (meadow is in Release)")
        XCTAssertLessThan(all.frame.maxX, group.frame.minX + 1, "Recent on the left, the group on the right")
        let carousel = wait(el("switcher.recent.all.carousel"), 5, "carousel under Recent")
        XCTAssertTrue(el("switcher.recent.all.kingfish").exists, "kingfish under Recent")
        XCTAssertTrue(el("switcher.recent.group.carousel").exists, "carousel under Release")
        XCTAssertFalse(el("switcher.recent.group.kingfish").exists, "kingfish is not in Release")
        XCTAssertFalse(el("switcher.recent.all.meadow").exists, "not the current workspace")
        XCTAssertLessThan(carousel.frame.minY, el("switcher.recent.all.kingfish").frame.minY, "most recent first")
        let title = all.descendants(matching: .any).matching(NSPredicate(format: "label == %@", "Recent Workspaces")).firstMatch
        XCTAssertTrue(title.exists, "the section's title")
        XCTAssertTrue(carousel.label.contains("build-box"), "carousel with its machine (not studio's carousel): \(carousel.label)")
        XCTAssertTrue(el("switcher.recent.all.kingfish").label.contains("build-box"), "kingfish with its machine")
        XCTAssertGreaterThan(Double(debugState("dim")) ?? 0, 0, "the content behind the switcher dimmed")
        shot("switcher-2-recents-two-columns")
        // A capsule: its workspace at once, Home not shown on the way.
        el("switcher.recent.all.kingfish").tap()
        XCTAssertTrue(waitFor(5) { self.tabTitle() == "1" && !self.el("switcher.done").exists }, "kingfish: \(tabTitle())")
        XCTAssertFalse(app.onHome, "not through Home")
        XCTAssertEqual(Double(debugState("dim")) ?? -1, 0, accuracy: 0.001, "no dim once the switcher closed")
        // kingfish is in Lab, where nothing else was visited: no column for Lab, Recent across the panel with meadow
        // first.
        openSwitcher()
        let recent = wait(el("switcher.recent.all"), 5, "the recent column")
        wait(el("switcher.recent.all.meadow"), 5, "meadow, now the most recent")
        XCTAssertFalse(el("switcher.recent.group").exists, "Lab has nothing to show: no column for it")
        XCTAssertGreaterThan(recent.frame.width, window.width * 0.7, "one column across the panel: \(recent.frame) in \(window)")
        shot("switcher-2-recents-kingfish")
        // Back from the workspace opened in place: where the replaced one led (Needs you's list).
        el("switcher.done").tap()
        back()
        XCTAssertTrue(el("home.row.Compaction").waitForExistence(timeout: 5), "Needs you's list")
    }

    /// From the pane button, drag onto a recent capsule and let go: that workspace. The keyboard goes when the
    /// switcher opens, by the drag or from the menu.
    func test3DragToCapsuleAndKeyboard() {
        launch()
        openMeadow()
        back()
        app.showHomeTab("All")
        wait(el("home.row.kingfish"), 15, "kingfish").tap()
        let field = wait(el("composer.field"), 15, "kingfish's message box")
        field.tap()
        wait(app.keyboards.firstMatch, 10, "the keyboard")
        // The menu's Switch Pane…: the keyboard goes.
        openSwitcher()
        XCTAssertTrue(waitFor(5) { !self.app.keyboards.firstMatch.exists }, "the keyboard put away (menu)")
        let meadow = wait(el("switcher.recent.all.meadow"), 5, "meadow's capsule").frame
        el("switcher.done").tap()
        // A drag from the pane button: the keyboard goes as the switcher comes; letting go on meadow opens it.
        field.tap()
        wait(app.keyboards.firstMatch, 10, "the keyboard again")
        let from = el("pane.map").coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5))
        from.press(forDuration: 0.1, thenDragTo: point(window.midX, window.maxY - 60), withVelocity: .slow, thenHoldForDuration: 0.3)
        XCTAssertTrue(el("switcher.done").waitForExistence(timeout: 3), "let go beside: the switcher stays")
        XCTAssertGreaterThan(Double(debugState("dim")) ?? 0, 0, "opened by the drag: the content behind dimmed")
        XCTAssertTrue(waitFor(5) { !self.app.keyboards.firstMatch.exists }, "the keyboard put away (drag)")
        el("switcher.done").tap()
        from.press(forDuration: 0.1, thenDragTo: point(meadow.midX, meadow.midY), withVelocity: .slow, thenHoldForDuration: 0.4)
        XCTAssertTrue(waitFor(5) { self.tabTitle() == "bench" }, "let go on meadow: meadow (\(tabTitle()))")
        XCTAssertFalse(el("switcher.done").exists, "and the switcher closed")
    }

    /// One press on the pane button, dragged out, back to the button and let go: the switcher came and went with
    /// the finger, the dim with it, and the pane stayed. Then one press out, back and out again onto the other
    /// pane's tile, let go: that pane. Then one press along the top (no target), down onto that tile and resting
    /// there, over to the first pane's tile, let go: a selection tick on each tile, none while resting on one.
    /// On notes (two panes side by side: zsh and Scratch).
    func test4DragBackCloses() throws {
        launch()
        openMeadow()
        let capsule = el("pane.tabCapsule")
        capsule.tap()
        wait(el("tablist.notes"), 5, "notes in the tab list").tap()
        XCTAssertTrue(waitFor(5) { self.tabTitle() == "notes" }, "notes: \(tabTitle())")
        let shown = capsule.label
        let first = shown.hasPrefix("Scratch") ? "Scratch" : "zsh"
        let other = first == "Scratch" ? "zsh" : "Scratch"
        // Where the tiles are: open the switcher once to read them, then close it.
        openSwitcher()
        let tile = wait(el("switcher.tile.\(other)"), 5, "\(other)'s tile").frame
        let firstTile = wait(el("switcher.tile.\(first)"), 5, "\(first)'s tile").frame
        el("switcher.done").tap()
        XCTAssertTrue(waitFor(3) { !self.el("switcher.done").exists }, "closed")
        let button = el("pane.map").frame
        let start = CGPoint(x: button.midX, y: button.midY)
        let out = CGPoint(x: window.midX, y: window.maxY - 120)
        let last = debugState("last")

        // Out, held; back to the button, held; let go.
        var path = TouchPath(down: screen(start), hold: 0.1)
        path.move(to: screen(out), speed: 500, rest: 1.5)
        path.move(to: screen(start), speed: 500, rest: 1.5)
        let touch = try path.start(in: app)
        let pulled = pullState(touch) { pull, dim in pull == "open" && dim > 0.9 }
        let returned = pullState(touch) { pull, _ in pull == "closed" }
        try touch.wait()
        XCTAssertEqual(pulled.pull, "open", "dragged out: the pull is open")
        XCTAssertGreaterThan(pulled.dim, 0.9, "dragged out: the dim in full: \(pulled.dim)")
        XCTAssertEqual(returned.pull, "closed", "back on the button: closed")
        XCTAssertEqual(returned.dim, 0, accuracy: 0.001, "back on the button: the dim gone with the switcher")
        XCTAssertTrue(waitFor(3) { !self.el("switcher.done").exists && self.debugState("pull") == "none" }, "let go there: the switcher closed")
        XCTAssertFalse(el("pane.menu").exists, "a drag, not a tap: no pane menu")
        XCTAssertEqual(capsule.label, shown, "the same pane")
        XCTAssertEqual(debugState("last"), last, "nothing asked for")
        shot("switcher-4-dragged-back")

        // Out, back, out again onto the other pane's tile, let go: that pane.
        var again = TouchPath(down: screen(start), hold: 0.1)
        again.move(to: screen(out), speed: 500, rest: 0.6)
        again.move(to: screen(start), speed: 500, rest: 1.2)
        again.move(to: screen(CGPoint(x: tile.midX, y: tile.midY)), speed: 500, rest: 1.5)
        let touch2 = try again.start(in: app)
        let opened = pullState(touch2) { pull, _ in pull == "open" }
        let between = pullState(touch2) { pull, _ in pull == "closed" }
        let down = pullState(touch2) { pull, _ in pull == "open" }
        try touch2.wait()
        XCTAssertEqual(opened.pull, "open", "dragged out: open")
        XCTAssertEqual(between.pull, "closed", "back on the button in the same press: closed")
        XCTAssertEqual(between.dim, 0, accuracy: 0.001, "no dim then")
        XCTAssertEqual(down.pull, "open", "out again: open again")
        XCTAssertGreaterThan(down.dim, 0, "and the dim with it")
        XCTAssertTrue(waitFor(5) { capsule.label.hasPrefix("\(other), notes") }, "let go on \(other): \(other) (\(capsule.label))")
        XCTAssertFalse(el("switcher.done").exists, "and the switcher closed")

        // Along the top, above the switcher (no target there); down onto the shown pane's tile, resting; over to
        // the first pane's tile, resting; let go: the first pane. One tick per tile arrived on, none at rest.
        let before = ticks()
        var third = TouchPath(down: screen(start), hold: 0.1)
        third.move(to: screen(CGPoint(x: tile.midX, y: start.y)), speed: 500, rest: 0.8)
        third.move(to: screen(CGPoint(x: tile.midX, y: tile.midY)), speed: 500, rest: 2.0)
        third.move(to: screen(CGPoint(x: firstTile.midX, y: firstTile.midY)), speed: 500, rest: 1.5)
        let touch3 = try third.start(in: app)
        // The pull opens along the top, before the finger comes down onto a tile.
        let atTop = pullState(touch3) { pull, _ in pull == "open" }
        let ticksAtTop = ticks()
        let onShown = ticks(touch3, reaching: before + 1)
        // Well inside the rest on the tile (the moves run late, the rests keep their length).
        RunLoop.current.run(until: Date().addingTimeInterval(0.8))
        let atRest = ticks()
        let onOther = ticks(touch3, reaching: before + 2)
        try touch3.wait()
        XCTAssertEqual(atTop.pull, "open", "along the top: the switcher is out")
        XCTAssertEqual(ticksAtTop, before, "above the switcher: no target, no tick")
        XCTAssertEqual(onShown, before + 1, "onto \(other)'s tile: one tick")
        XCTAssertEqual(atRest, onShown, "resting on it: none more")
        XCTAssertEqual(onOther, before + 2, "over to \(first)'s tile: one more")
        XCTAssertTrue(waitFor(5) { capsule.label.hasPrefix("\(first), notes") }, "let go on \(first): \(first) (\(capsule.label))")
        XCTAssertEqual(ticks(), before + 2, "letting go adds none")
    }
}
