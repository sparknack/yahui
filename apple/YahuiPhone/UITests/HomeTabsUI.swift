import XCTest

// Home's tab bar: Needs you, Projects (while projects are grouped across machines), Machines, Groups (with a group) in the capsule, and Settings
// detached at the trailing end; each list's search field. Shared by the flows.
extension XCUIApplication {
    /// The tab bar's button of tab `name` ("Needs you", "Projects", "Machines", "Groups", "Settings").
    func homeTabButton(_ name: String) -> XCUIElement {
        let inBar = tabBars.buttons[name]
        return inBar.exists ? inBar : buttons.matching(NSPredicate(format: "label == %@", name)).firstMatch
    }

    /// The number tab `name`'s button says after its name, as VoiceOver reads it (its value, else its label): the
    /// badge's count; nil without one.
    func homeTabBadge(_ name: String) -> Int? {
        let b = homeTabButton(name)
        guard b.exists else { return nil }
        for s in [b.value as? String ?? "", b.label] {
            if let n = s.split(whereSeparator: { !$0.isNumber }).first.flatMap({ Int($0) }) { return n }
        }
        return nil
    }

    /// What tab `name`'s button says, its label and value (for a failure's message).
    func homeTabSays(_ name: String) -> String {
        let b = homeTabButton(name)
        return b.exists ? "\"\(b.label)\", value \"\(b.value as? String ?? "")\"" : "no \(name) tab"
    }

    /// Shows Home's tab `name` (a pane screen open in it stays open).
    func showHomeTab(_ name: String, _ timeout: TimeInterval = 15) {
        let end = Date().addingTimeInterval(timeout)
        while !homeTabButton(name).exists && Date() < end { RunLoop.current.run(until: Date().addingTimeInterval(0.25)) }
        homeTabButton(name).tap()
    }

    /// The shown list's search field, pulled down from under the navigation bar when it is not shown.
    func homeSearchField() -> XCUIElement {
        let field = searchFields.firstMatch
        if !(field.exists && field.isHittable) {
            let list = collectionViews.firstMatch.exists ? collectionViews.firstMatch : tables.firstMatch
            list.swipeDown()
        }
        return field
    }

    /// The tab bar is on screen (Home, not a pane screen).
    var onHome: Bool { homeTabButton("Machines").exists }

    /// Settings › Appearance › Group matching projects across machines set to `on`, then back on the Settings list.
    /// The Projects tab is shown only while it is on (off in a reset app).
    func setGroupProjects(_ on: Bool) {
        let el = { (id: String) in self.descendants(matching: .any).matching(identifier: id).firstMatch }
        showHomeTab("Settings")
        let appearance = el("settings.appearance")
        XCTAssertTrue(appearance.waitForExistence(timeout: 10), "missing Settings › Appearance")
        appearance.tap()
        // The list makes its rows as they scroll in: the switch is the last row and can start below the screen.
        let toggle = el("settings.groupProjects")
        for _ in 0..<6 where !toggle.waitForExistence(timeout: 1) || !toggle.isHittable { swipeUp() }
        XCTAssertTrue(toggle.waitForExistence(timeout: 5), "missing Group matching projects across machines")
        let want = on ? "1" : "0"
        if (toggle.value as? String) != want {
            if toggle.switches.firstMatch.exists { toggle.switches.firstMatch.tap() } else { toggle.tap() }
        }
        let end = Date().addingTimeInterval(5)
        while (toggle.value as? String) != want && Date() < end { RunLoop.current.run(until: Date().addingTimeInterval(0.25)) }
        XCTAssertEqual(toggle.value as? String, want, "Group matching projects across machines \(on ? "on" : "off")")
        navigationBars.buttons.element(boundBy: 0).tap()
        XCTAssertTrue(el("settings.machines").waitForExistence(timeout: 5), "missing back in Settings")
    }
}
