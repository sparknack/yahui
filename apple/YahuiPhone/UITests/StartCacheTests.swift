import XCTest

// A start shows what was there last time (01.01 §6.5), on the debug build's made-up fleet (YAHUI_UITEST_DEMO,
// DemoClient). The app is started twice; the second start has YAHUI_UITEST_DEMO_HELD: the demo gives the state the
// client library makes from what it kept (machines without a route, the kept catalogs, discovery not settled) for a
// few seconds, then the live state. Home lists the kept machines at once in their normal look (only the machine
// that was offline last time says so), and the live state takes over without moving a row; a pane screen shows its
// titles and the conversation's kept rows where reading stopped, and this run's snapshot takes over in place
// (YAHUI_SHOTS: start-*.png).

final class StartCacheTests: XCTestCase {
    let env = ProcessInfo.processInfo.environment
    var app: XCUIApplication!
    /// How long the second start shows the kept state.
    let heldSeconds: TimeInterval = 8

    override func setUpWithError() throws {
        continueAfterFailure = false
        app = XCUIApplication()
        app.launchArguments = ["-YahuiReset", "-appearanceTheme", "light"]
        app.launchEnvironment["YAHUI_UITEST_DEMO"] = "1"
    }

    func shot(_ name: String) {
        guard let dir = env["YAHUI_SHOTS"] else { return }
        try? XCUIScreen.main.screenshot().pngRepresentation.write(to: URL(fileURLWithPath: dir).appendingPathComponent(name + ".png"))
    }

    func el(_ id: String) -> XCUIElement { app.descendants(matching: .any).matching(identifier: id).firstMatch }

    /// Home's rows on screen, each with its frame.
    func homeRows() -> [String: CGRect] {
        let rows = app.descendants(matching: .any).matching(NSPredicate(format: "identifier BEGINSWITH 'home.row.'")).allElementsBoundByIndex
        return Dictionary(rows.map { ($0.identifier, $0.frame) }, uniquingKeysWith: { a, _ in a })
    }

    /// The machines whose headers say "Offline" on screen.
    func offline() -> [String] {
        app.descendants(matching: .any).matching(NSPredicate(format: "identifier BEGINSWITH 'home.section.' AND label CONTAINS 'Offline'"))
            .allElementsBoundByIndex.map { String($0.identifier.dropFirst("home.section.".count)) }
    }

    /// The second start, the app left on Home's Machines tab: the kept state at once.
    func startAgain() -> Date {
        app.terminate()
        app.launchArguments = ["-appearanceTheme", "light"]
        app.launchEnvironment["YAHUI_UITEST_DEMO_HELD"] = String(Int(heldSeconds))
        let started = Date()
        app.launch()
        return started
    }

    func test1HomeAtTheSecondStart() throws {
        app.launch()
        app.showHomeTab("Machines")
        XCTAssertTrue(el("home.row.kingfish").waitForExistence(timeout: 15), "the first start's Machines tab")
        let before = homeRows()
        shot("start-0-home-first")

        let started = startAgain()
        if !el("home.row.kingfish").waitForExistence(timeout: 3) { app.showHomeTab("Machines") }
        XCTAssertTrue(el("home.row.kingfish").waitForExistence(timeout: 3), "the kept rows at once")
        shot("start-1-home-held")
        let held = homeRows()
        let heldOffline = offline()
        XCTAssertLessThan(Date().timeIntervalSince(started), heldSeconds, "looked at before the hub answered")
        XCTAssertEqual(Set(held.keys), Set(before.keys), "the rows of last time")
        XCTAssertFalse(heldOffline.contains("studio") || heldOffline.contains("build-box"),
                       "a machine whose first connection is under way is not offline: \(heldOffline)")

        // The hub answers: the live state, every row where it was.
        RunLoop.current.run(until: started.addingTimeInterval(heldSeconds + 3))
        shot("start-2-home-live")
        XCTAssertEqual(homeRows(), held, "the rows stay where they are")
        XCTAssertEqual(offline(), heldOffline)
    }

    /// The ZeroKit chat's reading as the DEBUG build exposes it (`key=value`: `top` the row at the top and the offset
    /// into it, `follow` 1 while following the bottom).
    func chatState() -> [String: String] {
        let e = el("pane.chat.zerokit.state")
        XCTAssertTrue(e.waitForExistence(timeout: 5), "the chat's state")
        var d: [String: String] = [:]
        for part in (e.value as? String ?? "").split(separator: " ") {
            let kv = part.split(separator: "=", maxSplits: 1)
            if kv.count == 2 { d[String(kv[0])] = String(kv[1]) }
        }
        return d
    }

    /// A `top` reading's row and its offset (`row@offset`).
    static func row(_ top: String?) -> String? { top?.split(separator: "@").first.map(String.init) }
    static func offset(_ top: String?) -> Double { top?.split(separator: "@").last.flatMap { Double($0) } ?? .nan }

    /// The second start on a pane screen (the stack kept from the last run): the tab's title and the conversation's
    /// kept rows at once, where reading stopped, the message box as for a machine not connected; then this run's
    /// snapshot takes over in place (the answer that came meanwhile below, the reading place where it was).
    func paneScreenTwice(theme: String) {
        app.launchArguments = ["-YahuiReset", "-appearanceTheme", theme]
        app.launchEnvironment["YAHUI_UITEST_DEMO_LONG"] = "1"
        app.launch()
        app.showHomeTab("Settings")
        XCTAssertTrue(el("settings.appearance").waitForExistence(timeout: 10), "Settings › Appearance")
        el("settings.appearance").tap()
        XCTAssertTrue(app.buttons["ZeroKit"].waitForExistence(timeout: 5), "the ZeroKit segment")
        app.buttons["ZeroKit"].tap()
        app.navigationBars.buttons.element(boundBy: 0).tap()
        app.showHomeTab("Machines")
        XCTAssertTrue(el("home.row.kingfish").waitForExistence(timeout: 15), "kingfish on build-box")
        el("home.row.kingfish").tap()
        let chat = el("pane.chat.zerokit")
        XCTAssertTrue(chat.waitForExistence(timeout: 15), "the ZeroKit chat")
        // Read further up: away from the bottom, so the place is a row.
        chat.swipeDown()
        sleep(3)
        let first = chatState()
        XCTAssertEqual(first["follow"], "0", "reading above the bottom: \(first)")
        shot("start-3-pane-first-\(theme)")

        app.terminate()
        app.launchArguments = ["-appearanceTheme", theme]
        app.launchEnvironment["YAHUI_UITEST_DEMO_HELD"] = String(Int(heldSeconds))
        let started = Date()
        app.launch()
        XCTAssertTrue(chat.waitForExistence(timeout: 4), "the pane screen's chat at once")
        XCTAssertTrue(el("pane.tabCapsule").waitForExistence(timeout: 2), "the tab's title from the kept catalog")
        shot("start-4-pane-held-\(theme)")
        let held = chatState()
        XCTAssertLessThan(Date().timeIntervalSince(started), heldSeconds, "looked at before this run's snapshot")
        // The place is kept in whole points (the reading position's format): the same row, within a point.
        XCTAssertEqual(Self.row(held["top"]), Self.row(first["top"]), "where reading stopped: \(held)")
        XCTAssertLessThanOrEqual(abs(Self.offset(held["top"]) - Self.offset(first["top"])), 1, "where reading stopped: \(held)")
        XCTAssertEqual(held["follow"], "0")
        XCTAssertTrue(el("composer.box").exists, "the message box")

        RunLoop.current.run(until: started.addingTimeInterval(heldSeconds + 3))
        shot("start-5-pane-live-\(theme)")
        let live = chatState()
        XCTAssertEqual(live["top"], held["top"], "the reading place holds when this run's snapshot takes over: \(live)")
        XCTAssertEqual(live["follow"], "0")
    }

    func test2PaneScreenAtTheSecondStart() { paneScreenTwice(theme: "light") }

    func test3PaneScreenAtTheSecondStartDark() { paneScreenTwice(theme: "dark") }
}
