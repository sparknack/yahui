import UIKit
import XCTest

// The iPad sidebar card's foot on the debug build's made-up fleet (YAHUI_UITEST_DEMO, DemoClient: no hub; its account
// usage DemoAccountUsage, narrowed with YAHUI_UITEST_DEMO_USAGE): one row with the usage meters, New Workspace and
// Settings. A tap on the meters shows every shown provider's readings in a popover above them, not Settings; a tap
// outside closes it, and New Workspace and Settings still answer. Pictures (YAHUI_SHOTS: usage-*.png; YAHUI_THEME=dark
// for the dark ones): the foot with three, two and one provider, a provider at 86 %, the popover, a machine reconnecting.

final class PadSidebarUsageTests: XCTestCase {
    let env = ProcessInfo.processInfo.environment
    var app: XCUIApplication!
    var theme: String { env["YAHUI_THEME"] ?? "light" }

    override func setUpWithError() throws {
        try XCTSkipIf(UIDevice.current.userInterfaceIdiom != .pad, "iPad only")
        continueAfterFailure = false
        app = XCUIApplication()
        XCUIDevice.shared.orientation = .landscapeLeft
    }

    func launch(usage: String? = nil, hot: Bool = false, reconnect: Bool = false, extra: [String] = []) {
        app.launchArguments = ["-YahuiReset", "-appearanceTheme", theme] + extra
        app.launchEnvironment["YAHUI_UITEST_DEMO"] = "1"
        app.launchEnvironment["YAHUI_UITEST_DEMO_USAGE"] = usage
        app.launchEnvironment["YAHUI_UITEST_DEMO_USAGE_HOT"] = hot ? "1" : nil
        app.launchEnvironment["YAHUI_UITEST_DEMO_RECONNECT"] = reconnect ? "1" : nil
        app.launch()
        let all = el("sidebar.tab.all")
        if !all.waitForExistence(timeout: 20), app.buttons["Show Sidebar"].exists { app.buttons["Show Sidebar"].tap() }
        wait(all, 10, "the sidebar's chips")
    }

    func shot(_ name: String) {
        guard let dir = env["YAHUI_SHOTS"] else { return }
        try? XCUIScreen.main.screenshot().pngRepresentation.write(to: URL(fileURLWithPath: dir).appendingPathComponent("\(name)-\(theme).png"))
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

    /// The meters, New Workspace and Settings on one line; the meters one target at least 44 points high.
    func oneRow(_ tag: String, file: StaticString = #filePath, line: UInt = #line) {
        let usage = wait(el("sidebar.usage"), 10, "\(tag): the meters", file: file, line: line)
        let plus = wait(el("home.newWorkspace"), 5, "\(tag): New Workspace", file: file, line: line)
        let gear = wait(el("sidebar.settings"), 5, "\(tag): Settings", file: file, line: line)
        print("USAGEROW \(tag) meters=\(usage.frame) plus=\(plus.frame) gear=\(gear.frame) label=\(usage.label)")
        XCTAssertGreaterThanOrEqual(usage.frame.height, 44, "\(tag): the meters a 44 pt target", file: file, line: line)
        for (name, e) in [("New Workspace", plus), ("Settings", gear)] {
            XCTAssertEqual(e.frame.midY, usage.frame.midY, accuracy: 2, "\(tag): \(name) on the meters' line", file: file, line: line)
        }
        XCTAssertLessThan(usage.frame.maxX, plus.frame.minX + 1, "\(tag): the meters before New Workspace", file: file, line: line)
    }

    /// A tap on the meters shows the popover with every shown provider's readings above them, and not Settings; a tap
    /// outside closes it; New Workspace and Settings answer after it.
    func test1TapShowsTheReadings() {
        launch()
        oneRow("three")
        let usage = el("sidebar.usage")
        usage.tap()
        let popover = wait(el("sidebar.usagePopover"), 5, "the readings' popover")
        sleep(1)
        shot("usage-popover-3")
        XCTAssertFalse(el("settings.done").exists, "Settings is not shown")
        let readings = popover.descendants(matching: .any).matching(identifier: "sidebar.usageReading").count
        XCTAssertEqual(readings, 3, "a reading per shown provider")
        print("USAGEPOPOVER popover=\(popover.frame) meters=\(usage.frame)")
        XCTAssertLessThanOrEqual(popover.frame.maxY, usage.frame.minY + 1, "the popover above the meters")
        XCTAssertTrue(popover.frame.minX < usage.frame.maxX && popover.frame.maxX > usage.frame.minX, "the popover over the meters")
        // A tap on the plates, away from the card.
        app.windows.firstMatch.coordinate(withNormalizedOffset: CGVector(dx: 0.75, dy: 0.3)).tap()
        XCTAssertTrue(waitFor(5) { !popover.exists }, "a tap outside closes it")
        el("home.newWorkspace").tap()
        let form = wait(el("newWorkspace.form"), 5, "the New Workspace sheet")
        wait(el("newWorkspace.cancel"), 5, "its Cancel").tap()
        XCTAssertTrue(waitFor(5) { !form.exists }, "the sheet closed")
        el("sidebar.settings").tap()
        let done = wait(el("settings.done"), 10, "Settings")
        done.tap()
        XCTAssertTrue(waitFor(5) { !self.el("settings.done").exists }, "Settings closed")
    }

    /// Pictures of the foot: three, two and one provider; one at 86 % (its number shown) and three with two at 86 %; a machine
    /// reconnecting (no meters, the state's pill); the popover at a large text size.
    func test2FootPictures() {
        for (usage, tag, hot) in [(nil, "3", false), ("codex", "2", false), ("claude", "1", false), ("claude", "1-hot", true), (nil, "3-hot", true)] {
            launch(usage: usage, hot: hot)
            oneRow(tag)
            sleep(1)
            shot("usage-foot-\(tag)")
            app.terminate()
        }
        launch(reconnect: true)
        wait(el("home.status"), 10, "the reconnecting pill")
        XCTAssertFalse(el("sidebar.usage").exists, "no meters while a machine reconnects")
        sleep(1)
        shot("usage-foot-reconnecting")
        app.terminate()
        launch(extra: ["-UIPreferredContentSizeCategoryName", "UICTContentSizeCategoryAccessibilityL"])
        oneRow("large-text")
        shot("usage-foot-ax")
        el("sidebar.usage").tap()
        wait(el("sidebar.usagePopover"), 5, "the popover at a large text size")
        sleep(1)
        shot("usage-popover-ax")
    }
}
