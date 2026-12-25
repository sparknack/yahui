import XCTest

// Home's tab bar: All, Needs you, Projects (while projects are grouped across machines), Machines, Groups (with a
// group); Settings the gear at the top trailing corner of the lists (the iPad: in the sidebar's foot); each list's
// search field. Shared by the flows.
extension XCUIApplication {
    /// The tab bar's button of tab `name` ("All", "Needs you", "Projects", "Machines", "Groups"); "Settings": the lists'
    /// gear (the iPad sidebar's).
    func homeTabButton(_ name: String) -> XCUIElement {
        if name == "Settings" {
            let gear = descendants(matching: .any).matching(identifier: "home.settings").firstMatch
            return gear.exists ? gear : descendants(matching: .any).matching(identifier: "sidebar.settings").firstMatch
        }
        let inBar = tabBars.buttons[name]
        return inBar.exists ? inBar : buttons.matching(NSPredicate(format: "label == %@", name)).firstMatch
    }

    /// Settings' sheet over Home, closed by its Done (another tab is shown from under it).
    func closeSettings() {
        let done = descendants(matching: .any).matching(identifier: "settings.done").firstMatch
        guard done.exists else { return }
        done.tap()
        _ = done.waitForNonExistence(timeout: 5)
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

    /// Shows Home's tab `name` (a pane screen open in it stays open). Needs you (named Recent while it lists
    /// that) puts its column (Needs you, Recent) up over its list, as Groups does: a tap beside it takes it
    /// down, the list unchanged.
    func showHomeTab(_ name: String, _ timeout: TimeInterval = 15) {
        if name != "Settings" { closeSettings() }
        let end = Date().addingTimeInterval(timeout)
        while !homeTabButton(name).exists && Date() < end { RunLoop.current.run(until: Date().addingTimeInterval(0.25)) }
        homeTabButton(name).tap()
        guard name == "Needs you" || name == "Recent" else { return }
        let column = descendants(matching: .any).matching(identifier: "needs.picker").firstMatch
        guard column.waitForExistence(timeout: 2) else { return }
        coordinate(withNormalizedOffset: CGVector(dx: 0.75, dy: 0.25)).tap()
        XCTAssertTrue(column.waitForNonExistence(timeout: 5), "the Needs you column after a tap beside it")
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
