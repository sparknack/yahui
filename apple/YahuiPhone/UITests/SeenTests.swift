import UIKit
import XCTest

// `terminal.seen` by touch on the debug build's made-up fleet (YAHUI_UITEST_DEMO, DemoClient) with
// YAHUI_UITEST_DEMO_DONE: kingfish's agent and meadow's Scratch (the notes tab's second pane) are `done`, and the
// demo turns a terminal it is told was seen `idle`. iPhone: a `done` pane shown on the pane screen turns idle; one
// only listed on Home or as a tile of the pane switcher stays `done`. iPad: one in the window's displayed tab turns
// idle; one in another tab stays `done` until that tab is shown (YAHUI_SHOTS: seen-*.png). A row's agents and
// their states are spoken by its coins' target (`home.coins`, on the row's line), not by the row.

final class SeenTests: XCTestCase {
    let env = ProcessInfo.processInfo.environment
    var app: XCUIApplication!
    var pad: Bool { UIDevice.current.userInterfaceIdiom == .pad }

    override func setUpWithError() throws {
        continueAfterFailure = false
        app = XCUIApplication()
        if pad { XCUIDevice.shared.orientation = .landscapeLeft }
        app.launchArguments = ["-YahuiReset", "-appearanceTheme", "light"]
        app.launchEnvironment["YAHUI_UITEST_DEMO"] = "1"
        app.launchEnvironment["YAHUI_UITEST_DEMO_DONE"] = "1"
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

    /// Scratch's row in Needs you: there while its agent is `done`.
    var scratchRow: XCUIElement { el("home.row.Scratch") }

    /// The rows' identifiers and labels (for a failure's message).
    func rows() -> String {
        app.descendants(matching: .any).matching(NSPredicate(format: "identifier BEGINSWITH 'home.row.'")).allElementsBoundByIndex
            .map { "\($0.identifier)=\($0.label)" }.joined(separator: " | ")
    }

    /// `e` in the visible part of the sidebar's list, which is moved up under the finger until it is (the iPad's
    /// sidebar can be shorter than Needs you's list); a list that already shows it is not moved.
    func reveal(_ e: XCUIElement) -> Bool {
        let list = app.collectionViews.containing(NSPredicate(format: "identifier BEGINSWITH 'needs.group.'")).firstMatch
        for _ in 0..<4 where !(e.exists && e.isHittable) && list.exists { list.swipeUp(velocity: .slow) }
        return e.exists && e.isHittable
    }

    /// What the coins on the line of the row `title` say (its agents and their states), or "" with no coins (an
    /// idle agent has none).
    func coins(of title: String) -> String {
        let row = el("home.row.\(title)")
        guard row.exists else { return "" }
        let line = row.frame
        return app.descendants(matching: .any).matching(identifier: "home.coins").allElementsBoundByIndex
            .first { $0.frame.midY > line.minY && $0.frame.midY < line.maxY }?.label ?? ""
    }

    /// `text()` says `word` for `seconds` in a row (it does not change while nothing looks at the pane).
    func keeps(_ text: () -> String, _ word: String, for seconds: TimeInterval = 3) -> Bool {
        let end = Date().addingTimeInterval(seconds)
        while Date() < end {
            if !text().contains(word) { return false }
            RunLoop.current.run(until: Date().addingTimeInterval(0.25))
        }
        return text().contains(word)
    }

    /// Check 4: iPhone.
    func test1PhonePaneScreen() throws {
        try XCTSkipIf(pad, "iPhone only")
        app.launch()
        // Listed on Home only: both stay done. Home starts on All, which lists no agent.
        app.showHomeTab("Needs you")
        wait(el("home.row.Tab bar"), 15, "Needs you's list")
        if !scratchRow.waitForExistence(timeout: 5) { print("NEEDS ROWS \(rows())") }
        wait(scratchRow, 1, "Scratch, done, in Needs you")
        app.showHomeTab("All")
        let kingfish = wait(el("home.row.kingfish"), 10, "kingfish")
        XCTAssertTrue(coins(of: "kingfish").contains("done"), "kingfish done: \(coins(of: "kingfish"))")
        XCTAssertTrue(keeps({ self.coins(of: "kingfish") }, "done"), "listed on Home: still done: \(coins(of: "kingfish"))")
        shot("seen-1-home-done")

        // Shown on the pane screen: idle once back on Home (its done coin gone).
        kingfish.tap()
        wait(el("pane.tabCapsule"), 10, "kingfish's pane screen")
        sleep(2)
        el("pane.back").tap()
        XCTAssertTrue(waitFor(10) { self.app.onHome }, "Home")
        // The iPhone's workspace row names its agents by their coins, and an idle agent has none: its done coin goes.
        XCTAssertTrue(waitFor(10) { self.el("home.row.kingfish").exists && !self.coins(of: "kingfish").contains("done") },
                      "kingfish no longer done: \(coins(of: "kingfish"))")
        shot("seen-2-home-idle")

        // meadow's notes tab shows its first pane; Scratch is a tile of the pane switcher, done.
        wait(el("home.row.meadow"), 5).tap()
        let capsule = wait(el("pane.tabCapsule"), 10, "meadow's pane screen")
        capsule.tap()
        wait(el("tablist.notes"), 5, "notes in the tab list").tap()
        XCTAssertTrue(waitFor(5) { capsule.value as? String == "notes" }, "the notes tab: \(capsule.value as? String ?? "")")
        wait(el("pane.map"), 5, "the pane button").tap()
        wait(el("pane.menu.switchPane"), 5, "Switch Pane…").tap()
        let tile = wait(el("switcher.tile.Scratch"), 5, "Scratch's tile")
        XCTAssertTrue(tile.label.contains("done"), "Scratch done on its tile: \(tile.label)")
        XCTAssertTrue(keeps({ self.el("switcher.tile.Scratch").label }, "done"), "only listed: still done: \(tile.label)")
        shot("seen-3-switcher-done")
        // Picked: on screen, then idle; its tile says so.
        tile.tap()
        XCTAssertTrue(waitFor(5) { !self.el("switcher.done").exists }, "the switcher closed")
        sleep(2)
        el("pane.map").tap()
        wait(el("pane.menu.switchPane"), 5).tap()
        XCTAssertTrue(waitFor(10) { self.el("switcher.tile.Scratch").label.contains("idle") }, "Scratch idle: \(el("switcher.tile.Scratch").label)")
        el("switcher.done").tap()
        el("pane.back").tap()
        XCTAssertTrue(waitFor(10) { self.app.onHome }, "Home")
        app.showHomeTab("Needs you")
        XCTAssertTrue(scratchRow.waitForNonExistence(timeout: 10), "Scratch has left Needs you")
    }

    /// Check 10: iPad: the window's displayed tab only.
    func test2PadWindowTab() throws {
        try XCTSkipIf(!pad, "iPad only")
        app.launch()
        let all = el("sidebar.tab.all")
        if !all.waitForExistence(timeout: 20), app.buttons["Show Sidebar"].exists { app.buttons["Show Sidebar"].tap() }
        wait(el("sidebar.tab.needsYou"), 5, "the Needs you chip").tap()
        wait(el("needs.group.active"), 15, "Needs you's list")
        XCTAssertTrue(reveal(scratchRow), "Scratch, done, in Needs you: \(rows())")
        all.tap()
        wait(el("home.row.kingfish"), 10, "kingfish")
        XCTAssertTrue(coins(of: "kingfish").contains("done"), "kingfish done: \(coins(of: "kingfish"))")

        // meadow in the window, its bench tab displayed: Scratch (in notes) stays done, and so does kingfish.
        wait(el("home.row.meadow"), 10).tap()
        let notes = wait(el("tab.capsule.m-studio-w4-t2"), 15, "meadow's notes tab in the window")
        XCTAssertTrue(waitFor(5) { self.el("tab.capsule.m-studio-w4-t0").isSelected }, "bench displayed")
        XCTAssertTrue(keeps({ self.coins(of: "kingfish") }, "done"), "kingfish not in the window: still done")
        el("sidebar.tab.needsYou").tap()
        wait(el("needs.group.active"), 5, "Needs you's list")
        XCTAssertTrue(reveal(scratchRow), "Scratch in Needs you's list: \(rows())")
        XCTAssertTrue(keeps({ self.scratchRow.exists ? self.scratchRow.label : "" }, "Scratch", for: 3), "another tab's pane: still done")
        shot("seen-4-pad-other-tab-done")

        // notes displayed: Scratch is in the window and turns idle (it leaves Needs you).
        notes.tap()
        XCTAssertTrue(waitFor(5) { notes.isSelected }, "notes displayed")
        XCTAssertTrue(scratchRow.waitForNonExistence(timeout: 10), "Scratch idle: gone from Needs you")
        shot("seen-5-pad-tab-shown-idle")
        all.tap()
        XCTAssertTrue(coins(of: "kingfish").contains("done"), "kingfish still done: \(coins(of: "kingfish"))")
        // kingfish in the window: idle, its done coin gone (an idle agent has no coin).
        el("home.row.kingfish").tap()
        XCTAssertTrue(waitFor(10) { self.el("home.row.kingfish").exists && !self.coins(of: "kingfish").contains("done") },
                      "kingfish no longer done: \(coins(of: "kingfish"))")
    }
}
