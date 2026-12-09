import XCTest

// Home's tab bar: Needs you, Projects, Machines, Groups (with a group) in the capsule, and Settings
// detached at the trailing end; each list's search field. Shared by the flows.
extension XCUIApplication {
    /// The tab bar's button of tab `name` ("Needs you", "Projects", "Machines", "Groups", "Settings").
    func homeTabButton(_ name: String) -> XCUIElement {
        let inBar = tabBars.buttons[name]
        return inBar.exists ? inBar : buttons.matching(NSPredicate(format: "label == %@", name)).firstMatch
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
}
