import XCTest

// A start shows what was there last time (01.01 §6.5), on the debug build's made-up fleet (YAHUI_UITEST_DEMO,
// DemoClient). The app is started twice; the second start has YAHUI_UITEST_DEMO_HELD: the demo gives the state the
// client library makes from what it kept (machines without a route, the kept catalogs, discovery not settled) for a
// few seconds, then the live state. Home lists the kept machines at once in their normal look (only the machine
// that was offline last time says so), and the live state takes over without moving a row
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

    /// The sections' "… is offline" footers on screen.
    func offline() -> [String] {
        app.staticTexts.matching(NSPredicate(format: "label ENDSWITH ' is offline'")).allElementsBoundByIndex.map { $0.label }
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
        XCTAssertFalse(heldOffline.contains("studio is offline") || heldOffline.contains("build-box is offline"),
                       "a machine whose first connection is under way is not offline: \(heldOffline)")

        // The hub answers: the live state, every row where it was.
        RunLoop.current.run(until: started.addingTimeInterval(heldSeconds + 3))
        shot("start-2-home-live")
        XCTAssertEqual(homeRows(), held, "the rows stay where they are")
        XCTAssertEqual(offline(), heldOffline)
    }
}
