import UIKit
import XCTest

// The Groups tab on the debug build's made-up fleet (YAHUI_UITEST_DEMO, DemoClient: "Release" kept on studio
// with a member on a machine not in the list, "Lab" kept on the offline pi-lab): the tab after Needs you with
// Settings detached after it, all in the bar (no More); the column of groups over the Groups button on the
// first tap and on a tap when shown (moved in no further than keeps it inside the tab bar's edges), a tap beside
// it; picking a group shows its members with their machine as line 2; the search field lists hits from everything instead. On the
// iPad the same column over the sidebar's Groups item, inside its bar's edges, in landscape and portrait
// (YAHUI_SHOTS: groups-*.png). Skipped while Workspace Groups are not offered (no Groups tab, no group chip).

final class GroupsTabUITests: XCTestCase {
    let env = ProcessInfo.processInfo.environment
    var app: XCUIApplication!
    var pad: Bool { UIDevice.current.userInterfaceIdiom == .pad }

    override func setUpWithError() throws {
        continueAfterFailure = false
        if pad { XCUIDevice.shared.orientation = .landscapeLeft }
        app = XCUIApplication()
        app.launchArguments = ["-YahuiReset", "-appearanceTheme", "light"]
        app.launchEnvironment["YAHUI_UITEST_DEMO"] = "1"
        app.launch()
    }

    override func tearDown() {
        if pad { XCUIDevice.shared.orientation = .landscapeLeft }
        super.tearDown()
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

    func gone(_ e: XCUIElement, _ t: TimeInterval = 5, _ what: String) {
        XCTAssertTrue(e.waitForNonExistence(timeout: t), "still there: \(what)")
    }

    func text(_ s: String) -> XCUIElement { app.staticTexts.matching(NSPredicate(format: "label ==[c] %@", s)).firstMatch }

    func waitFor(_ t: TimeInterval = 10, _ cond: () -> Bool) -> Bool {
        let end = Date().addingTimeInterval(t)
        while Date() < end { if cond() { return true }; RunLoop.current.run(until: Date().addingTimeInterval(0.25)) }
        return cond()
    }

    /// The column's capsules, together.
    var capsules: CGRect {
        app.descendants(matching: .any).matching(NSPredicate(format: "identifier BEGINSWITH 'groups.pick.'"))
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

    func test1PickAGroup() throws {
        throw XCTSkip("Workspace Groups are not offered")
        try XCTSkipIf(pad, "iPhone: the iPad's column is test2")
        // Every tab in the bar itself: a sixth destination would put one under More.
        let groups = wait(app.homeTabButton("Groups"), 15, "the Groups tab")
        let needs = app.tabBars.buttons["Needs you"]
        XCTAssertTrue(needs.exists, "the Needs you tab in the bar")
        XCTAssertFalse(app.tabBars.buttons["More"].exists, "no More tab")
        XCTAssertFalse(app.tabBars.buttons["Search"].exists, "no search tab: each list has its field")
        XCTAssertLessThan(needs.frame.midX, groups.frame.midX, "after Needs you, last")

        // First tap: the tab and its column, one capsule per group in the projection's order, the first shown.
        groups.tap()
        wait(el("groups.picker"), 5, "the column of groups")
        XCTAssertTrue(waitFor(3) { self.standsOver(groups) }, "over the Groups button, inside the bar's edges: \(placement(groups))")
        let release = wait(el("groups.pick.Release")), lab = wait(el("groups.pick.Lab"))
        XCTAssertLessThan(release.frame.midY, lab.frame.midY, "the projection's order, top down")
        XCTAssertEqual(release.value as? String, "current")
        XCTAssertLessThan(lab.frame.maxY, groups.frame.minY, "above the tab bar")
        XCTAssertTrue(lab.label.contains("Offline") && !release.label.contains("Offline"), "Lab's store is offline: marked")
        shot("groups-1-column")

        // Picking: the column goes, the group's members show under its name.
        lab.tap()
        gone(el("groups.picker"), 5, "the column after a pick")
        wait(text("Lab"), 5, "the group's name over its list")
        wait(el("home.row.sensors"), 5, "pi-lab's member")
        XCTAssertTrue(el("home.row.kingfish").exists, "build-box's member")
        XCTAssertTrue(el("home.row.sensors").label.contains("pi-lab") && el("home.row.kingfish").label.contains("build-box"),
                      "each member's machine as line 2")

        // A tap on the shown tab: the column again, Lab highlighted; a tap beside it takes it down.
        groups.tap()
        wait(el("groups.picker"), 5, "the column on a tap when shown")
        XCTAssertEqual(el("groups.pick.Lab").value as? String, "current")
        app.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.25)).tap()
        gone(el("groups.picker"), 5, "the column after a tap beside it")
        XCTAssertTrue(el("home.row.sensors").exists, "Lab still shown")

        // Release: members on two machines, one not reachable.
        groups.tap()
        wait(el("groups.pick.Release")).tap()
        wait(el("home.row.yahui"), 5, "studio's member")
        XCTAssertTrue(el("home.row.carousel").exists && el("home.row.meadow").exists)
        XCTAssertTrue(text("1 workspace not reachable").exists, "the member on a machine not in the list")
        shot("groups-2-release")

        // The search field (pulled down): the hits from everything in place of the members.
        let field = app.homeSearchField()
        XCTAssertTrue(field.waitForExistence(timeout: 5), "the Groups list's search field")
        field.tap()
        field.typeText("caro")
        wait(el("home.hit.studio/carousel"), 5, "the workspace that matches")
        XCTAssertTrue(el("home.row.yahui").waitForNonExistence(timeout: 5) && !el("home.row.meadow").exists, "the hits in place of the list")
        shot("groups-3-search")

        // The tab and the group chosen come back with the app.
        app.terminate()
        app.launchArguments = ["-appearanceTheme", "light"]   // no reset
        app.launch()
        wait(el("home.row.yahui"), 15, "Release's list again after a relaunch")
        XCTAssertFalse(el("groups.picker").exists, "no column at launch")

        // A member opens its panes.
        el("home.row.carousel").tap()
        XCTAssertTrue(app.homeTabButton("Groups").waitForNonExistence(timeout: 10), "the pane screen, no tab bar")
    }

    /// The iPad: the sidebar's filter chips under its search field: All, Recent, Needs you, then one per group
    /// in the projection's order (Lab's store offline: marked); a group's chip lists its members, the shown chip
    /// selected; in landscape and in portrait.
    func test2PadChips() throws {
        throw XCTSkip("Workspace Groups are not offered")
        try XCTSkipIf(!pad, "iPad only")
        let all = el("sidebar.tab.all")
        if !all.waitForExistence(timeout: 20), app.buttons["Show Sidebar"].exists { app.buttons["Show Sidebar"].tap() }
        wait(all, 10, "the sidebar's chips")
        let chips = ["sidebar.tab.all", "sidebar.tab.recent", "sidebar.tab.needsYou",
                     "sidebar.tab.group.Release", "sidebar.tab.group.Lab"].map { el($0) }
        XCTAssertTrue(chips.allSatisfy { $0.exists }, "every chip: \(chips.map { $0.exists })")
        XCTAssertTrue(zip(chips, chips.dropFirst()).allSatisfy { $0.frame.midX < $1.frame.midX }, "the Mac filter bar's order")
        XCTAssertTrue(all.isSelected, "All shown at the first launch")
        XCTAssertGreaterThanOrEqual(all.frame.height, 44, "a finger's target: \(all.frame)")
        XCTAssertLessThan(el("sidebar.tab.all").frame.minY, el("home.section.studio").frame.minY, "the chips above the list")
        XCTAssertFalse(el("sidebar.tab.groups").exists, "no tab bar: the chips are the lists")
        shot("groups-4-pad-chips")

        let lab = chips[4]
        lab.tap()
        wait(el("home.row.sensors"), 5, "Lab's members")
        XCTAssertTrue(lab.isSelected && !all.isSelected, "Lab's chip selected")
        chips[3].tap()
        wait(el("home.row.carousel"), 5, "Release's members")
        XCTAssertTrue(text("1 workspace not reachable").exists, "the member on a machine not in the list")

        XCUIDevice.shared.orientation = .portrait
        sleep(2)
        if !(chips[3].exists && chips[3].isHittable), app.buttons["Show Sidebar"].exists { app.buttons["Show Sidebar"].tap() }
        wait(chips[3], 5, "the chips in portrait")
        XCTAssertTrue(chips[3].isSelected, "Release still shown")
        shot("groups-5-pad-chips-portrait")
        XCUIDevice.shared.orientation = .landscapeLeft
    }
}
