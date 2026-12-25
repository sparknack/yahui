import UIKit
import XCTest

// The window's tab row where the system keeps its bar on the window's side beside the row (a foldable iPhone's inner
// screen, open and held wide): New Tab and Show Inspector stand in that bar's room, New Tab over Show Inspector,
// down from its top, and the row is the sidebar's button and the tab capsule. Each does there what it does in the
// row. The bar's room comes from the debug bridge's geometry (YAHUI_CTL). On the debug build's made-up fleet
// (YAHUI_UITEST_DEMO). Skipped without the control directory, in a narrow window, and where the system has no bar
// on a side.

final class SideBarWindowTests: XCTestCase {
    let env = ProcessInfo.processInfo.environment
    var app: XCUIApplication!

    override func setUpWithError() throws {
        continueAfterFailure = false
        app = XCUIApplication()
    }

    func el(_ id: String) -> XCUIElement { app.descendants(matching: .any).matching(identifier: id).firstMatch }
    func button(_ label: String) -> XCUIElement { app.buttons.matching(NSPredicate(format: "label == %@", label)).firstMatch }

    func waitFor(_ t: TimeInterval = 15, _ cond: () -> Bool) -> Bool {
        let end = Date().addingTimeInterval(t)
        while Date() < end { if cond() { return true }; RunLoop.current.run(until: Date().addingTimeInterval(0.2)) }
        return cond()
    }

    func shot(_ name: String) {
        guard let dir = env["YAHUI_SHOTS"] else { return }
        try? XCUIScreen.main.screenshot().pngRepresentation.write(to: URL(fileURLWithPath: dir).appendingPathComponent(name + ".png"))
    }

    /// The system's bar on a side as the app read it, in the window's coordinates; nil where there is none.
    func sideBar(_ dir: String) -> CGRect? {
        let out = dir + "/geometry.out"
        try? FileManager.default.removeItem(atPath: out)
        FileManager.default.createFile(atPath: dir + "/geometry", contents: Data())
        guard waitFor(10, { FileManager.default.fileExists(atPath: out) }),
              let data = FileManager.default.contents(atPath: out),
              let json = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              let duo = json["duo"] as? [String: Any], let bar = duo["side_bar"] as? [String: Any],
              let f = bar["frame"] as? [Double], f.count == 4 else { return nil }
        return CGRect(x: f[0], y: f[1], width: f[2], height: f[3])
    }

    func test1TheRowsEndButtonsStandInTheBarOnTheSide() throws {
        guard let dir = env["YAHUI_CTL"] else { throw XCTSkip("no control directory (YAHUI_CTL)") }
        app.launchArguments = ["-YahuiReset", "-appearanceTheme", "light"]
        app.launchEnvironment["YAHUI_UITEST_DEMO"] = "1"
        app.launchEnvironment["YAHUI_CTL"] = dir
        app.launch()
        let row = el("home.row.meadow")
        XCTAssertTrue(row.waitForExistence(timeout: 20), "the demo workspace")
        try XCTSkipUnless(button("Hide Sidebar").exists || button("Show Sidebar").exists, "a narrow window: the iPhone's screens")
        guard let bar = sideBar(dir) else { throw XCTSkip("the system has no bar on a side of this window") }
        row.tap()
        let newTab = button("New Tab"), inspector = button("Show Inspector")
        XCTAssertTrue(newTab.waitForExistence(timeout: 15) && inspector.waitForExistence(timeout: 5), "New Tab and Show Inspector")
        shot("sidebar-window-1")
        let capsule = app.descendants(matching: .any).matching(NSPredicate(format: "identifier BEGINSWITH 'tab.capsule.'"))
        let tabs = capsule.allElementsBoundByIndex.map { $0.frame }
        XCTAssertFalse(tabs.isEmpty, "the workspace's tabs")
        for (name, f) in [("New Tab", newTab.frame), ("Show Inspector", inspector.frame)] {
            XCTAssertGreaterThanOrEqual(f.minX, bar.minX - 1, "\(name) in the bar's room: \(f), \(bar)")
            XCTAssertLessThanOrEqual(f.maxX, bar.maxX + 1, "\(name) in the bar's room: \(f), \(bar)")
            XCTAssertGreaterThanOrEqual(f.minY, bar.minY, "\(name) in the bar's room: \(f), \(bar)")
            XCTAssertLessThanOrEqual(f.maxY, bar.maxY, "\(name) in the bar's room: \(f), \(bar)")
            XCTAssertGreaterThanOrEqual(f.minX, tabs.map(\.maxX).max() ?? 0, "\(name) beside the tabs' row, not in it: \(f)")
        }
        XCTAssertEqual(newTab.frame.midX, inspector.frame.midX, accuracy: 0.5, "one column")
        XCTAssertGreaterThanOrEqual(inspector.frame.minY, newTab.frame.maxY, "New Tab over Show Inspector")
        XCTAssertLessThanOrEqual(newTab.frame.minY - bar.minY, 8, "from the bar's top: \(newTab.frame), \(bar)")

        // Show Inspector: the inspector comes in, and its own strip has Hide Inspector; New Tab stays in the bar.
        inspector.tap()
        let hide = button("Hide Inspector")
        XCTAssertTrue(hide.waitForExistence(timeout: 5), "the inspector, with its Hide Inspector")
        XCTAssertGreaterThanOrEqual(newTab.frame.minX, bar.minX - 1, "New Tab still in the bar: \(newTab.frame)")
        shot("sidebar-window-2-inspector")
        hide.tap()
        XCTAssertTrue(waitFor(5) { inspector.exists && inspector.frame.minX >= bar.minX - 1 }, "Show Inspector back in the bar")

        // New Tab: one more tab in the row.
        let before = capsule.count
        newTab.tap()
        XCTAssertTrue(waitFor(10) { capsule.count == before + 1 }, "a new tab: \(capsule.count) of \(before + 1)")
    }

    /// The sidebar card on an iPhone wide enough for the window's layout: the search field is the first thing in the
    /// card, no empty row over it, and what is typed in it searches.
    func test2TheSidebarsSearchFieldIsAtTheCardsTop() throws {
        try XCTSkipIf(UIDevice.current.userInterfaceIdiom != .phone, "iPhone only: the iPad's sidebar has the field in its bar")
        app.launchArguments = ["-YahuiReset", "-appearanceTheme", "light"]
        app.launchEnvironment["YAHUI_UITEST_DEMO"] = "1"
        app.launch()
        XCTAssertTrue(el("home.row.meadow").waitForExistence(timeout: 20), "the demo workspace")
        let card = app.descendants(matching: .any).matching(NSPredicate(format: "identifier == 'sidebar.over' OR identifier == 'sidebar.beside'")).firstMatch
        try XCTSkipUnless(card.exists, "a narrow window: the iPhone's screens")
        let field = el("sidebar.search")
        XCTAssertTrue(field.waitForExistence(timeout: 5), "the sidebar's search field")
        XCTAssertLessThanOrEqual(field.frame.minY - card.frame.minY, 40, "at the card's top: \(field.frame) in \(card.frame)")
        XCTAssertGreaterThanOrEqual(field.frame.minY, card.frame.minY, "inside the card")
        field.tap()
        field.typeText("sync")
        let hit = app.descendants(matching: .any).matching(NSPredicate(format: "identifier BEGINSWITH 'home.hit.'")).firstMatch
        XCTAssertTrue(hit.waitForExistence(timeout: 10), "a hit for what was typed")
        shot("sidebar-window-3-search")
    }
}
