import UIKit
import XCTest

// iPhone: a Home list whose rows all fit does not move under hard swipes up (the system's rubber band only, back to its
// rest), on the debug build's made-up fleet (YAHUI_UITEST_DEMO, DemoClient: no hub). Picture (YAHUI_SHOTS):
// phone-list-short-recent.png after the swipes.

final class PhoneListEndTests: XCTestCase {
    let env = ProcessInfo.processInfo.environment
    var app: XCUIApplication!

    override func setUpWithError() throws {
        try XCTSkipIf(UIDevice.current.userInterfaceIdiom == .pad, "iPhone only")
        continueAfterFailure = false
        app = XCUIApplication()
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

    /// Recent with two workspaces (kingfish and meadow opened and left): hard swipes up leave its first row where it was.
    func testAShortListDoesNotMove() throws {
        app.launchArguments = ["-YahuiReset", "-appearanceTheme", "light"]
        app.launchEnvironment["YAHUI_UITEST_DEMO"] = "1"
        app.launch()
        app.showHomeTab("Machines")
        for name in ["kingfish", "meadow"] {
            wait(el("home.row.\(name)"), 10, name).tap()
            wait(el("pane.back"), 10, "\(name)'s pane screen").tap()
            XCTAssertTrue(waitFor(10) { self.app.onHome }, "Home")
        }
        app.homeTabButton("Needs you").tap()
        wait(el("needs.pick.recent"), 5, "the column").tap()
        let first = wait(el("home.row.meadow"), 5, "meadow under Recent")
        wait(el("home.row.kingfish"), 5, "kingfish under Recent")
        XCTAssertTrue(waitFor(5) { first.isHittable }, "the first row in view")
        sleep(1)
        let before = first.frame
        let list = app.collectionViews.firstMatch
        for _ in 0..<4 { list.swipeUp(velocity: .fast) }
        sleep(2)
        shot("phone-list-short-recent")
        let after = first.exists ? first.frame : .null
        XCTAssertTrue(!after.isNull && abs(after.minY - before.minY) <= 1,
                      "a list whose rows all fit does not move: \(before) -> \(after), list \(list.frame)")
    }
}
