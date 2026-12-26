import UIKit
import XCTest

// Settings' Done where the system keeps its bar on a side (a foldable iPhone: the outer screen, and the inner one held
// wide): on the page Settings opens on, Done stands in that bar, at its top where the system stands the bar's first
// button, and nowhere else; a pushed page has the system's back button there and no Done; Done closes Settings.
// Without a bar on a side Done is in Settings' top bar. The bar's room comes from the debug bridge's
// geometry (YAHUI_CTL). On the debug build's made-up fleet (YAHUI_UITEST_DEMO).

final class SideBarSettingsTests: XCTestCase {
    let env = ProcessInfo.processInfo.environment
    var app: XCUIApplication!

    override func setUpWithError() throws {
        continueAfterFailure = false
        app = XCUIApplication()
    }

    func el(_ id: String) -> XCUIElement { app.descendants(matching: .any).matching(identifier: id).firstMatch }

    func waitFor(_ t: TimeInterval = 15, _ cond: () -> Bool) -> Bool {
        let end = Date().addingTimeInterval(t)
        while Date() < end { if cond() { return true }; RunLoop.current.run(until: Date().addingTimeInterval(0.2)) }
        return cond()
    }

    func shot(_ name: String) {
        guard let dir = env["YAHUI_SHOTS"] else { return }
        try? XCUIScreen.main.screenshot().pngRepresentation.write(to: URL(fileURLWithPath: dir).appendingPathComponent(name + ".png"))
    }

    /// The system's bar on a side as the app read it at its root, in the window's coordinates; nil where there is none.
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

    /// The demo launched with the control directory; the bar on a side, if the system has one.
    func launch() throws -> CGRect? {
        guard let dir = env["YAHUI_CTL"] else { throw XCTSkip("no control directory (YAHUI_CTL)") }
        app.launchArguments = ["-YahuiReset", "-appearanceTheme", "light"]
        app.launchEnvironment["YAHUI_UITEST_DEMO"] = "1"
        app.launchEnvironment["YAHUI_CTL"] = dir
        app.launch()
        XCTAssertTrue(el("home.row.meadow").waitForExistence(timeout: 20), "the demo workspace")
        return sideBar(dir)
    }

    /// Settings from the lists' gear (the window's sidebar foot); its Done.
    @discardableResult
    func openSettings() -> XCUIElement {
        app.homeTabButton("Settings").tap()
        let done = el("settings.done")
        XCTAssertTrue(done.waitForExistence(timeout: 10), "Settings with its Done")
        return done
    }

    func closes(_ what: String) {
        XCTAssertTrue(el("settings.done").waitForNonExistence(timeout: 5), "\(what) closes Settings")
        XCTAssertTrue(el("home.row.meadow").waitForExistence(timeout: 5), "\(what): the list again")
    }

    func assertInBar(_ f: CGRect, _ bar: CGRect, _ what: String) {
        XCTAssertGreaterThanOrEqual(f.minX, bar.minX - 1, "\(what) in the bar's room: \(f), \(bar)")
        XCTAssertLessThanOrEqual(f.maxX, bar.maxX + 1, "\(what) in the bar's room: \(f), \(bar)")
        XCTAssertGreaterThanOrEqual(f.minY, bar.minY, "\(what) in the bar's room: \(f), \(bar)")
        XCTAssertLessThanOrEqual(f.maxY, bar.maxY, "\(what) in the bar's room: \(f), \(bar)")
    }

    func test1DoneStandsInTheBarOnASide() throws {
        guard let bar = try launch() else { throw XCTSkip("the system has no bar on a side of this window") }
        let done = openSettings()
        shot("settings-side-1")
        let first = done.frame
        assertInBar(first, bar, "Done")
        XCTAssertLessThanOrEqual(first.minY - bar.minY, 8, "at the bar's top: \(first), \(bar)")
        // Once: no Done left in Settings' top bar.
        let dones = app.buttons.matching(identifier: "settings.done").allElementsBoundByIndex
        XCTAssertEqual(dones.count, 1, "one Done: \(dones.map { $0.frame })")
        let inTopBar = app.navigationBars.buttons.matching(NSPredicate(format: "identifier == 'settings.done' OR label == 'Done'")).allElementsBoundByIndex
        XCTAssertEqual(inTopBar.count, 0, "no Done in a top bar: \(inTopBar.map { $0.frame })")

        // A pushed page: the system's back button at the bar's top, no Done; back on the first page, Done again.
        if el("settings.terminal").exists && !el("settings.ghosttyConfigPage").exists { el("settings.terminal").tap() }
        let page = el("settings.ghosttyConfigPage")
        for _ in 0..<4 where !(page.waitForExistence(timeout: 2) && page.isHittable) { app.swipeUp() }
        page.tap()
        let back = app.buttons["BackButton"]
        XCTAssertTrue(back.waitForExistence(timeout: 5), "the pushed page's back button")
        XCTAssertTrue(waitFor(3) { !self.el("settings.done").exists }, "no Done on a pushed page")
        shot("settings-side-2-pushed")
        // Done stood where the system stands its own first button of Settings' bar.
        XCTAssertEqual(first.midX, back.frame.midX, accuracy: 1, "Done and the back button in one column: \(first), \(back.frame)")
        XCTAssertEqual(first.midY, back.frame.midY, accuracy: 1, "Done and the back button in one slot: \(first), \(back.frame)")
        back.tap()
        XCTAssertTrue(done.waitForExistence(timeout: 5), "Done again on the first page")
        assertInBar(done.frame, bar, "Done after the way back")

        done.tap()
        closes("Done")
    }

    func test2WithoutABarDoneIsInTheTopBar() throws {
        if try launch() != nil { throw XCTSkip("the system has a bar on a side of this window") }
        let done = openSettings()
        let bars = app.navigationBars.allElementsBoundByIndex.map { $0.frame }
        XCTAssertTrue(bars.contains { $0.contains(done.frame) }, "Done in Settings' top bar: \(done.frame), bars \(bars)")
        done.tap()
        closes("Done")
    }
}
