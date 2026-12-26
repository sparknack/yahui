import UIKit
import XCTest

// Home's one search field on the debug build's made-up fleet (YAHUI_UITEST_DEMO, DemoClient and its search, no hub):
// typed on one tab, every tab lists the same hits from everything; a tab's hit opens that tab; a machine word with an
// agent word finds that agent on that machine; a machine's hit shows All at it; cleared, the tab's own
// list. iPad: the sidebar card's field, the Search command (⇧⌘F) and the keyboard's ↓ ↑ Return ⌘. (Esc). Screenshots of the
// results (YAHUI_SHOTS: search-*.png).

final class HomeSearchUITests: XCTestCase {
    let env = ProcessInfo.processInfo.environment
    var app: XCUIApplication!

    override func setUpWithError() throws {
        continueAfterFailure = false
        app = XCUIApplication()
    }

    func launch(dark: Bool = false) {
        app.launchArguments = ["-YahuiReset", "-appearanceTheme", dark ? "dark" : "light"]
        app.launchEnvironment["YAHUI_UITEST_DEMO"] = "1"
        app.launch()
    }

    func shot(_ name: String) {
        guard let dir = env["YAHUI_SHOTS"] else { return }
        try? XCUIScreen.main.screenshot().pngRepresentation.write(to: URL(fileURLWithPath: dir).appendingPathComponent(name + ".png"))
    }

    func el(_ id: String) -> XCUIElement { app.descendants(matching: .any).matching(identifier: id).firstMatch }
    func hits(_ prefix: String = "") -> XCUIElementQuery {
        app.descendants(matching: .any).matching(NSPredicate(format: "identifier BEGINSWITH %@", "home.hit." + prefix))
    }
    func text(_ s: String) -> XCUIElement { app.staticTexts.matching(NSPredicate(format: "label ==[c] %@", s)).firstMatch }

    @discardableResult
    func wait(_ e: XCUIElement, _ t: TimeInterval = 15, _ what: String = "") -> XCUIElement {
        XCTAssertTrue(e.waitForExistence(timeout: t), "missing \(what.isEmpty ? e.description : what)")
        return e
    }

    func waitFor(_ t: TimeInterval = 10, _ cond: () -> Bool) -> Bool {
        let end = Date().addingTimeInterval(t)
        while Date() < end { if cond() { return true }; RunLoop.current.run(until: Date().addingTimeInterval(0.2)) }
        return cond()
    }

    /// The field emptied by its clear button, found by its label: the field's other button is the dictation key, whose
    /// tap opens the system's dictation prompt over the app.
    func clear(_ field: XCUIElement) {
        let button = field.buttons.matching(NSPredicate(format: "label ==[c] 'Clear text'")).firstMatch
        if button.exists { button.tap() } else { field.typeText(String(repeating: XCUIKeyboardKey.delete.rawValue, count: 20)) }
    }

    /// The field has the keyboard (a software keyboard or the hardware one).
    func focused(_ field: XCUIElement) -> Bool { (field.value(forKey: "hasKeyboardFocus") as? Bool) == true }

    /// iPhone: one text for every tab, the hits of everything, each kind opened as the home's rows open, light and dark.
    func test1OneTextSearchesEverything() throws {
        try XCTSkipIf(UIDevice.current.userInterfaceIdiom == .pad, "iPhone only")
        launch()
        app.setGroupProjects(true)
        app.showHomeTab("All")
        let field = app.homeSearchField()
        XCTAssertTrue(field.waitForExistence(timeout: 5), "the search field")
        XCTAssertEqual(field.placeholderValue, "Search everything")
        field.tap()
        field.typeText("bench")
        // A tab's label on All: the tab, on its machine and workspace (All lists no tab).
        let tab = wait(el("home.hit.studio/meadow/bench"), 5, "meadow's bench tab")
        shot("search-1-all-light")
        // The keyboard put away by its search key (the text stays): a software keyboard covers the tab bar, and with a
        // hardware keyboard the system's dictation bar sits over the tab bar's trailing tabs while the field has the
        // keyboard. Without a software keyboard the search key is a typed Return.
        let searchKey = app.keyboards.buttons.matching(NSPredicate(format: "label ==[c] 'search'")).firstMatch
        if searchKey.exists { searchKey.tap() } else { field.typeText("\n") }
        XCTAssertTrue(waitFor(5) { !self.app.keyboardShown && !self.focused(field) }, "the search key: the keyboard away")
        XCTAssertTrue(tab.isHittable, "the hits stay")
        for name in ["Recent", "Needs you"] {
            app.showHomeTab(name)
            XCTAssertTrue(el("home.hit.studio/meadow/bench").waitForExistence(timeout: 5), "\(name): the same hit")
            XCTAssertEqual(app.searchFields.firstMatch.value as? String, "bench", "\(name): the same text")
        }
        app.showHomeTab("All")
        // The tab's hit opens its workspace on that tab.
        tab.tap()
        let capsule = wait(el("pane.tabCapsule"), 10, "meadow's pane screen")
        XCTAssertEqual(capsule.value as? String, "bench", "on the bench tab")
        el("pane.back").tap()
        XCTAssertTrue(el("home.hit.studio/meadow/bench").waitForExistence(timeout: 5), "Back: the hits again")

        // A machine word and an agent word: that agent on that machine only.
        let again = app.searchFields.firstMatch
        again.tap()
        clear(again)
        again.typeText("build claude")
        XCTAssertTrue(hits("build-box/kingfish/").firstMatch.waitForExistence(timeout: 5), "kingfish's Claude on build-box")
        XCTAssertEqual(hits("studio/").count, 0, "nothing of studio's")
        XCTAssertEqual(hits().count, hits("build-box/").count, "only build-box's")
        shot("search-2-machine-and-agent-light")

        // A machine's hit: All at it, the text gone.
        clear(again)
        again.typeText("pi-lab")
        wait(el("home.hit.pi-lab"), 5, "the machine").tap()
        XCTAssertTrue(waitFor(5) { !self.app.searchFields.firstMatch.exists || (self.app.searchFields.firstMatch.value as? String ?? "").isEmpty
                                   || self.app.searchFields.firstMatch.value as? String == "Search everything" },
                      "the text cleared")
        XCTAssertTrue(waitFor(5) { self.text("pi-lab").isHittable }, "All at pi-lab")
        XCTAssertTrue(waitFor(5) { self.app.tabBars.buttons["All"].isSelected }, "All shown")
        shot("search-3-machine-opened-light")
        XCTAssertTrue(el("home.row.meadow").exists || el("home.row.sensors").exists, "the tab's own list")

        // Cleared: the tab's own list.
        let f = app.homeSearchField()
        f.tap()
        f.typeText("meadow")
        wait(el("home.hit.studio/meadow"), 5, "the workspace")
        clear(f)
        XCTAssertTrue(waitFor(5) { self.hits().count == 0 }, "no hits without text")
        XCTAssertTrue(el("home.row.meadow").waitForExistence(timeout: 5) || el("home.row.sensors").exists, "the All list again")

        // A part of a title: its match emphasised in the first line.
        f.typeText("compa")
        wait(el("home.hit.studio/meadow/bench/Compaction"), 5, "the Compaction agent")
        shot("search-9-partial-light")
        app.terminate()

        launch(dark: true)
        let d = app.homeSearchField()
        XCTAssertTrue(d.waitForExistence(timeout: 5))
        d.tap()
        d.typeText("build claude")
        XCTAssertTrue(hits("build-box/").firstMatch.waitForExistence(timeout: 5))
        shot("search-4-machine-and-agent-dark")
        clear(d)
        d.typeText("bench")
        wait(el("home.hit.studio/meadow/bench"), 5)
        shot("search-5-tab-dark")
        clear(d)
        d.typeText("compa")
        wait(el("home.hit.studio/meadow/bench/Compaction"), 5, "the Compaction agent")
        shot("search-10-partial-dark")
        app.terminate()
    }

    /// ⌘., iPadOS's Esc: the test runner's Esc never reaches the app in the Simulator (nor the system's dialogs,
    /// see PadDialogsTests), so the field's Esc is asserted through ⌘., which the app takes as the same key.
    func escape() { app.typeKey(".", modifierFlags: .command) }
    func key(_ k: XCUIKeyboardKey) { app.typeKey(k, modifierFlags: []) }
    /// The keyboard's search key (the field's submit). The runner's hardware Return reaches the app in no form in the
    /// Simulator (no press, no key command, no submit): a person checks Return on a hardware keyboard by hand.
    func submit() { app.typeText("\n") }
    /// The highlighted hit's identifier; nil when no hit reports selected. One snapshot: an element's properties read
    /// one by one query the app again each, and the list loads its rows again as the highlight moves, so a hit that
    /// existed for the first read can be gone for the next (a failure the test cannot catch).
    func litId() -> String? {
        let lit = hits().matching(NSPredicate(format: "selected == true")).firstMatch
        // UI tests run on the main thread; the snapshot is read there.
        return MainActor.assumeIsolated { try? lit.snapshot().identifier }
    }

    /// Every hit the app reports, from one snapshot: identifier, selected, frame (for failure messages).
    func hitDump() -> String {
        let a: XCUIApplication = app
        return MainActor.assumeIsolated {
            guard let root = try? a.snapshot() else { return "no snapshot" }
            var out: [String] = []
            var queue = [root]
            while !queue.isEmpty {
                let s = queue.removeFirst()
                if s.identifier.hasPrefix("home.hit.") {
                    out.append("\(s.identifier.dropFirst("home.hit.".count)) sel=\(s.isSelected) y=\(Int(s.frame.minY))-\(Int(s.frame.maxY))")
                }
                queue += s.children
            }
            return out.joined(separator: "; ")
        }
    }

    /// iPad: the sidebar card's field (one text for its lists), ⇧⌘F puts the keyboard in it, ↓ ↑ move the highlight
    /// (stopping at the ends, the highlighted row kept on screen), the search key opens the highlighted hit in the window
    /// (the first when none was moved to), Esc clears the text, then leaves the field.
    func test2PadSidebarSearch() throws {
        try XCTSkipIf(UIDevice.current.userInterfaceIdiom != .pad, "iPad only")
        XCUIDevice.shared.orientation = .landscapeLeft
        launch()
        wait(app.descendants(matching: .any).matching(identifier: "sidebar.tab.all").firstMatch, 15, "the sidebar's tabs").tap()
        wait(el("home.row.meadow"), 10, "the All list")
        // A workspace with a hue is led by its colour block, one without by the folder (`SidebarLeading`).
        wait(el("home.icon.block.meadow"), 5, "meadow's colour block")
        shot("search-0-pad-sidebar-light")
        // Recent under the hits: it lists only the workspaces the window shows, none with a working agent, whose coin
        // turns while its row is loaded and keeps the app from the idle every action of the runner waits for.
        wait(el("sidebar.tab.recent"), 5, "Recent's chip").tap()
        app.typeKey("f", modifierFlags: [.command, .shift])
        let field = el("sidebar.search")
        XCTAssertTrue(waitFor(5) { field.exists && self.focused(field) }, "⇧⌘F: the keyboard in the field")
        app.typeText("bench")
        wait(el("home.hit.studio/meadow/bench"), 5, "meadow's bench tab")
        shot("search-6-pad-light")
        escape()
        XCTAssertTrue(waitFor(3) { self.hits().count == 0 }, "Esc: the text cleared")
        XCTAssertTrue(focused(field), "still in the field")

        // A part of a title: its match emphasised in the first line.
        app.typeText("compa")
        wait(el("home.hit.studio/meadow/bench/Compaction"), 5, "the Compaction agent")
        shot("search-11-pad-partial-light")
        escape()
        XCTAssertTrue(waitFor(3) { self.hits().count == 0 }, "Esc: the text cleared")

        // More hits than fit: the highlighted row stays on screen as ↓ goes down the list.
        app.typeText("e")
        XCTAssertTrue(waitFor(5) { self.hits().count >= 3 }, "many hits: \(hits().count), field \(field.value as? String ?? "-"), in it \(focused(field))")
        let first = hits().element(boundBy: 0).identifier
        for _ in 0..<20 { key(.downArrow) }
        // ↓ on the last hit keeps it: the last, in view, reporting selected.
        let last = hits().allElementsBoundByIndex.last?.identifier ?? "-"
        XCTAssertTrue(waitFor(3) { self.litId() == last && self.el(last).isHittable }, "the last hit highlighted on screen: lit \(litId() ?? "none"), last \(last)")
        XCTAssertNotEqual(last, first, "the highlight moved")
        XCTAssertFalse(el(first).exists && el(first).isHittable, "more hits than fit: the first scrolled away")
        shot("search-12-pad-highlight-scrolled-light")
        escape()
        XCTAssertTrue(waitFor(3) { self.hits().count == 0 }, "Esc: the text cleared")

        // A few hits: ↓ ↑ one by one, stopping at the ends; Return opens the highlighted one.
        app.typeText("claude")
        XCTAssertTrue(waitFor(5) { self.hits().count >= 3 }, "several agents")
        func isLit(_ id: String) -> Bool { waitFor(3) { self.litId() == id } }
        // The hits found by walking them with ↓: the accessibility tree lists only the rows the card shows, and the
        // last hit lies at the card's foot, listed once the list has loaded it (taking the listed ones as all the
        // hits made ↓ on the real last one look like ↓ past the end). By identifier: the list may load its rows again.
        guard let start = litId() else { return XCTFail("the first hit highlighted while in the field: none; \(hitDump())") }
        key(.upArrow)
        XCTAssertTrue(isLit(start), "↑ on the first: it stays")
        var ids = [start]
        for _ in 0..<12 {
            key(.downArrow)
            let before = ids.last
            guard waitFor(1.5, { self.litId().map { $0 != before } ?? false }), let next = litId() else { break }
            XCTAssertFalse(ids.contains(next), "↓: a hit not lit before, lit \(next) after \(ids)")
            ids.append(next)
            // Hits that all fit: a highlight in view moves nothing, no hit goes under the field. With the software
            // keyboard up (the Simulator shows it when it takes the keys for no hardware keyboard) they do not all fit.
            if ids.count == 3, !app.keyboards.firstMatch.exists {
                XCTAssertTrue(el(ids[0]).isHittable, "↓ ↓ with hits that all fit: the first still in view")
            }
        }
        let n = ids.count
        XCTAssertGreaterThanOrEqual(n, 3, "several hits walked: \(ids)")
        XCTAssertTrue(isLit(ids[n - 1]), "↓ on the last: it stays, lit \(litId() ?? "none"); \(hitDump())")
        for i in stride(from: n - 2, through: 2, by: -1) {
            key(.upArrow)
            XCTAssertTrue(isLit(ids[i]), "↑: hit \(i) of \(ids), lit \(litId() ?? "none"); \(hitDump())")
        }
        let third = ids[2]
        shot("search-8-pad-highlight-light")
        submit()
        XCTAssertTrue(waitFor(5) { !self.focused(field) }, "the search key: the keyboard out of the field")
        // The window shows the third hit's workspace: its row listed under Recent and marked once the text is gone.
        let parts = third.dropFirst("home.hit.".count).split(separator: "/")
        XCTAssertGreaterThanOrEqual(parts.count, 2, "a hit inside a workspace: \(third)")
        let workspace = el("home.row.\(parts[1])")
        field.tap()
        // The keyboard has come up before the key that puts it away: when the two motions overlap, the runner can
        // miss the app coming to rest and then waits a minute before every later action.
        sleep(1)
        escape()
        XCTAssertTrue(waitFor(5) { workspace.exists && workspace.isSelected }, "\(parts[1]) picked in the window")

        // Return with none moved to: the first hit.
        app.typeText("build claude")
        XCTAssertTrue(hits("build-box/kingfish/").firstMatch.waitForExistence(timeout: 5), "kingfish's Claude on build-box")
        shot("search-7-pad-machine-and-agent-light")
        submit()
        XCTAssertTrue(waitFor(5) { !self.focused(field) }, "the search key: the keyboard out of the field")
        field.tap()
        escape()
        XCTAssertTrue(waitFor(5) { self.el("home.row.kingfish").exists && self.el("home.row.kingfish").isSelected }, "kingfish picked in the window")
        escape()
        XCTAssertTrue(waitFor(3) { !self.focused(field) }, "Esc in an empty field: out of it")
        app.terminate()

        // The highlight in dark.
        launch(dark: true)
        wait(app.descendants(matching: .any).matching(identifier: "sidebar.tab.all").firstMatch, 15, "the sidebar's tabs").tap()
        // The field pulled down and tapped: ⇧⌘F after the app's second launch in one Simulator session brought neither the field nor the keyboard; a person checks ⇧⌘F after a relaunch by hand.
        wait(el("home.row.meadow"), 10, "the All list").swipeDown()
        wait(field, 5, "the search field").tap()
        XCTAssertTrue(waitFor(5) { self.focused(field) }, "the keyboard in the field")
        app.typeText("claude")
        XCTAssertTrue(waitFor(5) { self.hits().count >= 3 }, "several agents")
        let darkIds = hits().allElementsBoundByIndex.map { $0.identifier }
        key(.downArrow)
        key(.downArrow)
        XCTAssertTrue(isLit(darkIds[2]), "↓ ↓: the third hit")
        shot("search-13-pad-highlight-dark")
        app.terminate()
    }
}
