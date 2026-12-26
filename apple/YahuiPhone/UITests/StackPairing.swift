import XCTest

// A test that launches with -YahuiReset for fresh preferences, not for the stack (the made-up fleet, the
// pairing sheet): the reset clears the kept pairing too. On a run with the e2e stack's invite (YAHUI_INVITE)
// the tests after it expect the app paired, as PadFlowTests.test1 pairs it. Shared by the iPad flows.
extension XCTestCase {
    /// On a run with the stack's invite, from the test's tearDown: the app launched again and paired with that
    /// invite as test1 pairs it (a pasted hub credential is kept at once and the sheet closes). `prepare` runs
    /// after the launch (the window back to the full screen: the not-paired window offers the invite there).
    /// The invite is never logged.
    func pairAgain(_ app: XCUIApplication, prepare: () -> Void) {
        guard let path = ProcessInfo.processInfo.environment["YAHUI_INVITE"], FileManager.default.fileExists(atPath: path) else { return }
        let el = { (id: String) in app.descendants(matching: .any).matching(identifier: id).firstMatch }
        app.launchArguments = []
        app.launchEnvironment["YAHUI_UITEST_DEMO"] = nil
        app.launchEnvironment["YAHUI_UITEST_DEMO_CHATS"] = nil
        XCUIDevice.shared.orientation = .landscapeLeft
        app.launch()
        prepare()
        let open = app.buttons["Open Invite…"]
        XCTAssertTrue(open.waitForExistence(timeout: 20), "paired again: the not-paired window offers the invite")
        open.tap()
        let field = el("pair.field")
        // The window may still be settling after the launch: tap again once.
        if !field.waitForExistence(timeout: 8), open.exists { open.tap() }
        XCTAssertTrue(field.waitForExistence(timeout: 10), "paired again: the pairing form")
        guard let invite = try? String(contentsOfFile: path, encoding: .utf8) else { return XCTFail("paired again: the invite file") }
        UIPasteboard.general.string = invite
        if el("pair.paste").exists { el("pair.paste").tap() }
        // The pasted text lands a moment after the tap: typed only when it did not.
        let filled = Date().addingTimeInterval(3)
        while !((field.value as? String ?? "").contains("gateway_id")), Date() < filled { RunLoop.current.run(until: Date().addingTimeInterval(0.25)) }
        if !((field.value as? String ?? "").contains("gateway_id")) { field.tap(); field.typeText(invite) }
        el("pair.submit").tap()
        let end = Date().addingTimeInterval(10)
        while field.exists, Date() < end { RunLoop.current.run(until: Date().addingTimeInterval(0.25)) }
        XCTAssertFalse(field.exists, "paired again: the invite kept, the sheet closed")
        // The reset test's window state outlives the launch: a sidebar it hid stays hidden, and with no workspace
        // chosen the window then offers Show Sidebar twice (the toolbar's and the empty window's). Shown, as
        // test1's pairing leaves it.
        let allChip = el("sidebar.tab.all")
        if !allChip.waitForExistence(timeout: 10) {
            let show = app.buttons["Show Sidebar"].firstMatch
            if show.exists { show.tap() }
            XCTAssertTrue(allChip.waitForExistence(timeout: 20), "paired again: the sidebar shown")
        }
    }
}
