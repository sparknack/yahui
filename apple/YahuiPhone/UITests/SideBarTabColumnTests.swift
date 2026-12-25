import UIKit
import XCTest

// The columns that grow from a tab's item (Needs you: the two lists; Groups: the groups) on an iPhone whose tab bar
// stands upright on a side of the screen: each stands in the content, beside its item and at its height, grows from
// the bar's side, and leaves the bar free, so another tab is one tap away while a column is open. A tap beside a
// column closes it. On the debug build's made-up fleet (YAHUI_UITEST_DEMO). Skipped where the tab bar lies along
// the bottom.

final class SideBarTabColumnTests: XCTestCase {
    let env = ProcessInfo.processInfo.environment
    var app: XCUIApplication!
    /// The column of Home's tabs.
    var bar = CGRect.zero

    override func setUpWithError() throws {
        try XCTSkipIf(UIDevice.current.userInterfaceIdiom == .pad, "iPhone only")
        continueAfterFailure = false
        app = XCUIApplication()
        app.launchArguments = ["-YahuiReset", "-appearanceTheme", "light"]
        app.launchEnvironment["YAHUI_UITEST_DEMO"] = "1"
        app.launch()
        let all = app.homeTabButton("All"), machines = app.homeTabButton("Machines")
        try XCTSkipUnless(all.waitForExistence(timeout: 15) && machines.waitForExistence(timeout: 5), "the window is wide: no tab bar")
        try XCTSkipUnless(abs(all.frame.midX - machines.frame.midX) < 1 && machines.frame.minY > all.frame.midY,
                          "the tab bar lies along the bottom: no bar on a side (\(all.frame), \(machines.frame))")
        bar = all.frame.union(app.homeTabButton("Groups").frame)
    }

    func shot(_ name: String) {
        guard let dir = env["YAHUI_SHOTS"] else { return }
        try? XCUIScreen.main.screenshot().pngRepresentation.write(to: URL(fileURLWithPath: dir).appendingPathComponent(name + ".png"))
    }

    func el(_ id: String) -> XCUIElement { app.descendants(matching: .any).matching(identifier: id).firstMatch }

    /// The open column of `name` (`needs`, `groups`) stands beside the item of `tab`.
    func checkColumn(_ name: String, tab: String) {
        let column = el("\(name).picker")
        XCTAssertTrue(column.waitForExistence(timeout: 5), "missing the column of \(tab)")
        let c = column.frame, item = app.homeTabButton(tab).frame
        XCTAssertLessThanOrEqual(c.maxX, bar.minX, "in the content, not on the bar: \(c), the tabs \(bar)")
        XCTAssertLessThanOrEqual(bar.minX - c.maxX, 32, "next to the bar: \(c), the tabs \(bar)")
        XCTAssertLessThanOrEqual(c.minY, item.midY, "at its item's height: \(c), \(item)")
        XCTAssertGreaterThanOrEqual(c.maxY, item.midY, "at its item's height: \(c), \(item)")
        XCTAssertGreaterThanOrEqual(c.minY, 0, "on screen: \(c)")
        XCTAssertLessThanOrEqual(c.maxY, app.windows.firstMatch.frame.maxY, "on screen: \(c)")
        // The layer that takes a tap beside the column ends where the bar starts.
        XCTAssertLessThanOrEqual(el("\(name).outside").frame.maxX, bar.minX, "the bar stays free: \(el("\(name).outside").frame)")
    }

    func test1TheColumnsStandBesideTheirItems() {
        app.homeTabButton("Needs you").tap()
        checkColumn("needs", tab: "Needs you")
        shot("sidebar-column-1-needs")
        // Another tab, one tap away.
        app.homeTabButton("All").tap()
        XCTAssertTrue(el("needs.picker").waitForNonExistence(timeout: 5), "the column goes with its tab")
        XCTAssertTrue(app.navigationBars["All"].waitForExistence(timeout: 5), "All is shown")

        app.homeTabButton("Groups").tap()
        checkColumn("groups", tab: "Groups")
        shot("sidebar-column-2-groups")
        // A tap beside it, in the content.
        app.coordinate(withNormalizedOffset: CGVector(dx: 0.3, dy: 0.3)).tap()
        XCTAssertTrue(el("groups.picker").waitForNonExistence(timeout: 5), "a tap beside the column closes it")

        // The second list of Needs you, picked from the column.
        app.homeTabButton("Needs you").tap()
        let recent = el("needs.pick.recent")
        XCTAssertTrue(recent.waitForExistence(timeout: 5), "missing Recent in the column")
        recent.tap()
        XCTAssertTrue(app.navigationBars["Recent"].waitForExistence(timeout: 5), "Recent is shown")
        XCTAssertTrue(el("needs.picker").waitForNonExistence(timeout: 5), "the column closed with the pick")
    }
}
