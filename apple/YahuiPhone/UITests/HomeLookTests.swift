import UIKit
import XCTest

// The home lists as drawn, on the debug build's made-up fleet (YAHUI_UITEST_DEMO, DemoClient, with a done agent:
// YAHUI_UITEST_DEMO_DONE): the iPhone's All, Recent and Needs you in the three row densities and at a large text size;
// the iPad's sidebar with a workspace shown (the selection capsule), Needs you, Recent, portrait and landscape, the foot
// with three usage providers, one and none (YAHUI_UITEST_DEMO_USAGE); a group and the chips scrolled while Workspace
// Groups are offered. Each picture is checked by a
// person (YAHUI_SHOTS: look-*.png; YAHUI_THEME=dark: the dark ones); the tests hold what can be measured: the chips under
// the status bar, the foot above the home indicator, the group headers on the rows' leading edge.

final class HomeLookTests: XCTestCase {
    let env = ProcessInfo.processInfo.environment
    var app: XCUIApplication!
    var pad: Bool { UIDevice.current.userInterfaceIdiom == .pad }
    var theme: String { env["YAHUI_THEME"] ?? "light" }

    override func setUpWithError() throws {
        continueAfterFailure = false
        app = XCUIApplication()
        if pad { XCUIDevice.shared.orientation = .landscapeLeft }
    }

    override func tearDown() {
        if pad { XCUIDevice.shared.orientation = .landscapeLeft }
        super.tearDown()
    }

    func launch(_ extra: [String] = [], usage: String? = nil) {
        app.launchArguments = ["-YahuiReset", "-appearanceTheme", theme] + extra
        app.launchEnvironment["YAHUI_UITEST_DEMO"] = "1"
        app.launchEnvironment["YAHUI_UITEST_DEMO_DONE"] = "1"
        app.launchEnvironment["YAHUI_UITEST_DEMO_USAGE"] = usage
        app.launch()
    }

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

    var window: CGRect { app.windows.firstMatch.frame }

    /// A group's header starts where the machine headers do, at the rows' leading edge.
    func headersAligned(file: StaticString = #filePath, line: UInt = #line) {
        let group = wait(el("needs.group.active"), 10, "Active's header")
        let row = wait(el("home.row.Tab bar"), 5, "a row under it")
        XCTAssertLessThan(abs(group.frame.minX - row.frame.minX), 24, "the header in the list's column", file: file, line: line)
    }

    /// The iPhone's Row Density, through Settings › Appearance.
    func setDensity(_ d: String) {
        app.homeTabButton("Settings").tap()
        wait(el("settings.appearance"), 10, "Settings › Appearance").tap()
        let density = wait(el("settings.rowDensity"), 5, "Row Density")
        density.buttons[d].tap()
        XCTAssertTrue(waitFor(3) { density.buttons[d].isSelected }, "\(d) chosen")
        if !el("settings.done").isHittable, app.navigationBars.buttons.firstMatch.exists { app.navigationBars.buttons.firstMatch.tap() }
        app.closeSettings()
    }

    /// The least distance from one Home row's top to the next one's on screen: a row's height in the list. One top per
    /// row: a group's row reports its identifier twice (its cell, and its button inside the row's insets); its cell's
    /// top, the highest, is where every other row's own element begins. A group's cell with coins joins its elements'
    /// identifiers ("home.row.yahui-home.coins"): the row's own is the first.
    func rowPitch() -> CGFloat {
        let a: XCUIApplication = app
        let tops: [CGFloat] = MainActor.assumeIsolated {
            guard let root = try? a.snapshot() else { return [] }
            var top: [String: CGFloat] = [:]
            var queue = [root]
            while !queue.isEmpty {
                let s = queue.removeFirst()
                let id = s.identifier.components(separatedBy: "-home.").first ?? s.identifier
                if id.hasPrefix("home.row."), s.frame.height > 0 { top[id] = min(top[id] ?? .infinity, s.frame.minY) }
                queue += s.children
            }
            return Set(top.values.map { ($0 * 2).rounded() / 2 }).sorted()
        }
        return zip(tops, tops.dropFirst()).map { $1 - $0 }.filter { $0 > 1 }.min() ?? 0
    }

    /// The rows of the shown list `height` points high at the default text size (`RowMetrics.homeRow`).
    func rowsAre(_ height: CGFloat, _ tag: String, file: StaticString = #filePath, line: UInt = #line) {
        let pitch = rowPitch()
        print("HOMELOOK rows \(tag): \(pitch)")
        XCTAssertEqual(pitch, height, accuracy: 0.6, "\(tag): a row \(height) pt high", file: file, line: line)
    }

    func test1PhoneLists() throws {
        try XCTSkipIf(pad, "iPhone only")
        launch()
        wait(el("home.row.yahui"), 20, "All")
        rowsAre(44, "standard")
        shot("look-phone-all")
        app.showHomeTab("Needs you")
        headersAligned()
        shot("look-phone-needs")
        el("needs.group.idle").tap()
        wait(el("home.row.Docs"), 5, "Idle open")
        app.swipeUp()
        shot("look-phone-needs-idle")
        app.showHomeTab("Recent")
        wait(app.staticTexts["No workspaces"], 10, "an empty Recent")
        shot("look-phone-recent")
        app.showHomeTab("All")
        let piLab = el("home.section.pi-lab")
        for _ in 0..<4 where !(piLab.exists && piLab.isHittable) { app.swipeUp() }
        wait(piLab, 10, "the offline machine in All")
        shot("look-phone-all-end")
        for (d, tag) in [("Compact", "compact"), ("Roomy", "roomy")] {
            setDensity(d)
            app.showHomeTab("All")
            wait(el("home.row.yahui"), 10)
            rowsAre(tag == "roomy" ? 54 : 44, tag)
            shot("look-phone-all-\(tag)")
            app.showHomeTab("Needs you")
            wait(el("needs.group.active"), 10)
            shot("look-phone-needs-\(tag)")
        }
        setDensity("Standard")
        app.terminate()
        launch(["-UIPreferredContentSizeCategoryName", "UICTContentSizeCategoryAccessibilityL"])
        wait(el("home.row.yahui"), 20, "All at a large text size")
        // A row with two lines: a row with one line can keep the least height at this size.
        let large = el("home.row.yahui").frame.height
        print("HOMELOOK rows large text: \(large)")
        XCTAssertGreaterThan(large, 50, "a large text size grows a row with two lines")
        shot("look-phone-all-ax")
        app.showHomeTab("Needs you")
        wait(el("needs.group.active"), 10)
        shot("look-phone-needs-ax")
    }

    /// Wholly inside the sidebar's card (its foot's edges), where a finger reaches it.
    func inSidebar(_ e: XCUIElement) -> Bool {
        // The foot's Settings stands at the card's trailing end, the foot's padding inside it.
        let gear = el("sidebar.settings")
        let card = gear.exists ? gear.frame.maxX + 14 : window.width
        return e.exists && e.frame.minX >= 8 && e.frame.maxX <= card
    }

    func showSidebar() {
        let all = el("sidebar.tab.all")
        if !all.waitForExistence(timeout: 20), app.buttons["Show Sidebar"].exists { app.buttons["Show Sidebar"].tap() }
        wait(all, 10, "the sidebar's chips")
    }

    func test2PadSidebar() throws {
        try XCTSkipIf(!pad, "iPad only")
        launch()
        showSidebar()
        XCTAssertGreaterThan(el("sidebar.tab.all").frame.minY, 20, "the chips under the status bar")
        let gear = wait(el("sidebar.settings"), 5, "the foot")
        XCTAssertLessThan(gear.frame.maxY, window.maxY - 12, "the foot above the home indicator")
        wait(el("home.row.meadow"), 15).tap()
        XCTAssertTrue(waitFor(10) { self.el("tab.capsule.m-studio-w4-t0").exists }, "the window shows meadow")
        shot("look-pad-all")
        // The capsule on its way to the next row picked.
        el("home.row.kingfish").tap()
        for i in 1...3 { shot("look-pad-capsule-\(i)") }
        // A workspace inside an opened group: the capsule on its row.
        el("home.row.yahui").tap()
        let child = wait(el("home.row.tab-bar"), 5, "yahui's workspaces")
        child.tap()
        XCTAssertTrue(waitFor(5) { child.isSelected && !self.el("home.row.kingfish").isSelected }, "the mark on tab-bar")
        sleep(1)
        shot("look-pad-child-picked")
        el("home.row.yahui").tap()
        el("sidebar.tab.needsYou").tap()
        headersAligned()
        shot("look-pad-needs")
        el("home.row.Compaction").tap()
        XCTAssertTrue(waitFor(10) { self.el("tab.capsule.m-studio-w4-t0").exists }, "the window shows meadow")
        sleep(1)
        shot("look-pad-needs-picked")
        // Recent: the workspaces the window showed (meadow, kingfish, tab-bar).
        el("sidebar.tab.recent").tap()
        wait(el("home.row.kingfish"), 5, "kingfish under Recent")
        XCTAssertFalse(el("home.row.carousel").exists, "carousel was not shown")
        shot("look-pad-recent")
        XCTAssertTrue(inSidebar(el("sidebar.tab.needsYou")), "the three chips fit the card: \(el("sidebar.tab.needsYou").frame)")
        el("sidebar.tab.all").tap()
        XCUIDevice.shared.orientation = .portrait
        sleep(2)
        showSidebar()
        shot("look-pad-all-portrait")
        el("sidebar.tab.needsYou").tap()
        wait(el("needs.group.active"), 5)
        shot("look-pad-needs-portrait")
        XCUIDevice.shared.orientation = .landscapeLeft
        for usage in ["claude", "none"] {
            app.terminate()
            launch(usage: usage)
            showSidebar()
            sleep(2)
            XCTAssertEqual(el("sidebar.usage").exists, usage != "none", "usage meters with \(usage)")
            shot("look-pad-foot-\(usage)")
        }
    }

    /// iPad, while Workspace Groups are offered: a group's chip lists its members; the chips row moves under the finger
    /// to its end and back.
    func test5PadGroupChipAndChipsScrolled() throws {
        throw XCTSkip("Workspace Groups are not offered")
        try XCTSkipIf(!pad, "iPad only")
        launch()
        showSidebar()
        el("sidebar.tab.group.Release").tap()
        wait(el("home.row.carousel"), 5, "Release's members")
        shot("look-pad-group")
        // The chips row under the finger: to its end, then back to its start.
        // On the chip shown (scrolled into view, and still in view at the row's end).
        // A drag by coordinates from the chip's middle: XCUITest's swipe on a chip finds no visible frame, and a swipe
        // from the row's middle started on the window's own grab area and moved the window.
        let chip = wait(el("sidebar.tab.group.Release"), 5, "Release's chip")
        func drag(_ dx: CGFloat) {
            let from = chip.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5))
            from.press(forDuration: 0.05, thenDragTo: from.withOffset(CGVector(dx: dx, dy: 0)))
        }
        let windowBefore = window
        drag(-260)
        sleep(1)
        XCTAssertEqual(app.windows.firstMatch.frame, windowBefore, "the drag moved the chips, not the window")
        XCTAssertFalse(inSidebar(el("sidebar.tab.all")), "the row moved under the finger: \(el("sidebar.tab.all").frame)")
        shot("look-pad-chips-scrolled")
        for _ in 0..<3 where !inSidebar(el("sidebar.tab.all")) { drag(260) }
        el("sidebar.tab.all").tap()
    }

    /// iPad: a tap on a workspace's row in the sidebar opens it in the window, its row marked; a tap on another row
    /// opens that one and the mark goes with it.
    func test4PadRowTapOpensTheWorkspace() throws {
        try XCTSkipIf(!pad, "iPad only")
        launch()
        showSidebar()
        let meadow = wait(el("home.row.meadow"), 15)
        XCTAssertTrue(meadow.isHittable, "meadow's row can be tapped")
        meadow.tap()
        let opened = waitFor(10) { self.el("tab.capsule.m-studio-w4-t0").exists }
        XCTAssertTrue(opened, "the window shows meadow")
        XCTAssertTrue(waitFor(3) { self.el("home.row.meadow").isSelected }, "meadow's row marked")
        let kingfish = wait(el("home.row.kingfish"), 5)
        kingfish.tap()
        XCTAssertTrue(waitFor(10) { kingfish.isSelected && !self.el("home.row.meadow").isSelected }, "the mark on kingfish")
    }

    /// With Reduce Motion on (set on the Simulator by the runner): the arcs stand still and the capsule does not travel.
    func test3ReduceMotion() throws {
        launch()
        if pad {
            showSidebar()
            wait(el("home.row.meadow"), 15).tap()
            el("sidebar.tab.needsYou").tap()
        } else {
            app.showHomeTab("Needs you")
        }
        wait(el("home.row.Sync"), 10, "a working agent")
        shot("look-reduce-1")
        usleep(400_000)
        shot("look-reduce-2")
        if pad {
            el("sidebar.tab.all").tap()
            wait(el("home.row.kingfish"), 5).tap()
            for i in 1...2 { shot("look-reduce-capsule-\(i)") }
        }
    }
}
