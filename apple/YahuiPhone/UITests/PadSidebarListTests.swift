import UIKit
import XCTest

// The iPad sidebar card's list on the debug build's made-up fleet (YAHUI_UITEST_DEMO, DemoClient: no hub). The list's
// room is under the search field and the chips and above the foot: no row is drawn in the field's or the chips' room, a
// list whose rows all fit does not move (the system's rubber band only, before and after the field had the keyboard,
// upright and turned), and a longer list ends with its last row at the bottom of its room. Pictures (YAHUI_SHOTS:
// sidebar-list-*.png): a long list scrolled half a row, its top edge.

final class PadSidebarListTests: XCTestCase {
    let env = ProcessInfo.processInfo.environment
    var app: XCUIApplication!

    override func setUpWithError() throws {
        try XCTSkipIf(UIDevice.current.userInterfaceIdiom != .pad, "iPad only")
        continueAfterFailure = false
        app = XCUIApplication()
        XCUIDevice.shared.orientation = .landscapeLeft
    }

    override func tearDown() {
        XCUIDevice.shared.orientation = .landscapeLeft
        super.tearDown()
    }

    func launch(long: Bool = false, extra: [String] = []) {
        app.launchArguments = ["-YahuiReset", "-appearanceTheme", "light"] + extra
        app.launchEnvironment["YAHUI_UITEST_DEMO"] = "1"
        // build-box with a second Herdr, and two more workspaces under studio's Home: more rows.
        if long {
            app.launchEnvironment["YAHUI_UITEST_DEMO_LONG"] = "1"
            app.launchEnvironment["YAHUI_UITEST_DEMO_HOMES"] = "1"
        }
        app.launch()
        showSidebar()
    }

    func showSidebar() {
        let all = el("sidebar.tab.all")
        if !all.waitForExistence(timeout: 20), app.buttons["Show Sidebar"].exists { app.buttons["Show Sidebar"].tap() }
        wait(all, 10, "the sidebar's chips")
    }

    func shot(_ name: String) {
        guard let dir = env["YAHUI_SHOTS"] else { return }
        try? XCUIScreen.main.screenshot().pngRepresentation.write(to: URL(fileURLWithPath: dir).appendingPathComponent(name + ".png"))
    }

    func el(_ id: String) -> XCUIElement { app.descendants(matching: .any).matching(identifier: id).firstMatch }

    @discardableResult
    func wait(_ e: XCUIElement, _ t: TimeInterval = 15, _ what: String = "", file: StaticString = #filePath, line: UInt = #line) -> XCUIElement {
        XCTAssertTrue(e.waitForExistence(timeout: t), "missing \(what.isEmpty ? e.description : what)", file: file, line: line)
        return e
    }

    func waitFor(_ t: TimeInterval = 10, _ cond: () -> Bool) -> Bool {
        let end = Date().addingTimeInterval(t)
        while Date() < end { if cond() { return true }; RunLoop.current.run(until: Date().addingTimeInterval(0.25)) }
        return cond()
    }

    var card: XCUIElement { el("sidebar.beside") }
    /// The card's list (the chips row scrolls too, but it is no collection view).
    var list: XCUIElement { card.collectionViews.firstMatch }

    /// The field's frame and the chips row's (from its chips' frames).
    func topBlock() -> (field: CGRect, chipsBottom: CGFloat) {
        let a: XCUIApplication = app
        return MainActor.assumeIsolated {
            var field = CGRect.null, bottom: CGFloat = 0
            guard let root = try? a.snapshot() else { return (field, bottom) }
            var queue = [root]
            while !queue.isEmpty {
                let s = queue.removeFirst()
                if s.identifier == "sidebar.search" { field = s.frame }
                if s.identifier.hasPrefix("sidebar.tab.") { bottom = max(bottom, s.frame.maxY) }
                queue += s.children
            }
            return (field, bottom)
        }
    }

    /// The rows the list has loaded, from one snapshot: identifier and frame.
    func rows() -> [(id: String, frame: CGRect)] {
        let a: XCUIApplication = app
        return MainActor.assumeIsolated {
            guard let root = try? a.snapshot() else { return [] }
            var out: [(String, CGRect)] = []
            var queue = [root]
            while !queue.isEmpty {
                let s = queue.removeFirst()
                if s.identifier.hasPrefix("home.row.") { out.append((s.identifier, s.frame)) }
                queue += s.children
            }
            return out
        }
    }

    /// Hard swipes up on the list, then the list at rest.
    func flingUp(_ n: Int) {
        for _ in 0..<n { list.swipeUp(velocity: .fast) }
        sleep(2)
    }

    /// The short list's first row where it was after hard swipes up; `tag` names the case.
    func staysPut(_ first: XCUIElement, _ tag: String) {
        XCTAssertTrue(waitFor(5) { first.isHittable }, "\(tag): the first row in view")
        let before = first.frame
        flingUp(4)
        shot("sidebar-list-short-\(tag)")
        let after = first.exists ? first.frame : .null
        XCTAssertTrue(!after.isNull && abs(after.minY - before.minY) <= 1,
                      "\(tag): a list whose rows all fit does not move: \(before) -> \(after), list \(list.frame)")
    }

    /// A short list (Recent with three workspaces in two machines' sections): hard swipes up leave its first row where
    /// it was, before and after the search field had the keyboard, upright and turned.
    func testAShortListDoesNotMove() throws {
        launch()
        for name in ["meadow", "kingfish", "sensors"] {
            let row = el("home.row.\(name)")
            if row.waitForExistence(timeout: 10) { row.tap() }
        }
        wait(el("sidebar.tab.recent"), 5, "Recent's chip").tap()
        let first = wait(el("home.row.meadow"), 10, "meadow under Recent")
        wait(el("home.row.kingfish"), 5, "kingfish under Recent")
        staysPut(first, "landscape")
        // The field had the keyboard (the software one, or the hardware one as the Simulator has it), then gave it up.
        let field = wait(el("sidebar.search"), 5, "the search field")
        field.tap()
        sleep(1)
        if app.keyboardShown { XCTAssertTrue(app.putKeyboardAway(), "the keyboard down") }
        // Esc (⌘.) in an empty field: out of it.
        app.typeKey(".", modifierFlags: .command)
        sleep(1)
        staysPut(first, "landscape-after-keyboard")
        XCUIDevice.shared.orientation = .portrait
        sleep(2)
        showSidebar()
        staysPut(first, "portrait")
    }

    /// A long list (All with a second Herdr on build-box and the groups open, at the largest text size short of the
    /// accessibility sizes, so its rows are taller than the room above the one-row foot): the list's room begins under the chips;
    /// scrolled to its end its last row's bottom is at the list's bottom and no row in view lies in the field's or the
    /// chips' room. Pictures at its end, and half a row back from it.
    func testBLongListEndsAtItsLastRow() throws {
        launch(long: true, extra: ["-UIPreferredContentSizeCategoryName", "UICTContentSizeCategoryXXXL"])
        wait(el("home.row.yahui"), 10, "All's yahui").tap()
        wait(el("home.row.tab-bar"), 5, "yahui's workspaces")
        let home = el("home.row.Home")
        if home.exists, home.isHittable, (home.value as? String) == "collapsed" { home.tap() }
        sleep(1)
        let start = rows()
        guard let top = start.min(by: { $0.frame.minY < $1.frame.minY }) else { return XCTFail("no rows") }
        // The row at the list's top at rest: after the fling it has left the view or stands higher.
        let first = el(top.id)
        let restTop = top.frame.minY
        let rowHeight = top.frame.height
        let block = topBlock()
        let room = list.frame
        print("SIDEBARLIST list=\(room) field=\(block.field) chipsBottom=\(block.chipsBottom) rows=\(rows().map { "\($0.id) \($0.frame.minY)-\($0.frame.maxY)" })")
        XCTAssertGreaterThanOrEqual(room.minY, block.chipsBottom - 1, "the list's room begins under the chips: list \(room), chips end \(block.chipsBottom)")
        XCTAssertGreaterThanOrEqual(room.minY, block.field.maxY, "the list's room begins under the field: list \(room), field \(block.field)")
        flingUp(6)
        let end = rows()
        print("SIDEBARLIST end list=\(list.frame) rows=\(end.map { "\($0.id) \($0.frame.minY)-\($0.frame.maxY)" })")
        guard let last = end.max(by: { $0.frame.maxY < $1.frame.maxY }) else { return XCTFail("no rows at the end") }
        XCTAssertTrue(!first.exists || !first.isHittable || first.frame.minY < restTop - 20,
                      "a list longer than its room moves: \(top.id) at \(restTop) at rest")
        XCTAssertEqual(last.frame.maxY, list.frame.maxY, accuracy: 12,
                       "the last row \(last.id) ends at the list's bottom: row \(last.frame), list \(list.frame)")
        for r in end where el(r.id).isHittable {
            XCTAssertFalse(r.frame.midY < block.chipsBottom, "\(r.id) in view in the field's or the chips' room: \(r.frame), chips end \(block.chipsBottom)")
        }
        shot("sidebar-list-end")
        // Half a row back down, held and let go without momentum: the top edge with a row cut by it.
        let from = list.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5))
        from.press(forDuration: 0.1, thenDragTo: from.withOffset(CGVector(dx: 0, dy: rowHeight / 2)), withVelocity: .slow,
                   thenHoldForDuration: 0.6)
        sleep(1)
        shot("sidebar-list-half-row")
    }

    /// The chips' identifiers on screen, from one snapshot.
    func chipIds() -> Set<String> {
        let a: XCUIApplication = app
        return MainActor.assumeIsolated {
            guard let root = try? a.snapshot() else { return [] }
            var ids = Set<String>()
            var queue = [root]
            while !queue.isEmpty {
                let s = queue.removeFirst()
                if s.identifier.hasPrefix("sidebar.tab.") { ids.insert(s.identifier) }
                queue += s.children
            }
            return ids
        }
    }

    /// The chips are exactly All, Recent and Needs you, in that order (no Projects, Machines or group chip: Workspace
    /// Groups are not offered); each lists its own: All every machine's sections, Recent "No workspaces" until a
    /// workspace is shown and then that workspace, Needs you the agents in their groups. A row's long-press menu has no
    /// Workspace Group item.
    func testCTheChipsAndWhatTheyList() throws {
        launch()
        let all = el("sidebar.tab.all"), recent = wait(el("sidebar.tab.recent"), 5, "Recent's chip")
        let needs = wait(el("sidebar.tab.needsYou"), 5, "Needs you's chip")
        XCTAssertEqual(chipIds(), ["sidebar.tab.all", "sidebar.tab.recent", "sidebar.tab.needsYou"], "exactly three chips")
        for gone in ["sidebar.tab.projects", "sidebar.tab.machines", "sidebar.tab.groups"] {
            XCTAssertFalse(el(gone).exists, "no \(gone)")
        }
        XCTAssertTrue(all.frame.midX < recent.frame.midX && recent.frame.midX < needs.frame.midX, "All, Recent, Needs you")
        XCTAssertTrue(all.isSelected, "All at the first launch")

        // All: every machine's section with its workspaces, no agents.
        wait(el("home.section.studio"), 10, "studio's section")
        XCTAssertTrue(el("home.section.build-box").exists, "build-box's section")
        wait(el("home.row.meadow"), 5, "studio's meadow")
        XCTAssertTrue(el("home.row.kingfish").exists, "build-box's kingfish")
        XCTAssertFalse(el("needs.group.active").exists, "no agent groups in All")
        shot("sidebar-chips-all")

        // Recent: nothing shown yet on this device.
        recent.tap()
        XCTAssertTrue(waitFor(5) { recent.isSelected && !all.isSelected }, "Recent's chip selected")
        wait(app.staticTexts["No workspaces"], 5, "an empty Recent")
        XCTAssertFalse(el("home.row.meadow").exists, "no workspace listed")
        shot("sidebar-chips-recent-empty")

        // Needs you: the agents in their groups.
        needs.tap()
        XCTAssertTrue(waitFor(5) { needs.isSelected && !recent.isSelected }, "Needs you's chip selected")
        wait(el("needs.group.active"), 5, "Active's header")
        wait(el("home.row.Tab bar"), 5, "the waiting yahui agent")
        XCTAssertFalse(el("home.section.studio").exists, "no machine sections in Needs you")
        shot("sidebar-chips-needs-you")

        // meadow shown in the window: Recent lists it, alone.
        all.tap()
        wait(el("home.row.meadow"), 5, "meadow in All").tap()
        XCTAssertTrue(waitFor(10) { self.el("tab.capsule.m-studio-w4-t0").exists }, "the window shows meadow")
        recent.tap()
        wait(el("home.row.meadow"), 5, "meadow under Recent")
        XCTAssertFalse(el("home.row.kingfish").exists || app.staticTexts["No workspaces"].exists, "only meadow")
        shot("sidebar-chips-recent")

        // meadow's long-press menu: its own items, no Workspace Group item.
        let label = { (prefix: String) in
            self.app.descendants(matching: .any).matching(NSPredicate(format: "label BEGINSWITH %@", prefix)).firstMatch
        }
        el("home.row.meadow").press(forDuration: 1.2)
        wait(label("Rename"), 5, "meadow's menu")
        for item in ["Add to Workspace Group", "New Workspace Group", "Remove from"] {
            XCTAssertFalse(label(item).exists, "no \(item) in meadow's menu")
        }
        shot("sidebar-chips-row-menu")
    }
}
