import UIKit
import XCTest

// The Groups tab on the debug build's made-up fleet (YAHUI_UITEST_DEMO, DemoClient: "Release" kept on studio
// with a member on a machine not in the list, "Lab" kept on the offline pi-lab): the tab after Machines with
// Settings detached after it, all in the bar (no More); the column of groups over the Groups button on the
// first tap and on a tap when shown, a tap beside it; picking a group shows its members with their machine as
// line 2; the list's search field filters them (YAHUI_SHOTS: groups-*.png).

final class GroupsTabUITests: XCTestCase {
    let env = ProcessInfo.processInfo.environment
    var app: XCUIApplication!

    override func setUpWithError() throws {
        try XCTSkipIf(UIDevice.current.userInterfaceIdiom == .pad, "iPhone only: the iPad shows groups in its sidebar")
        continueAfterFailure = false
        app = XCUIApplication()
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

    func gone(_ e: XCUIElement, _ t: TimeInterval = 5, _ what: String) {
        XCTAssertTrue(e.waitForNonExistence(timeout: t), "still there: \(what)")
    }

    func text(_ s: String) -> XCUIElement { app.staticTexts.matching(NSPredicate(format: "label ==[c] %@", s)).firstMatch }

    func test1PickAGroup() {
        // Every tab in the bar itself: a sixth destination would put Settings under More.
        let groups = wait(app.homeTabButton("Groups"), 15, "the Groups tab")
        let machines = app.tabBars.buttons["Machines"], settings = app.tabBars.buttons["Settings"]
        XCTAssertTrue(machines.exists, "the Machines tab in the bar")
        XCTAssertTrue(settings.exists, "the Settings tab in the bar, not under More")
        XCTAssertFalse(app.tabBars.buttons["More"].exists, "no More tab")
        XCTAssertFalse(app.tabBars.buttons["Search"].exists, "no search tab: each list has its field")
        XCTAssertLessThan(machines.frame.midX, groups.frame.midX, "after Machines")
        XCTAssertLessThan(groups.frame.maxX, settings.frame.minX, "Settings after Groups, at the trailing end")

        // First tap: the tab and its column, one capsule per group in the projection's order, the first shown.
        groups.tap()
        let picker = wait(el("groups.picker"), 5, "the column of groups")
        XCTAssertEqual(picker.frame.midX, groups.frame.midX, accuracy: 4, "the column stands over the Groups button")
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

        // The list's search field (pulled down): only the members that match.
        let field = app.homeSearchField()
        XCTAssertTrue(field.waitForExistence(timeout: 5), "the Groups list's search field")
        field.tap()
        field.typeText("caro")
        wait(el("home.row.carousel"), 5, "the member that matches")
        XCTAssertTrue(el("home.row.yahui").waitForNonExistence(timeout: 5) && !el("home.row.meadow").exists, "only what matches")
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
}
