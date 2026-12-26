import UIKit
import XCTest

// Home's tab bar on the debug build's made-up fleet (YAHUI_UITEST_DEMO, DemoClient:
// no hub, no gateway): the three tabs All, Recent and Needs you (Settings the gear above the lists; All with the Projects
// section while Settings › Appearance › Group matching projects across machines is on), the search field over every
// list, Needs you by project with "pane · tab" titles, rows that open in place, a row's menu without Workspace Group
// items, the machine order dragged in Settings › Machines (each row with its versions line) and followed by All, an agent switched
// off in Settings › Account Usage left out of a chat's context popover, the status
// slot above the tab bar; a screenshot of every tab, light and dark (YAHUI_SHOTS, tabs-*.png).

final class PhoneTabsTests: XCTestCase {
    let env = ProcessInfo.processInfo.environment
    var app: XCUIApplication!

    override func setUpWithError() throws {
        try XCTSkipIf(UIDevice.current.userInterfaceIdiom == .pad, "iPhone only")
        continueAfterFailure = false
        app = XCUIApplication()
    }

    func launch(dark: Bool = false, netDebug: Bool = false, muted: Bool = false) {
        app.launchArguments = ["-YahuiReset", "-appearanceTheme", dark ? "dark" : "light"]
        app.launchEnvironment["YAHUI_UITEST_DEMO"] = "1"
        if netDebug { app.launchEnvironment["YAHUI_UITEST_NETDEBUG"] = "1" }
        app.launchEnvironment["YAHUI_UITEST_DEMO_MUTED"] = muted ? "1" : nil
        app.launch()
    }

    func shot(_ name: String) {
        guard let dir = env["YAHUI_SHOTS"] else { return }
        try? XCUIScreen.main.screenshot().pngRepresentation.write(to: URL(fileURLWithPath: dir).appendingPathComponent(name + ".png"))
    }

    func el(_ id: String) -> XCUIElement { app.descendants(matching: .any).matching(identifier: id).firstMatch }

    @discardableResult
    func wait(_ e: XCUIElement, _ t: TimeInterval = 15, _ what: String = "") -> XCUIElement {
        XCTAssertTrue(e.waitForExistence(timeout: t), "missing \(what.isEmpty ? e.description : what)")
        return e
    }

    func text(_ s: String) -> XCUIElement { app.staticTexts.matching(NSPredicate(format: "label ==[c] %@", s)).firstMatch }

    /// The tab bar: exactly All, Recent and Needs you, in that order, whether or not projects are grouped across
    /// machines (no Projects, Machines or Groups tab).
    func checkTheBar(_ what: String, file: StaticString = #filePath, line: UInt = #line) {
        let names = ["All", "Recent", "Needs you"]
        for name in names {
            XCTAssertTrue(app.tabBars.buttons[name].waitForExistence(timeout: 15), "\(what): the \(name) tab", file: file, line: line)
        }
        let buttons = app.tabBars.firstMatch.buttons
        XCTAssertEqual(buttons.count, 3, "\(what): three tabs: \(buttons.allElementsBoundByIndex.map { $0.label })", file: file, line: line)
        let x = names.map { app.tabBars.buttons[$0].frame.midX }
        XCTAssertTrue(x[0] < x[1] && x[1] < x[2], "\(what): All, Recent, Needs you: \(x)", file: file, line: line)
        for gone in ["Projects", "Machines", "Groups", "Search", "Settings", "More"] {
            XCTAssertFalse(app.tabBars.buttons[gone].exists, "\(what): no \(gone) tab", file: file, line: line)
        }
    }

    /// The tabs, exactly All, Recent and Needs you, Settings the gear at the top trailing corner of the lists, each
    /// screen in light and dark; Recent empty at the first launch; All with the Projects section while projects are
    /// grouped across machines (the setting set here), the tab bar unchanged; the search field, from All.
    func test1EveryTab() {
        for dark in [false, true] {
            let mode = dark ? "dark" : "light"
            launch(dark: dark)
            checkTheBar("at launch")
            // The first launch opens All: the machines with their workspaces under their headers, no agents.
            wait(el("home.section.studio"), 15, "All: studio's header")
            XCTAssertTrue(el("home.row.yahui").exists, "All: studio's workspaces")
            XCTAssertFalse(el("home.row.Tab bar").exists, "All has no agents")
            let gear = wait(el("home.settings"), 5, "the Settings gear above the list")
            XCTAssertGreaterThan(gear.frame.midX, app.windows.firstMatch.frame.midX, "at the top trailing corner")
            shot("tabs-0-all-\(mode)")
            // Recent: nothing shown yet on this device.
            app.showHomeTab("Recent")
            XCTAssertTrue(app.navigationBars.staticTexts["Recent"].waitForExistence(timeout: 5), "the tab's name above the list")
            wait(text("No workspaces"), 5, "an empty Recent")
            XCTAssertFalse(el("home.row.yahui").exists || el("home.row.Tab bar").exists, "neither All's rows nor the agents")
            shot("tabs-0b-recent-\(mode)")
            app.showHomeTab("Needs you")
            // Needs you: every agent in its group (Active, then Idle folded), the waiting ones first, saying so at their end.
            wait(el("home.row.Tab bar"), 15, "the yahui agent waiting on the user")
            shot("tabs-1-needs-you-\(mode)")
            let active = wait(el("needs.group.active"), 5, "the Active group's header")
            XCTAssertEqual(el("needs.group.idle").value as? String, "collapsed", "Idle starts folded")
            XCTAssertTrue(el("home.row.codex").exists && el("home.row.Compaction").exists && el("home.row.Index build").exists)
            XCTAssertTrue(el("home.row.Tab bar").label.contains("Needs you"), "its words: \(el("home.row.Tab bar").label)")
            XCTAssertLessThan(active.frame.midY, el("home.row.Tab bar").frame.midY, "the rows under their group's header")
            XCTAssertLessThanOrEqual(el("home.row.Index build").frame.maxY, el("home.row.Sync").frame.minY, "the waiting agents before the working one")
            // The header: the tab's name large on the gear's line, the search field always shown under it.
            XCTAssertTrue(app.navigationBars.staticTexts["Needs you"].exists, "the tab's name above the list")
            XCTAssertTrue(app.searchFields.firstMatch.exists && app.searchFields.firstMatch.isHittable, "the search field shown")
            XCTAssertLessThan(app.searchFields.firstMatch.frame.maxY, active.frame.minY, "the list under the field")

            // Projects grouped: All's Projects section holds the project on two machines, the bar stays as it was.
            // The bar is read from Needs you, not from Settings.
            app.setGroupProjects(true)
            app.showHomeTab("Needs you")
            checkTheBar("projects grouped")

            app.showHomeTab("All")
            wait(el("home.section.Projects"), 10, "All's Projects section")
            let carousel = wait(el("home.row.carousel"), 10, "the project on two machines")
            XCTAssertEqual(carousel.value as? String, "collapsed")
            carousel.tap()
            wait(el("home.section.build-box"), 5, "its machines' headers, in place")
            shot("tabs-2-projects-\(mode)")

            let yahui = wait(el("home.row.yahui"), 10, "the repository with its worktrees")
            yahui.tap()
            wait(el("home.row.tab-bar"), 5, "its worktrees, in place")
            XCTAssertTrue(el("home.row.meadow").exists && el("home.row.kingfish").exists)
            shot("tabs-3-machines-\(mode)")

            app.showHomeTab("Settings")
            wait(el("settings.machines"), 10, "Settings")
            wait(el("settings.done"), 5, "Settings' Done")
            shot("tabs-4-settings-\(mode)")
            XCTAssertFalse(app.searchFields.firstMatch.exists && app.searchFields.firstMatch.isHittable, "no search field in Settings")

            app.showHomeTab("All")
            let field = app.homeSearchField()
            if field.waitForExistence(timeout: 5) {
                field.tap()
                field.typeText("king")
            }
            let found = el("home.hit.build-box/kingfish").waitForExistence(timeout: 5)
            XCTAssertFalse(el("home.row.meadow").exists, "the hits in place of the list")
            shot("tabs-5-search-\(mode)")
            XCTAssertTrue(found, "the search finds a workspace")
            app.terminate()
        }
    }

    /// A row that opens its panes goes straight to them (no chevron); the pane screen has no tab bar.
    func test2RowsOpenPanesOrInPlace() {
        launch()
        app.showHomeTab("Needs you")
        wait(el("home.row.Compaction"), 10, "Compaction in Needs you").tap()
        let capsule = wait(el("pane.tabCapsule"), 10, "the pane screen")
        XCTAssertEqual(capsule.value as? String, "bench", "the agent's tab")
        XCTAssertFalse(app.homeTabButton("All").isHittable, "no tab bar over the pane")
        el("pane.back").tap()
        wait(el("home.row.Compaction"), 5, "back in Needs you")
        app.terminate()
    }

    /// Settings › Machines: dragged to the top, build-box leads All; kept across a relaunch.
    func test3MachineOrder() {
        launch()
        app.showHomeTab("All")
        let studio = wait(el("home.row.meadow"), 10), build = wait(el("home.row.kingfish"), 10)
        XCTAssertLessThan(studio.frame.minY, build.frame.minY, "studio first by default")
        app.showHomeTab("Settings")
        wait(el("settings.machines"), 10).tap()
        let first = wait(el("machine.studio"), 10, "studio in the list")
        let row = wait(el("machine.build-box"), 10, "build-box in the list")
        // Each row reads its versions line with its name (the demo's Yahui and Herdr; the offline pi-lab's last known).
        for id in ["machine.studio", "machine.build-box"] {
            XCTAssertTrue(el(id).label.contains("Yahui 0.0.8 (1a2b3c4d5e6f) · Herdr 0.9.5"), "\(id): the versions line: \(el(id).label)")
        }
        XCTAssertTrue(wait(el("machine.pi-lab"), 5).label.contains("Yahui "), "pi-lab's versions line: \(el("machine.pi-lab").label)")
        shot("tabs-6a-machine-versions")
        let handles = app.buttons.matching(NSPredicate(format: "label BEGINSWITH 'Reorder'"))
        let handle = handles.matching(NSPredicate(format: "label CONTAINS 'build-box'")).firstMatch
        let grip = handle.exists ? handle : row
        if !handle.exists { print("REORDER handles: \(handles.allElementsBoundByIndex.map { $0.label })") }
        grip.press(forDuration: 0.6, thenDragTo: first, withVelocity: .slow, thenHoldForDuration: 0.4)
        XCTAssertTrue(waitFor(5) { self.el("machine.build-box").frame.minY < self.el("machine.studio").frame.minY }, "dragged above studio")
        shot("tabs-6-machine-order")
        app.showHomeTab("All")
        XCTAssertTrue(waitFor(5) { self.el("home.row.kingfish").frame.minY < self.el("home.row.meadow").frame.minY },
                      "build-box leads All")
        shot("tabs-7-machines-reordered")
        app.terminate()
        app.launchArguments = ["-appearanceTheme", "light"]
        app.launch()
        app.showHomeTab("All")
        wait(el("home.row.kingfish"), 10)
        XCTAssertLessThan(el("home.row.kingfish").frame.minY, el("home.row.meadow").frame.minY, "kept")
        app.terminate()
    }

    /// Network debug on: its capsule above the tab bar, on every tab.
    func test4StatusSlotAboveTheTabBar() {
        for dark in [false, true] {
            launch(dark: dark, netDebug: true)
            let cap = wait(el("netCapsule"), 10, "the Network debug capsule")
            let bar = app.homeTabButton("All")
            XCTAssertLessThan(cap.frame.maxY, bar.frame.minY + 1, "above the tab bar")
            shot("tabs-8-network-debug-\(dark ? "dark" : "light")")
            app.showHomeTab("Recent")
            XCTAssertTrue(el("netCapsule").waitForExistence(timeout: 5), "on the other tabs too")
            app.terminate()
        }
    }

    /// The search field over Needs you, shown under the title: the hits from everything in place of its rows.
    func test5NeedsYouSearches() {
        launch()
        app.showHomeTab("Needs you")
        wait(el("home.row.Tab bar"), 15, "Needs you")
        sleep(1)
        XCTAssertTrue(app.searchFields.firstMatch.exists && app.searchFields.firstMatch.isHittable, "at rest: the search field shown under the title")
        let field = app.homeSearchField()
        XCTAssertTrue(field.waitForExistence(timeout: 5), "the search field, pulled down")
        XCTAssertTrue(waitFor(3) { field.isHittable }, "a pull-down shows it")
        field.tap()
        field.typeText("bench")
        XCTAssertTrue(el("home.hit.studio/meadow/bench").waitForExistence(timeout: 5), "the tab that matches")
        XCTAssertTrue(el("home.row.Tab bar").waitForNonExistence(timeout: 5), "the hits in place of the list")
        shot("tabs-9-needs-you-search")
        app.terminate()
    }

    /// Settings › Account Usage: a switch per agent the demo reads, on by default; Claude Code switched off is gone
    /// from the context popover's All Agents on kingfish's chat, though its agent is Claude Code, and the others stay.
    func test6UsageSwitchHidesAnAgent() {
        launch()
        app.showHomeTab("Settings")
        let claude = el("settings.accountUsage.claude")
        for _ in 0..<6 where !(claude.exists && claude.isHittable) { app.swipeUp() }
        wait(claude, 5, "Settings › Account Usage's Claude Code")
        XCTAssertTrue(el("settings.accountUsage.codex").exists, "the other agents' switches")
        XCTAssertEqual(claude.value as? String, "1", "shown by default")
        if claude.switches.firstMatch.exists { claude.switches.firstMatch.tap() }
        else { claude.coordinate(withNormalizedOffset: CGVector(dx: 0.95, dy: 0.5)).tap() }
        XCTAssertTrue(waitFor(5) { claude.value as? String == "0" }, "Claude Code switched off")
        shot("tabs-10-account-usage")
        app.showHomeTab("All")
        wait(el("home.row.kingfish"), 15, "kingfish on build-box").tap()
        let ring = wait(el("composer.ring"), 15, "the context ring")
        XCTAssertTrue(waitFor(10) { ring.isEnabled }, "the ring can be pressed")
        ring.tap()
        wait(el("composer.context"), 5, "the popover")
        // The popover's identifiers (ComposerBoxView): `usage.all` expands All Agents, `usage.agent.<kind>` is an agent
        // of the list, `usage.block` the pane's account.
        wait(el("usage.all"), 5, "All Agents").tap()
        wait(el("usage.agent.codex"), 5, "the other agents listed")
        XCTAssertFalse(el("usage.agent.claude").exists, "no Claude Code in All Agents")
        XCTAssertFalse(el("usage.block").exists, "no block for the pane's agent switched off")
        shot("tabs-11-account-usage-popover")
        app.terminate()
    }

    /// A muted tab (`YAHUI_UITEST_DEMO_MUTED`: meadow's bench, its Claude waiting): its agent stays in Needs you without
    /// saying it waits and is out of the tab's badge, while the other agents still wait; meadow's row in All has no dot and no
    /// "needs you"; on its pane screen the capsule and the tab list's row carry the muted glyph ("Muted").
    func test7AMutedTabIsLeftOut() {
        launch()
        app.showHomeTab("Needs you")
        wait(el("home.row.Compaction"), 15, "bench's agent in Needs you")
        needsBadge(is: 4, "not muted: four agents wait")
        app.terminate()

        launch(muted: true)
        app.showHomeTab("Needs you")
        wait(el("home.row.Tab bar"), 15, "Needs you")
        let quiet = wait(el("home.row.Compaction"), 5, "the muted tab's agent still listed")
        XCTAssertFalse(quiet.label.contains("Needs you"), "it does not say it waits: \(quiet.label)")
        XCTAssertTrue(el("home.row.Index build").label.contains("Needs you"), "the others still wait")
        needsBadge(is: 3, "the badge without it")
        shot("tabs-12-needs-you-muted")
        app.showHomeTab("All")
        let meadow = wait(el("home.row.meadow"), 10, "meadow")
        XCTAssertFalse(meadow.label.localizedCaseInsensitiveContains("needs you"), "no dot and no state: \(meadow.label)")
        meadow.tap()
        let capsule = wait(el("pane.tabCapsule"), 10, "meadow's pane screen")
        XCTAssertEqual(capsule.value as? String, "bench")
        XCTAssertTrue(capsule.label.contains("Muted"), "the capsule's glyph: \(capsule.label)")
        capsule.tap()
        let bench = wait(el("tablist.bench"), 5, "bench in the tab list")
        XCTAssertTrue(bench.label.contains("Muted"), "the muted tab's row: \(bench.label)")
        XCTAssertFalse(wait(el("tablist.logs"), 5, "logs in the tab list").label.contains("Muted"), "another tab's row")
        shot("tabs-13-tab-list-muted")
        app.terminate()
    }

    /// Muting by touch: a Needs you row's long-press › Mute Pane, and the row stays listed without saying it waits and
    /// the badge drops; on a pane screen the pane button's menu › Mute Tab, and the capsule carries the glyph and the
    /// menu then says Unmute Tab, which brings the agent back.
    func test8MuteByTouch() {
        launch()
        app.showHomeTab("Needs you")
        let bench = wait(el("home.row.Compaction"), 15, "bench's agent in Needs you")
        needsBadge(is: 4, "four agents wait")
        bench.press(forDuration: 1.2)
        wait(app.buttons.matching(NSPredicate(format: "label BEGINSWITH %@", "Mute Pane")).firstMatch, 5, "Mute Pane in the row's menu").tap()
        needsBadge(is: 3, "the badge drops")
        XCTAssertTrue(bench.exists, "the muted agent stays listed")
        XCTAssertFalse(bench.label.contains("Needs you"), "it does not say it waits: \(bench.label)")
        shot("tabs-14-muted-from-needs-you")

        el("home.row.Index build").tap()
        let capsule = wait(el("pane.tabCapsule"), 10, "Index build's pane screen")
        XCTAssertFalse(capsule.label.contains("Muted"))
        wait(el("pane.map"), 5, "the pane button").tap()
        let mute = wait(el("pane.menu.muteTab"), 5, "Mute Tab")
        XCTAssertTrue(mute.label.contains("Mute Tab"), mute.label)
        mute.tap()
        XCTAssertTrue(waitFor(5) { capsule.label.contains("Muted") }, "the capsule's glyph: \(capsule.label)")
        shot("tabs-15-muted-tab-capsule")
        el("pane.map").tap()
        let unmute = wait(el("pane.menu.muteTab"), 5, "Unmute Tab")
        XCTAssertTrue(unmute.label.contains("Unmute Tab"), unmute.label)
        unmute.tap()
        XCTAssertTrue(waitFor(5) { !capsule.label.contains("Muted") }, "unmuted: \(capsule.label)")
        el("pane.back").tap()
        wait(el("home.row.Index build"), 5, "back in Needs you, its agent there again")
        needsBadge(is: 3, "bench's agent still muted")
        app.terminate()
    }

    /// Workspace Groups are not offered: a workspace's long-press menu (meadow on All, and again under Recent once it was
    /// shown) has its own items but no Add to Workspace Group, New Workspace Group… or Remove from.
    func test9RowMenuHasNoWorkspaceGroupItems() {
        launch()
        func label(_ prefix: String) -> XCUIElement {
            app.descendants(matching: .any).matching(NSPredicate(format: "label BEGINSWITH %@", prefix)).firstMatch
        }
        func checkMenu(_ what: String) {
            wait(el("home.row.meadow"), 10, "meadow \(what)").press(forDuration: 1.2)
            wait(label("Rename"), 5, "meadow's menu \(what)")
            for item in ["Add to Workspace Group", "New Workspace Group", "Remove from"] {
                XCTAssertFalse(label(item).exists, "no \(item) in meadow's menu \(what)")
            }
            shot("tabs-16-row-menu-\(what.replacingOccurrences(of: " ", with: "-"))")
            // Over the list's title, which the menu (below the row) never covers: a tap low on the screen lands on
            // the menu's last item, Close Workspace…, and puts up its confirmation over the list.
            app.windows.firstMatch.coordinate(withNormalizedOffset: CGVector(dx: 0.12, dy: 0.1)).tap()
            XCTAssertTrue(label("Rename").waitForNonExistence(timeout: 5), "the menu closed \(what)")
            XCTAssertFalse(el("confirm.primary").exists, "no confirmation put up \(what)")
        }
        checkMenu("on All")
        el("home.row.meadow").tap()
        wait(el("pane.back"), 10, "meadow's pane screen").tap()
        XCTAssertTrue(waitFor(10) { self.app.onHome }, "Home")
        app.showHomeTab("Recent")
        checkMenu("under Recent")
        app.terminate()
    }

    /// New Workspace… ("+") and Settings are the top bar's buttons on every tab, in the same places, so the bar's end
    /// does not change when the tab does; "+" over Needs you opens New Workspace.
    func test10SameTopBarButtonsOnEveryTab() {
        launch()
        var places: [String: [CGRect]] = [:]
        for name in ["All", "Recent", "Needs you"] {
            app.showHomeTab(name)
            XCTAssertTrue(app.navigationBars.staticTexts[name].waitForExistence(timeout: 10), "the \(name) list")
            let plus = wait(el("home.newWorkspace"), 5, "New Workspace… over \(name)")
            let gear = wait(el("home.settings"), 5, "Settings over \(name)")
            XCTAssertLessThan(plus.frame.maxX, gear.frame.minX + 1, "\(name): + before the gear")
            places[name] = [plus.frame, gear.frame]
            shot("tabs-17-top-bar-\(name.replacingOccurrences(of: " ", with: "-"))")
        }
        for name in ["Recent", "Needs you"] {
            for (i, what) in ["+", "the gear"].enumerated() {
                let a = places["All"]?[i] ?? .null, b = places[name]?[i] ?? .null
                XCTAssertTrue(abs(a.minX - b.minX) < 0.5 && abs(a.maxX - b.maxX) < 0.5 && abs(a.minY - b.minY) < 0.5,
                              "\(name): \(what) where it is on All: \(b) against \(a)")
            }
        }
        app.showHomeTab("Needs you")
        wait(el("home.newWorkspace"), 5, "New Workspace… over Needs you").tap()
        wait(el("newWorkspace.form"), 5, "the New Workspace sheet from Needs you")
        shot("tabs-18-new-workspace-from-needs-you")
        app.terminate()
    }

    /// The Needs you tab's button says `n` after its name, as VoiceOver reads its badge (within 5 s: it follows the
    /// rows); else the failure names what it says.
    func needsBadge(is n: Int, _ what: String, file: StaticString = #filePath, line: UInt = #line) {
        XCTAssertTrue(waitFor(5) { self.app.homeTabBadge("Needs you") == n }, "\(what): \(app.homeTabSays("Needs you"))", file: file, line: line)
    }

    func waitFor(_ t: TimeInterval = 15, _ cond: () -> Bool) -> Bool {
        let end = Date().addingTimeInterval(t)
        while Date() < end { if cond() { return true }; RunLoop.current.run(until: Date().addingTimeInterval(0.25)) }
        return cond()
    }
}
