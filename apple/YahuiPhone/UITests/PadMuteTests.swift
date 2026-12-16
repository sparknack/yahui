import UIKit
import XCTest

// Status alert mutes by touch on the iPad, on the debug build's made-up fleet (YAHUI_UITEST_DEMO, DemoClient: no
// hub; it carries out `tab.mute` and `terminal.mute`), workspace meadow, whose bench tab shows one agent waiting
// on the user (Compaction). The tab capsule's long-press menu › Mute Tab draws the muted glyph on the capsule and
// the menu then says Unmute Tab, which takes it away; the plate header's ••• › Mute Pane draws it in the header and
// the menu then says Unmute Pane; a hardware keyboard's ⌃⌘M and ⌃⇧⌘M do the same. The glyph is the element whose
// label is "Muted" and the state's words; the window's debug state names the last command sent.

final class PadMuteTests: XCTestCase {
    let env = ProcessInfo.processInfo.environment
    var app: XCUIApplication!

    /// meadow's bench tab in the demo.
    let bench = "m-studio-w4-t0"

    override func setUpWithError() throws {
        try XCTSkipIf(UIDevice.current.userInterfaceIdiom != .pad, "iPad only")
        continueAfterFailure = false
        app = XCUIApplication()
        XCUIDevice.shared.orientation = .landscapeLeft
    }

    func el(_ id: String) -> XCUIElement { app.descendants(matching: .any).matching(identifier: id).firstMatch }

    func waitFor(_ t: TimeInterval = 10, _ cond: () -> Bool) -> Bool {
        let end = Date().addingTimeInterval(t)
        while Date() < end { if cond() { return true }; RunLoop.current.run(until: Date().addingTimeInterval(0.2)) }
        return cond()
    }

    /// meadow shown, its first tab (bench) selected.
    func launch() {
        app.launchArguments = ["-YahuiReset", "-appearanceTheme", env["YAHUI_THEME"] ?? "light"]
        app.launchEnvironment["YAHUI_UITEST_DEMO"] = "1"
        app.launch()
        let machines = el("sidebar.tab.machines")
        if !machines.waitForExistence(timeout: 20), app.buttons["Show Sidebar"].exists { app.buttons["Show Sidebar"].tap() }
        if machines.waitForExistence(timeout: 10) { machines.tap() }
        let row = el("home.row.meadow")
        XCTAssertTrue(row.waitForExistence(timeout: 20), "the demo workspace in the sidebar")
        row.tap()
        XCTAssertTrue(capsule.waitForExistence(timeout: 15), "bench's capsule")
        XCTAssertTrue(waitFor(5) { self.capsule.isSelected }, "bench selected")
        sleep(1)
    }

    var capsule: XCUIElement { el("tab.capsule.\(bench)") }

    /// The muted glyphs in `scope` (the whole window by default).
    func glyphs(in scope: XCUIElement? = nil) -> [XCUIElement] {
        (scope ?? app).descendants(matching: .any).matching(NSPredicate(format: "label BEGINSWITH 'Muted'")).allElementsBoundByIndex
            .filter { !$0.frame.isEmpty }
    }

    /// The muted glyph in bench's plate header: on the line of its ••• and before it.
    func headerGlyph() -> XCUIElement? {
        guard let more = more else { return nil }
        let line = more.frame
        return glyphs().first { abs($0.frame.midY - line.midY) < 16 && $0.frame.maxX <= line.minX && !capsule.frame.contains($0.frame) }
    }

    /// bench's plate's ••• (its only plate).
    var more: XCUIElement? {
        app.buttons.matching(NSPredicate(format: "label == 'More'")).allElementsBoundByIndex.first { !$0.frame.isEmpty }
    }

    /// The window's debug state (`pad.debugState`): `last`, the kind of the last command asked for.
    var lastCommand: String {
        let v = el("pad.debugState").value as? String ?? ""
        return v.split(separator: " ").first { $0.hasPrefix("last=") }.map { String($0.dropFirst(5)) } ?? ""
    }

    /// The tab capsule's long-press menu: Mute Tab, and once muted, Unmute Tab (with the glyph and its words).
    func testTheTabMenuMutesTheTab() {
        launch()
        XCTAssertTrue(glyphs(in: capsule).isEmpty, "no glyph before")
        capsule.press(forDuration: 1.0)
        let mute = app.buttons["Mute Tab"]
        XCTAssertTrue(mute.waitForExistence(timeout: 5), "the tab menu's Mute Tab")
        XCTAssertFalse(app.buttons["Unmute Tab"].exists)
        mute.tap()
        XCTAssertTrue(waitFor(5) { self.lastCommand == "tab.mute" }, "tab.mute sent: \(lastCommand)")
        XCTAssertTrue(waitFor(5) { !self.glyphs(in: self.capsule).isEmpty }, "the capsule's muted glyph")
        XCTAssertEqual(glyphs(in: capsule).first?.label, "Muted, Needs you", "the glyph's words")

        capsule.press(forDuration: 1.0)
        let unmute = app.buttons["Unmute Tab"]
        XCTAssertTrue(unmute.waitForExistence(timeout: 5), "the tab menu's Unmute Tab")
        XCTAssertFalse(app.buttons["Mute Tab"].exists, "no Mute Tab while muted")
        unmute.tap()
        XCTAssertTrue(waitFor(5) { self.glyphs(in: self.capsule).isEmpty }, "the glyph went")
    }

    /// The plate header's ••• › Mute Pane: the header's glyph; the menu then says Unmute Pane, which takes it away.
    func testTheMoreMenuMutesThePane() throws {
        launch()
        let more = try XCTUnwrap(self.more, "bench's plate's •••")
        XCTAssertNil(headerGlyph(), "no glyph before")
        more.tap()
        let mute = app.buttons["Mute Pane"]
        XCTAssertTrue(mute.waitForExistence(timeout: 5), "the pane menu's Mute Pane")
        XCTAssertFalse(app.buttons["Unmute Pane"].exists)
        mute.tap()
        XCTAssertTrue(waitFor(5) { self.lastCommand == "terminal.mute" }, "terminal.mute sent: \(lastCommand)")
        XCTAssertTrue(waitFor(5) { self.headerGlyph() != nil }, "the header's muted glyph: \(glyphs().map { $0.frame })")
        XCTAssertEqual(headerGlyph()?.label, "Muted, Needs you", "the glyph's words")
        XCTAssertTrue(glyphs(in: capsule).isEmpty, "the tab is not muted: no capsule glyph")

        more.tap()
        let unmute = app.buttons["Unmute Pane"]
        XCTAssertTrue(unmute.waitForExistence(timeout: 5), "the pane menu's Unmute Pane")
        unmute.tap()
        XCTAssertTrue(waitFor(5) { self.headerGlyph() == nil }, "the glyph went")
    }

    /// A hardware keyboard: ⌃⌘M mutes and unmutes the focused pane, ⌃⇧⌘M the shown tab.
    func testTheKeysMuteThePaneAndTheTab() {
        launch()
        // The simulator drops the first key the runner types after a launch: a key that does nothing.
        app.typeKey(XCUIKeyboardKey.F1, modifierFlags: [])
        app.typeKey("m", modifierFlags: [.control, .command])
        let sent = waitFor(5) { self.lastCommand == "terminal.mute" }
        // Not sent: whether a second press is (a key lost on its way) or not either (the app did not run it).
        var again = ""
        if !sent {
            let state = el("pad.debugState").value as? String ?? ""
            app.typeKey("m", modifierFlags: [.control, .command])
            let second = waitFor(5) { self.lastCommand == "terminal.mute" }
            again = "\(state); a second ⌃⌘M: \(second ? "sent" : "not sent either")"
        }
        XCTAssertTrue(sent, "⌃⌘M: terminal.mute sent: \(again)")
        XCTAssertTrue(waitFor(5) { self.headerGlyph() != nil }, "⌃⌘M: the header's glyph")
        app.typeKey("m", modifierFlags: [.control, .command])
        XCTAssertTrue(waitFor(5) { self.headerGlyph() == nil }, "⌃⌘M again: the glyph went")

        app.typeKey("m", modifierFlags: [.control, .shift, .command])
        XCTAssertTrue(waitFor(5) { self.lastCommand == "tab.mute" }, "⌃⇧⌘M: tab.mute sent: \(lastCommand)")
        XCTAssertTrue(waitFor(5) { !self.glyphs(in: self.capsule).isEmpty }, "⌃⇧⌘M: the capsule's glyph")
        app.typeKey("m", modifierFlags: [.control, .shift, .command])
        XCTAssertTrue(waitFor(5) { self.glyphs(in: self.capsule).isEmpty }, "⌃⇧⌘M again: the glyph went")
    }
}
