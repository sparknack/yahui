import UIKit
import XCTest

// Herdr addresses in chat messages by touch on the debug build's made-up fleet (YAHUI_UITEST_DEMO, DemoClient) with
// YAHUI_UITEST_DEMO_LINKS: the demo conversation (kingfish's chat on build-box) has a turn whose user message names
// meadow's logs pane (`studio:w5:t2:p2`) and whose answer names meadow's bench pane (`studio:w5:t1:p1`) and one that
// names no pane (`studio:w9:t1:p1`). iPhone: a tap asks (Jump, Jump Don't Ask Again, Cancel; the note on the way
// back), Jump shows the pane in place of kingfish, the Pane menu's Back to Previous Pane returns once; it stays while
// the screens stay in meadow and goes for good when they leave it; Don't Ask Again jumps at once until Settings ›
// Appearance › Chat turns the question back on; an address that names no pane says so in one line and nothing
// moves. iPad: the jump selects the pane in the window, and there is no way back in the pane menu
// (YAHUI_SHOTS: links-*.png; YAHUI_THEME=dark: the dark shots).

final class HerdrLinkTests: XCTestCase {
    let env = ProcessInfo.processInfo.environment
    var app: XCUIApplication!
    var pad: Bool { UIDevice.current.userInterfaceIdiom == .pad }

    let logs = "studio:w5:t2:p2", bench = "studio:w5:t1:p1", nowhere = "studio:w9:t1:p1"

    override func setUpWithError() throws {
        continueAfterFailure = false
        app = XCUIApplication()
        if pad { XCUIDevice.shared.orientation = .landscapeLeft }
        app.launchArguments = ["-YahuiReset", "-appearanceTheme", theme]
        app.launchEnvironment["YAHUI_UITEST_DEMO"] = "1"
        app.launchEnvironment["YAHUI_UITEST_DEMO_LINKS"] = "1"
    }

    var theme: String { env["YAHUI_THEME"] ?? "light" }

    func shot(_ name: String) {
        guard let dir = env["YAHUI_SHOTS"] else { return }
        try? XCUIScreen.main.screenshot().pngRepresentation.write(to: URL(fileURLWithPath: dir).appendingPathComponent(name + "-\(theme).png"))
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

    func tabTitle() -> String { el("pane.tabCapsule").value as? String ?? "" }

    /// The link of `address` on the chat page.
    func link(_ address: String) -> XCUIElement {
        app.webViews.firstMatch.links.matching(NSPredicate(format: "label == %@", address)).firstMatch
    }

    /// The jump's question (its primary answer is there).
    var dialog: XCUIElement { el("confirm.primary") }

    /// kingfish's chat, its link to meadow's logs on the page.
    func openKingfish() {
        if app.onHome {
            app.showHomeTab("All")
            wait(el("home.row.kingfish"), 15, "kingfish on build-box").tap()
        }
        wait(app.webViews.firstMatch, 15, "the chat page")
        wait(link(logs), 15, "the address as a link on the page")
    }

    /// The pane menu's way back: shown or not, the menu closed again.
    func offersBack() -> Bool {
        wait(el("pane.map"), 5, "the pane button").tap()
        wait(el("pane.menu.newTab"), 5, "the pane menu")
        let back = el("pane.menu.returnFromJump")
        let shown = back.exists
        if shown {
            XCTAssertEqual(back.label, "Back to Previous Pane")
            XCTAssertLessThan(back.frame.minY, el("pane.menu.newTab").frame.minY, "first in the menu")
            XCTAssertGreaterThanOrEqual(back.frame.height, 44, "a 44 pt target: \(back.frame)")
        }
        closeMenu()
        return shown
    }

    func closeMenu() {
        let outside = el("popup.outside")
        if outside.exists && outside.isHittable { outside.tap() } else { el("pane.map").tap() }
        XCTAssertTrue(waitFor(5) { !self.el("pane.menu").exists }, "the menu closed")
    }

    /// From kingfish's chat, the link to meadow's logs, answered Jump.
    func jumpToLogs() {
        openKingfish()
        link(logs).tap()
        wait(dialog, 5, "the question").tap()
        XCTAssertTrue(waitFor(10) { self.tabTitle() == "logs" }, "meadow's logs: \(tabTitle())")
    }

    /// Cancel: the dialog's Cancel where it draws one; a dialog drawn as a popover at the touch has none (the
    /// system leaves it out) and goes with a tap outside it.
    func cancel() {
        let c = el("confirm.cancel"), outside = app.otherElements["PopoverDismissRegion"]
        if c.exists && c.isHittable { c.tap() } else if outside.exists { outside.tap() }
        else { app.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.12)).tap() }
    }

    func back() {
        wait(el("pane.back"), 5, "Back").tap()
        XCTAssertTrue(waitFor(10) { self.app.onHome }, "Home")
    }

    /// Check 5: the question, Cancel, Jump, the way back once.
    func test1AskJumpReturn() throws {
        try XCTSkipIf(pad, "iPhone: the iPad's jump is test5")
        app.launch()
        openKingfish()
        XCTAssertEqual(tabTitle(), "1")
        XCTAssertTrue(link(bench).exists, "the answer's address is a link too")
        XCTAssertFalse(offersBack(), "no way back before a jump")
        shot("links-1-chat")

        link(logs).tap()
        wait(dialog, 5, "the question")
        sleep(1)
        shot("links-2-question")
        print("DIALOG \(app.debugDescription.components(separatedBy: "\n").filter { $0.contains("confirm.") || $0.contains("Popover") || $0.contains("Sheet") }.joined(separator: " | "))")
        XCTAssertEqual(dialog.label, "Jump")
        XCTAssertEqual(wait(el("confirm.also"), 2).label, "Jump, Don't Ask Again")
        XCTAssertTrue(app.staticTexts["Jump to Pane?"].exists, "the title")
        let note = app.staticTexts.matching(NSPredicate(format: "label CONTAINS %@", "the Pane menu can bring you back")).firstMatch
        XCTAssertTrue(note.exists, "the note on the way back")
        XCTAssertTrue(app.staticTexts.matching(NSPredicate(format: "label CONTAINS %@", "meadow")).firstMatch.exists, "where to")
        for b in [dialog, el("confirm.also")] { XCTAssertGreaterThanOrEqual(b.frame.height, 44, "\(b.label): \(b.frame)") }

        cancel()
        XCTAssertTrue(dialog.waitForNonExistence(timeout: 5), "the question went")
        sleep(1)
        XCTAssertEqual(tabTitle(), "1", "Cancel: still kingfish")

        link(logs).tap()
        wait(dialog, 5).tap()
        XCTAssertTrue(waitFor(10) { self.tabTitle() == "logs" }, "Jump: meadow's logs: \(tabTitle())")
        XCTAssertFalse(app.onHome)
        el("pane.map").tap()
        wait(el("pane.menu.returnFromJump"), 5, "Back to Previous Pane")
        shot("links-3-pane-menu-back")
        closeMenu()
        XCTAssertTrue(offersBack(), "the way back")
        el("pane.map").tap()
        wait(el("pane.menu.returnFromJump"), 5).tap()
        XCTAssertTrue(waitFor(10) { self.tabTitle() == "1" }, "back on kingfish: \(tabTitle())")
        wait(link(logs), 10, "kingfish's chat again")
        XCTAssertFalse(offersBack(), "used up")
        // Back leads where it led before the jump: Home's All list.
        back()
        XCTAssertTrue(el("home.row.kingfish").exists)
    }

    /// Check 6: the way back stays inside meadow (another tab, another pane) and goes for good with Home, the tab
    /// list's recent workspace and the pane switcher's.
    func test2ReturnStaysInTheWorkspace() throws {
        try XCTSkipIf(pad, "iPhone only")
        app.launch()
        jumpToLogs()
        // Another tab of meadow.
        el("pane.tabCapsule").tap()
        wait(el("tablist.bench"), 5, "bench in the tab list").tap()
        XCTAssertTrue(waitFor(5) { self.tabTitle() == "bench" }, tabTitle())
        XCTAssertTrue(offersBack(), "kept on another tab of meadow")
        // Another pane of meadow: notes' Scratch from the pane switcher.
        el("pane.tabCapsule").tap()
        wait(el("tablist.notes"), 5).tap()
        XCTAssertTrue(waitFor(5) { self.tabTitle() == "notes" }, tabTitle())
        el("pane.map").tap()
        wait(el("pane.menu.switchPane"), 5).tap()
        wait(el("switcher.tile.Scratch"), 5, "Scratch's tile").tap()
        XCTAssertTrue(waitFor(5) { !self.el("switcher.done").exists }, "the switcher closed")
        XCTAssertTrue(offersBack(), "kept on another pane of meadow")

        // Home: gone, and not back when meadow is opened again.
        back()
        wait(el("home.row.meadow"), 5).tap()
        wait(el("pane.tabCapsule"), 10)
        XCTAssertFalse(offersBack(), "gone after Home")
        back()

        // The tab list's recent workspace: gone, also after coming back to meadow by it.
        jumpToLogs()
        el("pane.tabCapsule").tap()
        wait(el("tablist.recent.all.kingfish"), 5, "kingfish under the tab list").tap()
        XCTAssertTrue(waitFor(10) { self.tabTitle() == "1" }, "kingfish: \(tabTitle())")
        XCTAssertFalse(offersBack(), "gone on kingfish")
        el("pane.tabCapsule").tap()
        wait(el("tablist.recent.all.meadow"), 5, "meadow under the tab list").tap()
        XCTAssertTrue(waitFor(10) { self.tabTitle() == "logs" }, "meadow: \(tabTitle())")
        XCTAssertFalse(offersBack(), "gone after a recent workspace from the tab list")

        // The pane switcher's recent workspace.
        el("pane.map").tap()
        wait(el("pane.menu.switchPane"), 5).tap()
        wait(el("switcher.recent.all.kingfish"), 5, "kingfish under the switcher").tap()
        XCTAssertTrue(waitFor(10) { self.tabTitle() == "1" }, "kingfish: \(tabTitle())")
        wait(link(logs), 10, "kingfish's chat").tap()
        wait(dialog, 5).tap()
        XCTAssertTrue(waitFor(10) { self.tabTitle() == "logs" }, "meadow's logs: \(tabTitle())")
        XCTAssertTrue(offersBack(), "a new jump: the way back")
        el("pane.map").tap()
        wait(el("pane.menu.switchPane"), 5).tap()
        wait(el("switcher.recent.all.kingfish"), 5).tap()
        XCTAssertTrue(waitFor(10) { self.tabTitle() == "1" }, "kingfish: \(tabTitle())")
        el("pane.map").tap()
        wait(el("pane.menu.switchPane"), 5).tap()
        wait(el("switcher.recent.all.meadow"), 5, "meadow under the switcher").tap()
        XCTAssertTrue(waitFor(10) { self.tabTitle() == "logs" }, "meadow: \(tabTitle())")
        XCTAssertFalse(offersBack(), "gone after a recent workspace from the pane switcher")
    }

    /// Check 7: Jump, Don't Ask Again; then Settings turns the question back on.
    func test3DontAskAgain() throws {
        try XCTSkipIf(pad, "iPhone only")
        app.launch()
        openKingfish()
        link(logs).tap()
        wait(el("confirm.also"), 5, "Jump, Don't Ask Again").tap()
        XCTAssertTrue(waitFor(10) { self.tabTitle() == "logs" }, "meadow's logs: \(tabTitle())")
        el("pane.map").tap()
        wait(el("pane.menu.returnFromJump"), 5).tap()
        XCTAssertTrue(waitFor(10) { self.tabTitle() == "1" }, "kingfish: \(tabTitle())")
        wait(link(bench), 10).tap()
        XCTAssertTrue(waitFor(10) { self.tabTitle() == "bench" }, "at once to bench: \(tabTitle())")
        XCTAssertFalse(dialog.exists, "no question")
        XCTAssertTrue(offersBack(), "the way back after a jump without asking")
        el("pane.map").tap()
        wait(el("pane.menu.returnFromJump"), 5).tap()
        XCTAssertTrue(waitFor(10) { self.tabTitle() == "1" })

        // Settings › Appearance › Chat: Ask before jumping to a pane, off; turned on.
        back()
        app.showHomeTab("Settings")
        wait(el("settings.appearance"), 10, "Settings › Appearance").tap()
        let toggle = el("settings.askBeforeHerdrJump")
        for _ in 0..<8 where !(toggle.exists && toggle.isHittable) { app.swipeUp() }
        wait(toggle, 5, "Ask before jumping to a pane")
        XCTAssertEqual(toggle.value as? String, "0", "off after Don't Ask Again")
        XCTAssertGreaterThanOrEqual(toggle.frame.height, 44)
        shot("links-4-settings-off")
        if toggle.switches.firstMatch.exists { toggle.switches.firstMatch.tap() } else { toggle.tap() }
        XCTAssertTrue(waitFor(5) { toggle.value as? String == "1" }, "on")
        shot("links-5-settings-on")
        app.navigationBars.buttons.element(boundBy: 0).tap()
        app.showHomeTab("All")
        openKingfish()
        link(logs).tap()
        wait(dialog, 5, "asked again")
        cancel()
        XCTAssertTrue(dialog.waitForNonExistence(timeout: 5))
        XCTAssertEqual(tabTitle(), "1")
    }

    /// Check 8: an address that names no pane: one line, nothing moves.
    func test4NoPane() throws {
        try XCTSkipIf(pad, "iPhone only")
        app.launch()
        openKingfish()
        wait(link(nowhere), 5, "the address as a link").tap()
        let notice = wait(el("notice"), 5, "the notice")
        let line = notice.staticTexts.matching(NSPredicate(format: "label == %@", "No pane matches \(nowhere)")).firstMatch
        XCTAssertTrue(line.exists, "its sentence: \(notice.debugDescription.prefix(600))")
        XCTAssertLessThan(line.frame.height, 30, "one line: \(line.frame)")
        XCTAssertFalse(dialog.exists, "no question")
        shot("links-6-no-pane")
        sleep(1)
        XCTAssertEqual(tabTitle(), "1", "nothing moved")
        XCTAssertFalse(offersBack())
    }

    /// Check 11: iPad: the question without the note, the jump selects the pane in the window, no way back.
    func test5PadJumpSelects() throws {
        try XCTSkipIf(!pad, "iPad only")
        app.launch()
        let allChip = el("sidebar.tab.all")
        if !allChip.waitForExistence(timeout: 20), app.buttons["Show Sidebar"].exists { app.buttons["Show Sidebar"].tap() }
        wait(allChip, 10).tap()
        wait(el("home.row.kingfish"), 15, "kingfish in the sidebar").tap()
        let l = wait(link(logs), 20, "the address as a link on kingfish's chat plate")
        sleep(1)
        shot("links-7-pad-chat")
        // The page's link reports no hit point of its own on the iPad's plate: a tap at its middle.
        l.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5)).tap()
        wait(dialog, 5, "the question")
        XCTAssertEqual(dialog.label, "Jump")
        XCTAssertEqual(el("confirm.also").label, "Jump, Don't Ask Again")
        let note = app.staticTexts.matching(NSPredicate(format: "label CONTAINS %@", "the Pane menu can bring you back")).firstMatch
        XCTAssertFalse(note.exists, "no way back on the iPad: no note")
        shot("links-8-pad-question")
        dialog.tap()
        let logsTab = el("tab.capsule.m-studio-w4-t1")
        XCTAssertTrue(waitFor(10) { logsTab.exists && logsTab.isSelected }, "meadow's logs selected in the window")
        XCTAssertTrue(waitFor(5) { self.el("home.row.meadow").isSelected }, "meadow's row marked in the sidebar")
        shot("links-9-pad-jumped")
        // The pane menu (the plate's •••): no way back.
        let more = app.buttons.matching(NSPredicate(format: "label == 'More'")).allElementsBoundByIndex.filter { !$0.frame.isEmpty }
        XCTAssertFalse(more.isEmpty, "the plate's •••")
        more.first?.tap()
        let rename = app.descendants(matching: .any).matching(NSPredicate(format: "label BEGINSWITH 'Rename'")).firstMatch
        wait(rename, 5, "the pane menu")
        XCTAssertFalse(app.descendants(matching: .any).matching(NSPredicate(format: "label == 'Back to Previous Pane'")).firstMatch.exists,
                       "no way back in the iPad's pane menu")
        shot("links-10-pad-pane-menu")
    }
}
