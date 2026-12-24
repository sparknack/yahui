import UIKit
import XCTest

// The iPad's pinch on a plate, on the debug build's made-up fleet (YAHUI_UITEST_DEMO, DemoClient: no hub),
// workspace meadow, the sidebar hidden: notes is a shell plate (its terminal view ended: a placeholder) and a
// chat plate; deploy has one pane. Two fingers spreading on a plate maximize it (the demo has no Herdr zoom:
// this window's maximize), pinching in on it restores the layout, a small pinch leaves it, a one-pane tab
// ignores the pinch, and afterwards a finger still scrolls the transcript and a long press on a header still
// carries the plate. YAHUI_FRAMES: screenshots there; YAHUI_THEME picks light or dark.

final class PadPinchTests: XCTestCase {
    let env = ProcessInfo.processInfo.environment
    var app: XCUIApplication!

    override func setUpWithError() throws {
        try XCTSkipIf(UIDevice.current.userInterfaceIdiom != .pad, "iPad only")
        continueAfterFailure = false
        app = XCUIApplication()
        XCUIDevice.shared.orientation = .landscapeLeft
    }

    func el(_ id: String) -> XCUIElement { app.descendants(matching: .any).matching(identifier: id).firstMatch }
    func text(_ label: String) -> XCUIElement {
        app.descendants(matching: .any).matching(NSPredicate(format: "label == %@", label)).firstMatch
    }
    var win: CGRect { app.windows.firstMatch.frame }
    func at(_ x: CGFloat, _ y: CGFloat) -> XCUICoordinate {
        app.windows.firstMatch.coordinate(withNormalizedOffset: .zero).withOffset(CGVector(dx: x, dy: y))
    }
    func waitFor(_ t: TimeInterval = 10, _ cond: () -> Bool) -> Bool {
        let end = Date().addingTimeInterval(t)
        while Date() < end { if cond() { return true }; RunLoop.current.run(until: Date().addingTimeInterval(0.2)) }
        return cond()
    }

    /// The screen into `$YAHUI_FRAMES/<name>.png`.
    func shot(_ name: String) {
        guard let dir = env["YAHUI_FRAMES"] else { return }
        try? XCUIScreen.main.screenshot().pngRepresentation.write(to: URL(fileURLWithPath: dir).appendingPathComponent(name + ".png"))
    }

    /// meadow's `tab` shown, the sidebar hidden.
    func open(_ tab: String) {
        app.launchArguments = ["-YahuiReset", "-appearanceTheme", env["YAHUI_THEME"] ?? "light"]
        app.launchEnvironment["YAHUI_UITEST_DEMO"] = "1"
        app.launch()
        let machines = el("sidebar.tab.machines")
        if !machines.waitForExistence(timeout: 20), app.buttons["Show Sidebar"].exists { app.buttons["Show Sidebar"].tap() }
        if machines.waitForExistence(timeout: 10) { machines.tap() }
        XCTAssertTrue(el("home.row.meadow").waitForExistence(timeout: 20), "the demo workspace in the sidebar")
        el("home.row.meadow").tap()
        XCTAssertTrue(text(tab).waitForExistence(timeout: 15), "meadow's tabs")
        text(tab).tap()
        let toggle = app.buttons.matching(NSPredicate(format: "label == 'Hide Sidebar' OR label == 'Show Sidebar'")).firstMatch
        if toggle.waitForExistence(timeout: 5), toggle.label == "Hide Sidebar" { toggle.tap() }
        sleep(2)
    }

    /// notes shown: its chat plate (on the right), its terminal plate's placeholder (on the left) and the grid's frame.
    func notes() -> (web: XCUIElement, terminal: XCUIElement, grid: CGRect) {
        open("notes")
        let web = app.webViews.firstMatch
        XCTAssertTrue(web.waitForExistence(timeout: 20), "notes' chat plate")
        let terminal = el("terminal.placeholder")
        XCTAssertTrue(terminal.waitForExistence(timeout: 20), "notes' terminal plate (its ended view)")
        sleep(1)
        let grid = CGRect(x: win.minX, y: web.frame.minY, width: win.width, height: web.frame.height)
        XCTAssertGreaterThan(web.frame.midX, grid.midX, "the chat plate is on the right: \(web.frame)")
        XCTAssertLessThan(terminal.frame.midX, grid.midX, "the terminal plate is on the left: \(terminal.frame)")
        return (web, terminal, grid)
    }

    /// The chat plate fills the grid's width (maximized).
    func fills(_ e: XCUIElement, _ grid: CGRect) -> Bool { e.exists && e.frame.width > grid.width * 0.85 }

    // MARK: -

    /// Two fingers spreading on the chat plate maximize it: the terminal plate goes, the page fills the grid.
    /// Pinching in on it restores the layout, the chat plate where it was.
    func testPinchOutMaximizesAChatPlateAndPinchInRestoresIt() throws {
        let (web, terminal, grid) = notes()
        let before = web.frame
        web.pinch(withScale: 3, velocity: 2)
        XCTAssertTrue(waitFor(5) { !terminal.exists && self.fills(web, grid) }, "maximized: the chat plate alone: \(web.frame)")
        shot("pinch-chat-maximized")
        web.pinch(withScale: 0.35, velocity: -2)
        // Back where it was once the plate has come to rest (its page is scaled while it shrinks).
        XCTAssertTrue(waitFor(5) {
            terminal.exists && web.exists && abs(web.frame.minX - before.minX) < 2 && abs(web.frame.width - before.width) < 2
        }, "restored, back where it was: \(web.frame) \(before)")
        shot("pinch-chat-restored")
    }

    /// The same on the terminal plate (its placeholder takes the pinch on its whole surface).
    func testPinchOutMaximizesATerminalPlateAndPinchInRestoresIt() throws {
        let (web, terminal, grid) = notes()
        let before = web.frame
        terminal.pinch(withScale: 3, velocity: 2)
        XCTAssertTrue(waitFor(5) { !web.exists }, "maximized: the chat plate is not shown")
        XCTAssertTrue(waitFor(5) { abs(terminal.frame.midX - grid.midX) < 40 }, "the terminal plate alone: \(terminal.frame)")
        shot("pinch-terminal-maximized")
        terminal.pinch(withScale: 0.35, velocity: -2)
        XCTAssertTrue(waitFor(5) { web.exists }, "restored: the chat plate is back")
        XCTAssertEqual(web.frame.minX, before.minX, accuracy: 2, "the layout as it was: \(web.frame) \(before)")
        XCTAssertEqual(web.frame.width, before.width, accuracy: 2)
        XCTAssertLessThan(terminal.frame.midX, grid.midX, "the terminal plate back on the left: \(terminal.frame)")
    }

    /// A small slow pinch goes back: the layout stays.
    func testASmallPinchLeavesTheLayout() throws {
        let (web, terminal, _) = notes()
        let before = web.frame
        web.pinch(withScale: 1.15, velocity: 0.3)
        sleep(2)
        XCTAssertTrue(terminal.exists && web.exists, "both plates still shown")
        XCTAssertEqual(web.frame.minX, before.minX, accuracy: 2, "the chat plate where it was: \(web.frame) \(before)")
        XCTAssertEqual(web.frame.width, before.width, accuracy: 2)
    }

    /// deploy has one pane: it has no Maximize, and the pinch does nothing.
    func testAOnePaneTabIgnoresThePinch() throws {
        let (web, _, _) = notes()
        text("deploy").tap()
        XCTAssertTrue(waitFor(8) { !web.exists }, "deploy shown")
        let plate = el("terminal.placeholder")
        XCTAssertTrue(plate.waitForExistence(timeout: 10), "deploy's plate")
        sleep(1)
        let before = plate.frame
        plate.pinch(withScale: 3, velocity: 2)
        sleep(1)
        XCTAssertEqual(plate.frame.midX, before.midX, accuracy: 2, "the plate as it was: \(plate.frame) \(before)")
        XCTAssertEqual(plate.frame.midY, before.midY, accuracy: 2)
        plate.pinch(withScale: 0.35, velocity: -2)
        sleep(1)
        XCTAssertEqual(plate.frame.midX, before.midX, accuracy: 2, "and after a pinch in: \(plate.frame)")
    }

    /// After a pinch out and back, one finger still scrolls the transcript: a message of forty lines makes it
    /// taller than the plate, and a swipe down brings the conversation's first message down.
    func testTheTranscriptStillScrollsAfterAPinch() throws {
        let (web, terminal, grid) = notes()
        let field = el("composer.field")
        XCTAssertTrue(field.waitForExistence(timeout: 10), "the chat plate's message box")
        field.tap()
        XCTAssertTrue(waitFor(10) { self.app.keyboardShown }, "the keyboard")
        field.typeText((1...40).map { "row \($0)" }.joined(separator: "\n"))
        el("composer.send").tap()
        let hide = app.keyboards.buttons.matching(NSPredicate(format: "label CONTAINS[c] 'hide keyboard' OR label CONTAINS[c] 'dismiss'")).firstMatch
        if hide.exists { hide.tap() }
        sleep(1)
        // Over twenty lines the bubble shows its first eight and Show all (render.js, USER_LONG_LINES).
        let all = web.descendants(matching: .any).matching(NSPredicate(format: "label == 'Show all 40 lines'")).firstMatch
        if all.waitForExistence(timeout: 20) { all.tap() }
        XCTAssertTrue(web.staticTexts.matching(NSPredicate(format: "label CONTAINS 'row 40'")).firstMatch.waitForExistence(timeout: 20),
                      "the long message in the transcript")
        web.pinch(withScale: 3, velocity: 2)
        XCTAssertTrue(waitFor(5) { !terminal.exists && self.fills(web, grid) }, "maximized")
        web.pinch(withScale: 0.35, velocity: -2)
        XCTAssertTrue(waitFor(5) { terminal.exists }, "restored")
        sleep(1)
        let first = web.staticTexts.matching(NSPredicate(format: "label BEGINSWITH 'Why does the index build'")).firstMatch
        XCTAssertTrue(first.waitForExistence(timeout: 5), "the conversation's first message")
        web.swipeUp()
        sleep(1)
        let y = first.frame.minY
        web.swipeDown()
        XCTAssertTrue(waitFor(5) { first.frame.minY > y + 40 }, "a swipe down scrolls the transcript: \(y) → \(first.frame.minY)")
        shot("pinch-transcript-scrolled")
    }

    /// After a pinch out and back, a long press on the chat plate's header still carries the plate: dropped on
    /// the left half it swaps with the terminal plate.
    func testTheHeaderDragStillSwapsAfterAPinch() throws {
        let (web, terminal, grid) = notes()
        web.pinch(withScale: 3, velocity: 2)
        XCTAssertTrue(waitFor(5) { !terminal.exists && self.fills(web, grid) }, "maximized")
        web.pinch(withScale: 0.35, velocity: -2)
        XCTAssertTrue(waitFor(5) { terminal.exists && web.frame.width < grid.width * 0.7 }, "restored")
        sleep(1)
        let right = at(grid.minX + grid.width * 3 / 4, grid.minY - 22), left = at(grid.minX + grid.width / 4, grid.midY)
        right.press(forDuration: 1.2, thenDragTo: left, withVelocity: XCUIGestureVelocity(400), thenHoldForDuration: 1.0)
        XCTAssertTrue(waitFor(8) { web.exists && web.frame.midX < grid.midX }, "the drag swaps: \(web.frame)")
        XCTAssertFalse(el("drop.glass").exists, "nothing left carried")
    }
}
