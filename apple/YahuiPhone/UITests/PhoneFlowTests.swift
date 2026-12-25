import UIKit
import XCTest

// The iPhone flows as XCUITests in the simulator against a local test stack:
// a hub, a source, Herdr with scripted Claude stand-ins (SIMULATED) in the workspace
// `chat-agents` (tabs `rich` = claude | shell, `long`, `empty`).
//
// From the host, through `TEST_RUNNER_` variables:
//   YAHUI_INVITE   the invite file (read here, put on the pasteboard; never logged)
//   YAHUI_SHOTS    where screenshots go (PNG, portrait)
//   YAHUI_CTL      a directory shared with the test stack (hub restarts)
// The tests run in order (names) and build on each other: pairing first.

final class PhoneFlowTests: XCTestCase {
    let env = ProcessInfo.processInfo.environment
    var app: XCUIApplication!

    override func setUpWithError() throws {
        try XCTSkipIf(UIDevice.current.userInterfaceIdiom == .pad, "iPhone only")
        continueAfterFailure = false
        app = XCUIApplication()
    }

    func launch(reset: Bool = false, _ extra: [String] = []) {
        app.launchArguments = (reset ? ["-YahuiReset"] : []) + extra
        if let ctl = env["YAHUI_CTL"] { app.launchEnvironment["YAHUI_CTL"] = ctl }
        app.launch()
    }

    func shot(_ name: String) {
        guard let dir = env["YAHUI_SHOTS"] else { return }
        let png = XCUIScreen.main.screenshot().pngRepresentation
        try? png.write(to: URL(fileURLWithPath: dir).appendingPathComponent(name + ".png"))
    }

    func el(_ id: String) -> XCUIElement { app.descendants(matching: .any).matching(identifier: id).firstMatch }

    /// A control of the shown chat's message box (the tab pager's neighbour pages draw a box too).
    func composer(_ id: String) -> XCUIElement {
        el("composer.box").descendants(matching: .any).matching(identifier: id).firstMatch
    }

    func count(_ id: String) -> Int { app.descendants(matching: .any).matching(identifier: id).count }

    @discardableResult
    func wait(_ e: XCUIElement, _ t: TimeInterval = 30, _ what: String = "") -> XCUIElement {
        XCTAssertTrue(e.waitForExistence(timeout: t), "missing \(what.isEmpty ? e.description : what)")
        return e
    }

    func tabTitle() -> String { el("pane.tabCapsule").value as? String ?? "" }

    func openChatWorkspace() {
        // A relaunch restores the last workspace shown: only chat-agents' own tabs count as open
        // (after 9l the restored one was bg-work, and "rich" was not in its tab list).
        if el("pane.tabCapsule").exists {
            if ["rich", "long", "empty"].contains(tabTitle()) { return }
            el("pane.back").tap()
        }
        workspaceRow("chat-agents").tap()
        wait(el("pane.tabCapsule"), 10, "the tab capsule")
    }

    /// Home's row of workspace `label` on the Machines tab: test1Pair turns grouping across machines off,
    /// so every workspace stays under its machine.
    func workspaceRow(_ label: String, _ timeout: TimeInterval = 40) -> XCUIElement {
        let ws = el("home.row.\(label)")
        // Home's list makes rows as they scroll in: further down, swipe up while waiting.
        var swipes = 0
        app.showHomeTab("Machines")
        XCTAssertTrue(waitFor(timeout) {
            if ws.exists { return true }
            if swipes < 6, app.onHome { app.swipeUp(); swipes += 1 }
            return false
        }, "the \(label) workspace on Home")
        var n = 0
        while ws.exists && !ws.isHittable && n < 6 { app.swipeUp(); n += 1 }
        return wait(ws, 10, "the \(label) workspace's own row")
    }

    func select(tab: String) {
        if tabTitle() != tab {
            el("pane.tabCapsule").tap()
            wait(el("tablist.\(tab)"), 5).tap()
            XCTAssertTrue(waitFor { self.tabTitle() == tab }, "tab \(tab)")
        }
        if tab == "rich" { showRichChat() }
    }

    /// The rich tab shows its Claude pane (the chat), not its shell. A test that switches to the shell
    /// switches back at its end; one that failed before that left the shell shown, and a launch restores
    /// it, so every later test of the rich tab's chat would miss its page.
    func showRichChat() {
        guard !app.webViews.firstMatch.waitForExistence(timeout: 3), el("terminal.surface").exists else { return }
        openSwitcher()
        let tiles = app.descendants(matching: .any).matching(NSPredicate(format: "identifier BEGINSWITH 'switcher.tile.'"))
        guard let claude = tiles.allElementsBoundByIndex.first(where: { $0.label.contains("Claude") }) else {
            XCTFail("the rich tab's Claude pane in the switcher"); return
        }
        claude.tap()
        XCTAssertTrue(app.webViews.firstMatch.waitForExistence(timeout: 15), "the rich tab's chat, back from its shell")
    }

    /// The pane button's menu, then one of its rows (`pane.menu.<id>`).
    func menu(_ id: String) {
        if !el("pane.menu.\(id)").exists { wait(el("pane.map"), 10, "the pane button").tap() }
        if !el("pane.menu.\(id)").waitForExistence(timeout: 5) { shot("menu-missing-\(id)"); print("MENUTREE \(app.debugDescription.prefix(6000))") }
        wait(el("pane.menu.\(id)"), 1, "the pane menu's \(id)").tap()
    }

    /// The pane switcher, from the pane menu's Switch Pane….
    func openSwitcher() {
        if el("switcher.done").exists { return }
        menu("switchPane")
        wait(el("switcher.done"), 5, "the pane switcher")
    }

    /// How far the content behind a popup has stepped back (0 at rest, 1 behind an open popup).
    func recede() -> Double {
        let v = el("pane.pagerState").value as? String ?? ""
        return v.split(separator: " ").first { $0.hasPrefix("recede=") }.flatMap { Double($0.dropFirst(7)) } ?? -1
    }

    func waitFor(_ t: TimeInterval = 15, _ cond: () -> Bool) -> Bool {
        let end = Date().addingTimeInterval(t)
        while Date() < end { if cond() { return true }; RunLoop.current.run(until: Date().addingTimeInterval(0.25)) }
        return cond()
    }

    // 1. Connect: pair with a pasted invite; Home lists the machine's workspaces.
    func test1Pair() throws {
        launch(reset: true)
        wait(el("home.pair"), 10, "the not-paired state").tap()
        let invite = try String(contentsOfFile: try XCTUnwrap(env["YAHUI_INVITE"]), encoding: .utf8)
        UIPasteboard.general.string = invite
        let field = wait(el("pair.field"), 5)
        // Paste can be tapped as the sheet opens, without a scroll: a tap on it pastes (under the Pair bar,
        // the tap would land on the bar instead).
        wait(el("pair.paste"), 5, "Paste").tap()
        XCTAssertTrue(waitFor(3, { (field.value as? String ?? "").contains("gateway_id") }), "the invite pasted by Paste as the sheet opens")
        // The pairing screen (02.07) has the paste box below the scan / image / name rows: its footer
        // and Pair button can be below the keyboard and off screen (a Form leaves them out until shown).
        if app.keyboards.count > 0, app.toolbars.buttons["Done"].exists { app.toolbars.buttons["Done"].tap() }
        for _ in 0..<4 where !el("pair.found").exists { app.swipeUp() }
        wait(el("pair.found"), 5, "what the invite names")
        for _ in 0..<2 where !el("pair.submit").isHittable { app.swipeUp() }
        el("pair.submit").tap()
        app.showHomeTab("Machines")
        wait(el("home.row.chat-agents"), 40, "the chat-agents workspace on Home")
        XCTAssertFalse(el("home.status").exists, "no connection problem shown when healthy")
        shot("01-home")
        // Settings › Appearance › Chat: Show items Yahui can't display, off by default.
        app.showHomeTab("Settings")
        wait(el("settings.appearance"), 5, "Settings › Appearance").tap()
        // The Chat section is below the theme, Renderer and Sidebar sections: the page scrolled to it (rows off the
        // screen are not made).
        let hooksRow = el("settings.showHooks")
        var swipes = 0
        while !hooksRow.waitForExistence(timeout: 2) && swipes < 4 { app.swipeUp(); swipes += 1 }
        let toggle = wait(el("settings.showUnrenderable"), 5, "Show items Yahui can't display")
        XCTAssertTrue(toggle.label.hasPrefix("Show items Yahui can't display"), toggle.label)
        XCTAssertEqual(toggle.value as? String, "0", "off by default")
        // Show hook events: off by default.
        let hooks = wait(el("settings.showHooks"), 5, "Show hook events")
        XCTAssertEqual(hooks.label, "Show hook events")
        XCTAssertEqual(hooks.value as? String, "0", "hook events hidden by default")
        shot("01b-settings-appearance")
        app.navigationBars.buttons.element(boundBy: 0).tap()
        wait(el("settings.machines"), 5, "back in Settings")
        // Grouping across machines off, whatever the default: the tests after this one open their
        // workspaces' rows on the Machines tab (workspaceRow).
        app.setGroupProjects(false)
        app.showHomeTab("Machines")
        wait(el("home.row.chat-agents"), 10, "back on Home")
    }

    // 2. Navigate: workspace → tabs → panes, with each agent's status.
    func test2Navigate() {
        launch()
        openChatWorkspace()
        select(tab: "rich")
        // Swipe the capsule: next tab, previous tab (the pager: test8).
        el("pane.tabCapsule").swipeLeft()
        XCTAssertTrue(waitFor { self.tabTitle() == "long" }, "swipe left: the next tab")
        el("pane.tabCapsule").swipeRight()
        XCTAssertTrue(waitFor { self.tabTitle() == "rich" }, "swipe right: the previous tab")
        // Pull down: every tab.
        el("pane.tabCapsule").tap()
        for t in ["rich", "long", "empty"] { wait(el("tablist.\(t)"), 5) }
        shot("04-tab-list")
        el("tablist.rich").tap()
        // Two panes: the pane button's menu, Switch Pane…, the switcher with each pane's status.
        openSwitcher()
        let tiles = app.descendants(matching: .any).matching(NSPredicate(format: "identifier BEGINSWITH 'switcher.tile.'"))
        XCTAssertEqual(tiles.count, 2, "one tile per pane")
        XCTAssertTrue(tiles.allElementsBoundByIndex.contains { $0.label.contains("Claude") }, "the agent's status on its tile")
        shot("05-pane-switcher")
        el("switcher.done").tap()
    }

    // 3. Chat: the page loads history; the native box sends; the keyboard pushes the box.
    func test3Chat() {
        launch()
        openChatWorkspace()
        select(tab: "rich")
        let web = wait(app.webViews.firstMatch, 15, "the chat page")
        XCTAssertTrue(waitFor(20) { web.staticTexts.count > 3 }, "the conversation's history on the page")
        shot("02-chat")
        XCTAssertFalse(web.textViews.firstMatch.exists, "no composer in the page: the native box")
        let composer = wait(self.composer("composer.field"), 15, "the message box")
        composer.tap()
        let kb = wait(app.keyboards.firstMatch, 10, "the software keyboard")
        XCTAssertTrue(waitFor(5) { composer.frame.maxY <= kb.frame.minY + 1 }, "the composer sits above the keyboard")
        let prompt = "Hello from the iPhone \(Int(Date().timeIntervalSince1970) % 100000)"
        composer.typeText(prompt)
        shot("03-chat-keyboard")
        // Return is a new line: Send.
        wait(self.composer("composer.send"), 5, "the Send button").tap()
        let sent = web.staticTexts.matching(NSPredicate(format: "label CONTAINS %@", prompt)).firstMatch
        XCTAssertTrue(sent.waitForExistence(timeout: 40), "the sent prompt in the transcript (the agent's own record)")
        XCTAssertTrue(!kb.exists || composer.frame.maxY <= kb.frame.minY + 1, "the composer stays above the keyboard")
    }

    // 3a. Cold start, straight into a chat pane (no terminal view opened first), at the smallest, the
    // default and a large text size: the conversation's messages are drawn on screen (once on
    // the iPhone: after loading only the composer showed, the list empty). Checked three ways: the
    // page has items and rows inside its list box (no mask, full opacity), and the screenshot of the
    // list's area is not one flat colour (text is drawn there); then the second agent tab too.
    func test3aColdChatShowsMessages() {
        for size in ["UICTContentSizeCategoryXS", "UICTContentSizeCategoryL", "UICTContentSizeCategoryXXXL"] {
            launch(["-UIPreferredContentSizeCategoryName", size])
            openChatWorkspace()
            for tab in ["rich", "long"] {
                select(tab: tab)
                let web = wait(app.webViews.firstMatch, 15, "the chat page")
                let composer = wait(el("composer.box"), 20, "the message box")
                var probe: [String: Any] = [:]
                let ok = waitFor(30) {
                    probe = self.listProbe()
                    return (probe["items"] as? Int ?? 0) > 0 && (probe["visibleRows"] as? Int ?? 0) > 0
                }
                sleep(1)
                let ink = inkFraction(web, above: composer.frame.minY)
                shot("03a-cold-\(tab)-\(size)")
                let detail = "\(size) \(tab) page=\(probe) ink=\(ink) web=\(web.frame) composer=\(composer.frame)"
                print("COLDCHAT \(detail)")
                XCTAssertTrue(ok, "the page has the conversation's items, rows inside its list: \(detail)")
                XCTAssertEqual(probe["mask"] as? String ?? "none", "none", "no mask over the list: \(detail)")
                XCTAssertEqual(probe["opacity"] as? String ?? "1", "1", detail)
                XCTAssertGreaterThan((probe["listH"] as? Double) ?? 0, 150, "the list has its height: \(detail)")
                XCTAssertGreaterThan(ink, 0.004, "text is drawn in the list's area: \(detail)")
                // Diagnosis (printed, not asserted): the earlier list fade (a mask) put back for a moment, and how
                // this WebKit scales getBoundingClientRect under the page's zoom.
                _ = page("""
                (()=>{const s=document.createElement('style');s.id='oldmask';s.textContent='.scroller{--dock-over:max(0px,calc(var(--dock-h) - var(--list-bottom,0px)));-webkit-mask-image:linear-gradient(to bottom,#000 calc(100% - var(--dock-over) - 14px),transparent calc(100% - var(--dock-over)));mask-image:linear-gradient(to bottom,#000 calc(100% - var(--dock-over) - 14px),transparent calc(100% - var(--dock-over)))}';document.head.appendChild(s);return 'ok'})()
                """)
                sleep(1)
                let oldInk = inkFraction(web, above: composer.frame.minY)
                shot("03a-cold-\(tab)-\(size)-oldmask")
                let scale = page("(()=>{const p=document.createElement('div');p.style.cssText='position:absolute;width:100px;height:100px;visibility:hidden';document.body.appendChild(p);const h=p.getBoundingClientRect().height;p.remove();return String(h/100)})()") ?? "?"
                _ = page("(()=>{const s=document.getElementById('oldmask');if(s)s.remove();return 'ok'})()")
                print("COLDCHAT-DIAG \(size) \(tab) ink=\(ink) ink_with_0.0.6_mask=\(oldInk) gbcr_scale=\(scale)")
            }
            app.terminate()
        }
    }

    // 3b. Project icons on Home (once the Mac showed them and the iPhone paired with it did not):
    // the chat-agents workspace's folder has a GitHub origin; the fetcher is stubbed (YAHUI_UITEST_ICONS:
    // a drawn image, nothing fetched); its row shows the picture, not the folder symbol.
    func test3bProjectIcons() {
        app.launchEnvironment["YAHUI_UITEST_ICONS"] = "1"
        launch()
        if el("pane.back").waitForExistence(timeout: 3) { el("pane.back").tap() }
        app.showHomeTab("Machines")
        wait(el("home.row.chat-agents"), 40, "the chat-agents workspace on Home")
        let icon = el("home.icon.project.chat-agents")
        let ok = icon.waitForExistence(timeout: 20)
        shot("03b-home-project-icon")
        print("HOMEICONS \(el("home.iconsDebug").value as? String ?? "-")")
        if !ok {
            let tree = app.debugDescription
            let at = tree.range(of: "chat-agents")?.lowerBound ?? tree.startIndex
            print("HOMETREE \(tree[at...].prefix(1500))")
        }
        XCTAssertTrue(ok, "the project's picture on its Home row")
        app.terminate()
    }

    // 3e. Home's row icons of every kind: a linked worktree's row (its mark) in its repository's
    // group, and a Needs-you row with its agent's mark (a scripted Claude waiting on a permission dialog;
    // the test stack, CTL/rows-on), beside the folders and the project's picture.
    func test3eRowIcons() throws {
        guard let ctl = env["YAHUI_CTL"] else { throw XCTSkip("no control directory: the rows are made on the Mac") }
        let fm = FileManager.default
        try? fm.removeItem(atPath: ctl + "/rows.done")
        fm.createFile(atPath: ctl + "/rows-on", contents: Data())
        defer { fm.createFile(atPath: ctl + "/rows-off", contents: Data()) }
        XCTAssertTrue(waitFor(150) { fm.fileExists(atPath: ctl + "/rows.done") }, "the rows made on the Mac")
        let rows = (try? String(contentsOfFile: ctl + "/rows.done", encoding: .utf8)) ?? "-"
        print("ROWS \(rows)")
        // The Mac's side first: a failed command or a missing fact is the fixture's failure, not the icons'.
        let made = (try? JSONSerialization.jsonObject(with: Data(rows.utf8)) as? [String: Any]) ?? [:]
        XCTAssertNil(made["error"], "the rows made on the Mac: \(rows)")
        XCTAssertEqual(made["needs_status"] as? String, "blocked", "Herdr's status of the asking agent: \(rows)")
        XCTAssertNotNil(((made["worktree"] as? [String: Any])?["workspace"] as? [String: Any])?["workspace_id"], "the linked worktree's workspace: \(rows)")
        app.launchEnvironment["YAHUI_UITEST_ICONS"] = "1"
        launch()
        if el("pane.back").waitForExistence(timeout: 3) { el("pane.back").tap() }
        // The blocked agent's Needs-you row (its workspace named in its section's title or in its row), then its mark.
        app.showHomeTab("Needs you")
        let needs = app.descendants(matching: .any).matching(NSPredicate(format: "label CONTAINS 'needs-agent'")).firstMatch
        let needsOK = needs.waitForExistence(timeout: 45)
        if !needsOK {
            print("ROWICONS-DIAG \(app.descendants(matching: .any).matching(NSPredicate(format: "identifier BEGINSWITH 'home.'")).allElementsBoundByIndex.prefix(40).map { "\($0.identifier)=\($0.label)" })")
        }
        shot("03e-home-needs-you")
        XCTAssertTrue(needsOK, "the blocked agent's row in Needs you")
        let agent = app.descendants(matching: .any).matching(NSPredicate(format: "identifier BEGINSWITH 'home.icon.agent.'")).firstMatch
        XCTAssertTrue(agent.waitForExistence(timeout: 10), "its row with the agent's mark")
        // Read while it is on the screen: on the Machines tab the query has no match (and reading it fails).
        let agentMark = agent.identifier
        // The repository's group, the linked worktree's row in it, then its mark.
        app.showHomeTab("Machines")
        let group = el("home.row.wt-repo")
        var n = 0
        while !(group.exists && group.isHittable) && n < 6 { app.swipeUp(); n += 1 }
        XCTAssertTrue(group.waitForExistence(timeout: 20), "the repository's group row")
        if (group.value as? String) != "expanded" { group.tap() }
        let row = el("home.row.phone-feat")
        XCTAssertTrue(row.waitForExistence(timeout: 10), "the linked worktree's row in the group")
        if !row.isHittable { app.swipeUp() }
        // A worktree with a hue (a current source gives every workspace one) is led by its colour block, else by the
        // worktree glyph (`SidebarLeading`).
        let wt = app.descendants(matching: .any).matching(NSPredicate(format: "identifier IN %@", ["home.icon.block.phone-feat", "home.icon.worktree"])).firstMatch
        let wtOK = wt.waitForExistence(timeout: 10)
        shot("03e-home-worktree")
        print("ROWICONS agent=\(agentMark) worktree=\(wtOK ? wt.identifier : "-")")
        XCTAssertTrue(wtOK, "the linked worktree's row with its block or the worktree mark")
        app.terminate()
    }

    // 3f. A mute made by another client of the same hub (the CLI on the Mac, CTL/mute-needs: the `terminal.mute` the
    // Mac's Mute Pane sends) on the agent waiting in workspace needs-agent (CTL/rows-on): its Needs you row goes and
    // the tab's badge drops by one; unmuted (CTL/unmute-needs), both come back.
    func test3fMuteFromAnotherClient() throws {
        guard let ctl = env["YAHUI_CTL"] else { throw XCTSkip("no control directory: the agent and the mute are made on the Mac") }
        let fm = FileManager.default
        for f in ["rows.done", "mute.done", "unmute.done"] { try? fm.removeItem(atPath: ctl + "/" + f) }
        fm.createFile(atPath: ctl + "/rows-on", contents: Data())
        defer { fm.createFile(atPath: ctl + "/rows-off", contents: Data()) }
        XCTAssertTrue(waitFor(150) { fm.fileExists(atPath: ctl + "/rows.done") }, "the waiting agent made on the Mac")
        let rows = (try? String(contentsOfFile: ctl + "/rows.done", encoding: .utf8)) ?? "-"
        let made = (try? JSONSerialization.jsonObject(with: Data(rows.utf8)) as? [String: Any]) ?? [:]
        XCTAssertEqual(made["needs_status"] as? String, "blocked", "Herdr's status of the asking agent: \(rows)")
        launch()
        if el("pane.back").waitForExistence(timeout: 3) { el("pane.back").tap() }
        app.showHomeTab("Needs you")
        let row = app.descendants(matching: .any).matching(NSPredicate(format: "label CONTAINS 'needs-agent'")).firstMatch
        XCTAssertTrue(row.waitForExistence(timeout: 45), "the waiting agent's row in Needs you")
        /// The Needs you tab's badge as its button says it after its name (VoiceOver's words); nil without one.
        func badge() -> Int? { app.homeTabBadge("Needs you") }
        shot("03f-before-mute")
        // Within 5 s: the tab's words follow the rows.
        _ = waitFor(5) { badge() != nil }
        let before = try XCTUnwrap(badge(), "the badge counts the waiting agent: \(app.homeTabSays("Needs you"))")

        /// `request` answered in `done` by the Mac's side; its answer.
        func mac(_ request: String, _ done: String) -> String {
            fm.createFile(atPath: ctl + "/" + request, contents: Data())
            XCTAssertTrue(waitFor(60) { fm.fileExists(atPath: ctl + "/" + done) }, "\(request) answered on the Mac")
            let answer = (try? String(contentsOfFile: ctl + "/" + done, encoding: .utf8)) ?? "-"
            XCTAssertFalse(answer.contains("\"error\""), "\(request): \(answer)")
            return answer
        }
        let muted = mac("mute-needs", "mute.done")
        XCTAssertTrue(waitFor(30) { !row.exists }, "the row left Needs you: \(muted)")
        XCTAssertTrue(waitFor(10) { badge() == (before > 1 ? before - 1 : nil) }, "the badge dropped by one: \(app.homeTabSays("Needs you"))")
        shot("03f-muted")
        let unmuted = mac("unmute-needs", "unmute.done")
        XCTAssertTrue(row.waitForExistence(timeout: 30), "the row came back: \(unmuted)")
        XCTAssertTrue(waitFor(10) { badge() == before }, "the badge came back: \(app.homeTabSays("Needs you"))")
        app.terminate()
    }

    // 3c. Settings › Network debug: switched on in Settings, a capsule on Home in the
    // status slot and under the tab strip on a pane, with the route and numbers that change; its details
    // open on a tap. Switched off again: no capsule.
    func test3cNetworkDebugCapsule() {
        launch()
        if el("pane.back").waitForExistence(timeout: 3) { el("pane.back").tap() }
        setNetworkDebug()
        let home = el("netCapsule")
        let onHome = home.waitForExistence(timeout: 10)
        shot("03c-home-capsule")
        let v0 = home.value as? String ?? ""
        openChatWorkspace()
        select(tab: "rich")
        let cap = el("netCapsule")
        let onPane = cap.waitForExistence(timeout: 10)
        let under = onPane && cap.frame.minY >= el("pane.tabCapsule").frame.maxY - 4
        let a = cap.value as? String ?? ""
        // Traffic: another agent's conversation (200 items) is read.
        select(tab: "long")
        let changed = waitFor(20) { (self.el("netCapsule").value as? String ?? "") != a }
        let b = el("netCapsule").value as? String ?? ""
        shot("03c-pane-capsule")
        el("netCapsule").tap()
        let details = el("netCapsule.copy").waitForExistence(timeout: 5)
        shot("03c-details")
        print("NETCAPSULE home=\(v0) pane=\(a) after=\(b)")
        app.terminate()
        // Off again before any assertion (the switch persists; later tests run without it).
        launch()
        if el("pane.back").waitForExistence(timeout: 3) { el("pane.back").tap() }
        setNetworkDebug()
        let gone = waitFor(5) { !self.el("netCapsule").exists }
        app.terminate()
        XCTAssertTrue(onHome, "the capsule on Home")
        XCTAssertFalse(v0.hasPrefix("Offline"), "a route on Home: \(v0)")
        XCTAssertTrue(onPane && under, "under the tab strip on a pane")
        XCTAssertTrue(changed, "the numbers change with traffic: \(a) -> \(b)")
        XCTAssertTrue(details, "the details on a tap")
        XCTAssertTrue(gone, "off: no capsule")
    }

    // 3d. The capsule at the smallest and a large text size: on screen (within the width), under the tab
    // strip, its details open on a tap. (The switch is set by the debug launch flag here; 3c taps it.)
    func test3dNetworkDebugCapsuleTextSizes() {
        for size in ["UICTContentSizeCategoryXS", "UICTContentSizeCategoryL", "UICTContentSizeCategoryXXXL"] {
            app.launchEnvironment["YAHUI_UITEST_NETDEBUG"] = "1"
            launch(["-UIPreferredContentSizeCategoryName", size])
            openChatWorkspace()
            select(tab: "rich")
            let cap = wait(el("netCapsule"), 10, "the capsule at \(size)")
            let win = app.windows.firstMatch.frame
            shot("03d-capsule-\(size)")
            XCTAssertGreaterThanOrEqual(cap.frame.minX, win.minX, "on screen at \(size): \(cap.frame)")
            XCTAssertLessThanOrEqual(cap.frame.maxX, win.maxX, "on screen at \(size): \(cap.frame)")
            XCTAssertGreaterThanOrEqual(cap.frame.minY, el("pane.tabCapsule").frame.maxY - 4, "under the tab strip at \(size)")
            cap.tap()
            XCTAssertTrue(el("netCapsule.copy").waitForExistence(timeout: 5), "the details at \(size)")
            shot("03d-details-\(size)")
            // The sheet's grouped sections: at the large detent, then scrolled to the end.
            var headers: Set<String> = []
            func seen() {
                for h in ["Route", "Traffic", "Latency", "Links", "Recent events"]
                where app.staticTexts.matching(NSPredicate(format: "label ==[c] %@", h)).firstMatch.exists { headers.insert(h) }
            }
            seen()
            let copy = el("netCapsule.copy")
            let start = copy.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5)).withOffset(CGVector(dx: -120, dy: 40))
            start.press(forDuration: 0.1, thenDragTo: start.withOffset(CGVector(dx: 0, dy: -500)))
            shot("03d-details-large-\(size)")
            for i in 0..<6 {
                seen()
                if i < 5 { app.swipeUp(); shot("03d-details-scroll\(i)-\(size)") }
            }
            print("NETCAPSULE3D \(size) \(cap.value as? String ?? "") headers=\(headers.sorted())")
            XCTAssertEqual(headers.count, 5, "the five sections at \(size): \(headers.sorted())")
            app.terminate()
        }
        app.launchEnvironment["YAHUI_UITEST_NETDEBUG"] = nil
        // The flag left the switch on (it persists): off again by the switch.
        launch()
        if el("pane.back").waitForExistence(timeout: 3) { el("pane.back").tap() }
        setNetworkDebug()
        XCTAssertTrue(waitFor(5) { !self.el("netCapsule").exists }, "off again")
        app.terminate()
    }

    // 9l. A strip's own expand button (once the small triangle was hard to hit and the strip did
    // not open on screen until the keyboard came): a real tap opens and closes its list at once, also a
    // tap 18 pt off the button's centre (its 44 pt hit area), at XS and L.
    func test9lStripButton() {
        for size in ["UICTContentSizeCategoryXS", "UICTContentSizeCategoryL"] {
            launch(["-UIPreferredContentSizeCategoryName", size])
            openChatWorkspace()
            select(tab: "rich")
            let web = wait(app.webViews.firstMatch, 15, "the chat page")
            XCTAssertTrue(waitFor(20) { (self.page("String(document.querySelectorAll('#dock-activity .strip-x').length)") ?? "0") != "0" },
                          "a strip with its button at \(size)")
            func state() -> [String: Any] {
                // The front strip (the stack's last child; the ones tucked behind it are hidden and take no taps).
                // Its rows: a work card's tasks, a plan card's steps (the phone has no work strip: its tasks are the box's).
                // zf: the page zoom (the phone's text size) that the boxes do not already carry.
                pageJSON("(()=>{const p=document.createElement('div');p.style.cssText='position:absolute;visibility:hidden;left:0;top:0;width:100px;height:100px';document.body.appendChild(p);const m=p.getBoundingClientRect().height/100;p.remove();"
                         + "const zf=(parseFloat(document.documentElement.style.zoom)||1)/(m||1);const f=document.querySelector('#dock-activity .stk > :last-child');const b=f&&f.querySelector('.strip-x');const r=b?b.getBoundingClientRect():null;"
                         + "const rows=f?[...f.querySelectorAll('.sarow, .yx-steplist li, .sa-list > *')].filter(x=>x.getBoundingClientRect().height>0).length:0;"
                         + "return JSON.stringify({label:b&&b.getAttribute('aria-label'),w:r&&r.width,h:r&&r.height,cx:r&&r.left+r.width/2,cy:r&&r.top+r.height/2,iw:innerWidth,zf,rows})})()")
            }
            // The button sits inside the strip's own role=button, so the accessibility tree has no element
            // of its own for it: tapped where the page draws it, the page's viewport mapped onto the web
            // view's frame (points per CSS px = frame width / innerWidth). WebKit gives the boxes without
            // the page zoom of the text size (zf) while elementFromPoint takes viewport px: both scaled.
            // `dy` in the page's px; `hit` (the page's own reading): whether the tapped point is on the button.
            func tapButton(dy: Double) -> (tapped: Bool, hit: Bool) {
                let s = state()
                guard let cx = s["cx"] as? Double, let cy = s["cy"] as? Double, let iw = s["iw"] as? Double, iw > 0 else { return (false, false) }
                let f = web.frame
                let zf = (s["zf"] as? Double) ?? 1
                let k = f.width / iw * zf
                let hit = page("String(!!(document.elementFromPoint(\(cx * zf), \((cy + dy) * zf))||{closest:()=>null}).closest('#dock-activity .stk > :last-child .strip-x'))") == "true"
                app.coordinate(withNormalizedOffset: .zero).withOffset(CGVector(dx: f.minX + cx * k, dy: f.minY + (cy + dy) * k)).tap()
                return (true, hit)
            }
            let s0 = state()
            let t0 = tapButton(dy: 0)
            XCTAssertTrue(t0.tapped && t0.hit, "the button where the page draws it (\(size)): \(s0)")
            let opened = waitFor(2) { ((state()["label"] as? String) ?? "").hasPrefix("Hide") }
            let s1 = state()
            shot("9l-strip-open-\(size)")
            XCTAssertTrue(opened, "opened at once (\(size)): \(s0) -> \(s1)")
            XCTAssertGreaterThan(s1["rows"] as? Int ?? 0, 0, "its list shows (\(size)): \(s1)")
            // Closed by a tap 18 px above the button's centre (inside its 44 px hit area).
            let t1 = tapButton(dy: -18)
            XCTAssertTrue(t1.hit, "18 px above the centre is still the button (its 44 px hit area) at \(size)")
            let closed = waitFor(2) { ((state()["label"] as? String) ?? "").hasPrefix("Show") }
            shot("9l-strip-closed-\(size)")
            XCTAssertTrue(closed, "closed by a tap inside the hit area (\(size)): \(state())")
            print("STRIP \(size) \(s0) \(s1) \(state())")
            app.terminate()
        }
    }

    /// Settings > Network debug: its switch tapped once, then back to the Machines tab. The switch is
    /// hidden until the version number is tapped five times in a row.
    func setNetworkDebug() {
        app.showHomeTab("Settings", 20)
        // The list makes its rows as they scroll in: below the Terminal and Security sections the
        // switch can start below the screen.
        let sw = el("settings.networkDebug")
        if !sw.waitForExistence(timeout: 2) {
            let version = el("settings.version")
            for _ in 0..<6 where !version.waitForExistence(timeout: 1) || !version.isHittable { app.swipeUp() }
            wait(version, 10, "the version number")
            for _ in 0..<5 { version.tap() }
        }
        for _ in 0..<4 where !sw.waitForExistence(timeout: 2) { app.swipeUp() }
        wait(sw, 10, "the Network debug switch")
        if !sw.isHittable { app.swipeUp() }
        if sw.switches.firstMatch.exists { sw.switches.firstMatch.tap() } else { sw.tap() }
        app.showHomeTab("Machines")
    }

    /// The shown chat page's list: items, rows drawn inside the list's box, its mask and opacity.
    func listProbe() -> [String: Any] {
        pageJSON("""
        (()=>{const sc=document.getElementById('scroller'),cs=getComputedStyle(sc),s=sc.getBoundingClientRect();
        const rows=[...document.querySelectorAll('#rows > .row')].filter(r=>{const b=r.getBoundingClientRect();return b.height>0&&b.bottom>s.top+4&&b.top<s.bottom-4&&r.textContent.trim().length>0;});
        let items=0,d={};try{d=JSON.parse(yahuiChat.debug());items=d.items||0}catch(e){}
        return JSON.stringify({items,rendered:d.rendered,rowsN:d.rows,loaded:d.loaded,st:sc.scrollTop,sh:sc.scrollHeight,ch:sc.clientHeight,visibleRows:rows.length,listH:s.height,mask:cs.maskImage||cs.webkitMaskImage||'none',opacity:cs.opacity,
        zoom:document.documentElement.style.zoom||'',listBottom:document.documentElement.style.getPropertyValue('--list-bottom'),dockH:document.documentElement.style.getPropertyValue('--dock-h')})})()
        """)
    }

    /// The share of pixels in the web view's area above `maxY` (screen points; below the top bar) that
    /// differ clearly from the area's most common colour: 0 for an empty (or fully transparent) list.
    func inkFraction(_ web: XCUIElement, above maxY: CGFloat) -> Double {
        guard let cg = XCUIScreen.main.screenshot().image.cgImage else { return 0 }
        let scale = CGFloat(cg.width) / app.windows.firstMatch.frame.width
        let r = CGRect(x: web.frame.minX, y: web.frame.minY + 8, width: web.frame.width, height: max(0, maxY - web.frame.minY - 16))
        guard r.height > 20, let crop = cg.cropping(to: CGRect(x: r.minX * scale, y: r.minY * scale, width: r.width * scale, height: r.height * scale)) else { return 0 }
        let w = crop.width, h = crop.height
        var px = [UInt8](repeating: 0, count: w * h * 4)
        guard let ctx = CGContext(data: &px, width: w, height: h, bitsPerComponent: 8, bytesPerRow: w * 4, space: CGColorSpaceCreateDeviceRGB(),
                                  bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue) else { return 0 }
        ctx.draw(crop, in: CGRect(x: 0, y: 0, width: w, height: h))
        var counts: [UInt32: Int] = [:]
        for i in stride(from: 0, to: px.count, by: 16) { counts[UInt32(px[i]) << 16 | UInt32(px[i + 1]) << 8 | UInt32(px[i + 2]), default: 0] += 1 }
        guard let bg = counts.max(by: { $0.value < $1.value })?.key else { return 0 }
        let br = Int(bg >> 16 & 255), bgG = Int(bg >> 8 & 255), bb = Int(bg & 255)
        var ink = 0, n = 0
        for i in stride(from: 0, to: px.count, by: 16) {
            n += 1
            if abs(Int(px[i]) - br) + abs(Int(px[i + 1]) - bgG) + abs(Int(px[i + 2]) - bb) > 90 { ink += 1 }
        }
        return n > 0 ? Double(ink) / Double(n) : 0
    }

    // 4. The terminal (patched GhosttyKit for iOS): a shell pane shows its
    // live terminal; typing on the software keyboard reaches the pane (the
    // screen read back through Ghostty and Herdr's own read agree); the key
    // bar's ⌃ (latched) + c, arrows and Esc; paste from the edit menu; the
    // terminal resizes when the keyboard hides (stty size); an agent pane
    // switches to its terminal (keyboard and key bar up) and back to the chat.
    func test4TerminalAndSwitch() throws {
        launch()
        openChatWorkspace()
        select(tab: "rich")
        openSwitcher()
        let tiles = app.descendants(matching: .any).matching(NSPredicate(format: "identifier BEGINSWITH 'switcher.tile.'"))
        let shell = try XCTUnwrap(tiles.allElementsBoundByIndex.first { !$0.label.contains("Claude") })
        shell.tap()
        let term = wait(el("terminal.surface"), 30, "the shell pane's terminal")
        func screen() -> String { term.value as? String ?? "" }
        XCTAssertTrue(waitFor(20) { screen().contains("$") || screen().contains("%") || screen().contains("#") }, "a prompt on the screen: \(screen())")
        shot("t1-terminal")
        assertGridFits("the shell's terminal")
        // Scrollback: the screen moves with a drag and comes back.
        term.tap()
        let kb = wait(app.keyboards.firstMatch, 10, "the software keyboard")
        wait(el("terminal.keyBar"), 5, "the key bar above the keyboard")
        XCTAssertTrue(term.frame.maxY <= kb.frame.minY + 60, "the terminal ends above the keyboard and its bar")
        assertGridFits("the shell's terminal with the keyboard up")
        let n = Int(Date().timeIntervalSince1970) % 100000
        app.typeText("echo yahui-ios-\(n)\n")
        XCTAssertTrue(waitFor(15) { screen().components(separatedBy: "yahui-ios-\(n)").count >= 3 }, "the command and its output on the screen: \(screen())")
        XCTAssertTrue(herdrRead().contains("yahui-ios-\(n)"), "Herdr's own read has it too")
        // The key bar: ⌃ latched shows the capsule, then c interrupts a sleep.
        app.typeText("sleep 30\n")
        sleep(1)
        el("terminal.mod.2").tap()
        sleep(1)
        shot("t2-keybar-ctrl")
        XCTAssertEqual(el("terminal.mod.2").value as? String, "latched", "⌃ latched")
        let combo = app.staticTexts.matching(NSPredicate(format: "label CONTAINS 'next key'")).firstMatch
        wait(combo, 5, "the pending combination")
        app.typeText("c")
        XCTAssertTrue(waitFor(10) { screen().contains("^C") }, "⌃C reached the shell: \(screen())")
        XCTAssertTrue(waitFor(5) { !combo.exists }, "the latched ⌃ released after one key")
        // Up recalls the last command; Esc and a second ⌃C clear it.
        el("terminal.key.Up").tap()
        XCTAssertTrue(waitFor(10) { (screen().components(separatedBy: "\n").last { !$0.trimmingCharacters(in: .whitespaces).isEmpty } ?? "").contains("sleep 30") },
                      "↑ recalled the command: \(screen())")
        el("terminal.mod.2").tap(); app.typeText("c")
        // Paste from the edit menu.
        UIPasteboard.general.string = "echo pasted-\(n)"
        term.press(forDuration: 1.2)
        let paste = app.descendants(matching: .any).matching(NSPredicate(format: "label == 'Paste' AND (elementType == %d OR elementType == %d)",
                                                                       XCUIElement.ElementType.menuItem.rawValue, XCUIElement.ElementType.button.rawValue)).firstMatch
        wait(paste, 5, "Paste in the edit menu").tap()
        app.typeText("\n")
        XCTAssertTrue(waitFor(10) { screen().components(separatedBy: "pasted-\(n)").count >= 3 }, "the paste ran: \(screen())")
        // Size: with the keyboard up, then hidden (••• › hide keyboard).
        app.typeText("clear; stty size\n")
        XCTAssertTrue(waitFor(10) { stty(screen()) != nil }, "stty size: \(screen())")
        let up = stty(screen())!
        wait(el("terminal.hideKeyboard"), 5).tap()
        XCTAssertTrue(waitFor(5) { !app.keyboards.firstMatch.exists }, "the keyboard hid")
        sleep(2)
        try run("clear; stty size")
        XCTAssertTrue(waitFor(15) { (stty(screen()).map { $0.rows > up.rows }) ?? false }, "more rows without the keyboard: \(up) then \(screen())")
        shot("t3-terminal-full")
        assertGridFits("the shell's terminal after the keyboard hid")
        // An agent pane: its terminal through the pane menu, keyboard and bar up; then Chat.
        // The tile's menu (a long press; a press read as a tap selects the pane: try again).
        for _ in 0..<3 {
            if app.buttons["Show Terminal"].exists { break }
            if !el("switcher.done").exists { openSwitcher() }
            let tile = try XCTUnwrap(tiles.allElementsBoundByIndex.first { $0.label.contains("Claude") })
            tile.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.3)).press(forDuration: 1.5)
            _ = app.buttons["Show Terminal"].waitForExistence(timeout: 3)
        }
        wait(app.buttons["Show Terminal"], 5).tap()
        wait(el("terminal.surface"), 20, "the agent's terminal")
        XCTAssertTrue(app.keyboards.firstMatch.waitForExistence(timeout: 10), "Open terminal: the keyboard is up")
        wait(el("terminal.keyBar"), 5, "with the key bar")
        XCTAssertTrue(waitFor(15) { (self.el("terminal.surface").value as? String ?? "").contains("chat-agent") }, "the agent's screen")
        shot("t4-agent-terminal")
        assertGridFits("the agent's terminal")
        menu("toGUI")
        wait(app.webViews.firstMatch, 10, "the chat again")
    }

    /// `rows cols` printed by stty size (the last such line on the screen).
    func stty(_ s: String) -> (rows: Int, cols: Int)? {
        for line in s.components(separatedBy: "\n").reversed() {
            let p = line.trimmingCharacters(in: .whitespaces).split(separator: " ")
            if p.count == 2, let r = Int(p[0]), let c = Int(p[1]) { return (r, c) }
        }
        return nil
    }

    /// The shown terminal's grid, as the server pinned it, fits the area its host has between
    /// the top bar and the keyboard or the home indicator: a taller grid hid its last rows
    /// (the prompt, an agent's input box). Read through PhoneDebugBridge's geometry;
    /// waits for the size the server pins after a resize.
    func assertGridFits(_ what: String) {
        var last: [String: Any] = [:]
        func fits() -> Bool {
            let g = geometryJSON()
            guard let s = (g["surfaces"] as? [[String: Any]])?.first(where: { $0["host"] != nil }),
                  let pinned = s["pinned"] as? [Double], let cell = s["cell_px"] as? [Double],
                  let host = s["host"] as? [Double], let scale = s["scale"] as? Double, scale > 0 else { last = g; return false }
            last = s
            return pinned[0] * cell[0] / scale <= host[0] + 0.5 && pinned[1] * cell[1] / scale <= host[1] + 0.5
        }
        XCTAssertTrue(waitFor(10) { fits() }, "\(what): the pinned grid fits its host: \(last)")
    }

    /// Herdr's own read of the shell pane (the test stack).
    func herdrRead() -> String {
        guard let ctl = env["YAHUI_CTL"] else { return "" }
        let out = ctl + "/read.out"
        try? FileManager.default.removeItem(atPath: out)
        FileManager.default.createFile(atPath: ctl + "/read", contents: Data())
        _ = waitFor(10) { FileManager.default.fileExists(atPath: out) }
        return (try? String(contentsOfFile: out, encoding: .utf8)) ?? ""
    }

    /// Herdr types a command into the shell pane (the test stack).
    func run(_ command: String) throws {
        guard let ctl = env["YAHUI_CTL"] else { throw XCTSkip("no control directory") }
        FileManager.default.createFile(atPath: ctl + "/run", contents: Data(command.utf8))
        _ = waitFor(10) { !FileManager.default.fileExists(atPath: ctl + "/run") }
    }

    // 5. Restoration: reopening the app returns to the same pane.
    func test5Restore() {
        launch()
        openChatWorkspace()
        select(tab: "long")
        app.terminate()
        launch()
        wait(el("pane.tabCapsule"), 30, "the pane screen after relaunch")
        XCTAssertTrue(waitFor(20) { self.tabTitle() == "long" }, "the same tab after relaunch")
    }

    // 1 (cont.). Reconnect after backgrounding and after the hub goes away.
    func test6Reconnect() throws {
        launch()
        openChatWorkspace()
        select(tab: "rich")
        XCUIDevice.shared.press(.home)
        sleep(3)
        app.activate()
        wait(el("pane.tabCapsule"), 10)
        guard let ctl = env["YAHUI_CTL"] else { throw XCTSkip("no control directory: the hub restart is not scripted here") }
        let fm = FileManager.default
        try? fm.removeItem(atPath: ctl + "/hub-back")
        fm.createFile(atPath: ctl + "/hub-down", contents: Data())
        // The capsule says so while the hub is away (the library retries every ≤5 s).
        let reconnecting = waitFor(20) { self.el("pane.tabCapsule").label.contains("Reconnecting") || self.el("pane.tabCapsule").label.contains("Offline") }
        shot("07-reconnecting")
        XCTAssertTrue(waitFor(60) { fm.fileExists(atPath: ctl + "/hub-back") }, "the hub came back (the test stack)")
        XCTAssertTrue(waitFor(30) { !self.el("pane.tabCapsule").label.contains("Reconnecting") && !self.el("pane.tabCapsule").label.contains("Offline") },
                      "connected again without a restart of the app")
        XCTAssertTrue(reconnecting, "the connection state was visible while the hub was away")
        // Still usable: the chat page and the composer.
        let web = wait(app.webViews.firstMatch, 15)
        XCTAssertTrue(waitFor(20) { web.staticTexts.count > 3 })
    }

    // Dark appearance and a large text size (screenshot only).
    func test7DarkLargeText() {
        launch(["-appearanceTheme", "dark", "-UIPreferredContentSizeCategoryName", "UICTContentSizeCategoryXL"])
        openChatWorkspace()
        select(tab: "rich")
        let web = wait(app.webViews.firstMatch, 15)
        XCTAssertTrue(waitFor(20) { web.staticTexts.count > 3 })
        shot("08-chat-dark")
        el("pane.back").tap()
        wait(el("home.row.chat-agents"), 10)
        shot("09-home-dark")
    }

    // 7b. The chat pane fills the screen at every text size (once on a real iPhone the page
    // ended about 15% short of the right edge with a big empty area under the composer). The web
    // view spans the screen's width under the top bar down to the home indicator; the page's own
    // layout fills the web view (its width and height in CSS px times the zoom are the view's);
    // the composer reaches the right gutter and sits at the bottom.
    func test7bChatFillsTheScreen() {
        for size in ["UICTContentSizeCategoryXS", "UICTContentSizeCategoryL", "UICTContentSizeCategoryXXXL"] {
            launch(["-UIPreferredContentSizeCategoryName", size])
            openChatWorkspace()
            select(tab: "rich")
            let web = wait(app.webViews.firstMatch, 15, "the chat page")
            XCTAssertTrue(waitFor(20) { web.staticTexts.count > 3 })
            let composer = wait(self.composer("composer.field"), 15, "the message box's field")
            sleep(1)
            let win = app.windows.firstMatch.frame
            let p = pageJSON("(()=>JSON.stringify({iw:innerWidth,ih:innerHeight,cw:document.documentElement.clientWidth,ch:document.documentElement.clientHeight,vw:visualViewport.width,vh:visualViewport.height,vs:visualViewport.scale}))()")
            let g = geometryJSON()
            // The box as laid out (its accessibility frame starts at its first control, below the status line
            // and the glass's edge): the glass with the space kept around it.
            let b = ((g["composer"] as? [String: Any])?["box"] as? [Double]).flatMap { $0.count == 4 ? CGRect(x: $0[0], y: $0[1], width: $0[2], height: $0[3]) : nil }
            let detail = "\(size) window=\(win) web=\(web.frame) composer=\(composer.frame) box=\(b.map { "\($0)" } ?? "-") page=\(p) native=\(g["chat"] ?? "-")"
            print("CHATGEOMETRY \(detail)")
            shot("07b-chat-\(size)")
            XCTAssertEqual(web.frame.minX, win.minX, accuracy: 1, "the web view starts at the left edge: \(detail)")
            XCTAssertEqual(web.frame.maxX, win.maxX, accuracy: 1, "the web view reaches the right edge: \(detail)")
            // The page ends at the box's top; the box at the bottom.
            if let b {
                XCTAssertEqual(web.frame.maxY, b.minY, accuracy: 1, "the web view reaches the box: \(detail)")
                XCTAssertGreaterThanOrEqual(b.maxY, win.maxY - 50, "the box reaches the bottom: \(detail)")
            } else {
                XCTFail("no layout of the message box (YAHUI_CTL, PhoneDebugBridge): \(detail)")
            }
            XCTAssertGreaterThanOrEqual(composer.frame.maxX, win.maxX - 70, "the composer's field reaches the right gutter: \(detail)")
            XCTAssertLessThanOrEqual(composer.frame.maxX, win.maxX, "the composer's field stays on screen: \(detail)")
            XCTAssertGreaterThanOrEqual(composer.frame.maxY, win.maxY - 140, "the composer sits at the bottom: \(detail)")
            if let zoom = (g["chat"] as? [String: Any])?["page_zoom"] as? Double, let iw = p["iw"] as? Double, let ih = p["ih"] as? Double {
                XCTAssertEqual(iw * zoom, web.frame.width, accuracy: 2, "the page's width fills the web view: \(detail)")
                XCTAssertEqual(ih * zoom, web.frame.height, accuracy: 2, "the page's height fills the web view: \(detail)")
            } else {
                XCTFail("no page or native geometry: \(detail)")
            }
            app.terminate()
        }
    }

    func geometryJSON() -> [String: Any] {
        guard let dir = env["YAHUI_CTL"] else { return [:] }
        let out = dir + "/geometry.out"
        try? FileManager.default.removeItem(atPath: out)
        ctl("geometry", "")
        _ = waitFor(5) { FileManager.default.fileExists(atPath: out) }
        guard let d = FileManager.default.contents(atPath: out), let o = try? JSONSerialization.jsonObject(with: d) as? [String: Any] else { return [:] }
        return o
    }

    // MARK: - The tab pager (drag the tab capsule)

    /// A file in the control directory (the test stack acts on it).
    func ctl(_ name: String, _ content: String? = "") {
        guard let dir = env["YAHUI_CTL"] else { return }
        let p = dir + "/" + name
        if let content { FileManager.default.createFile(atPath: p, contents: Data(content.utf8)) } else { try? FileManager.default.removeItem(atPath: p) }
    }

    /// A script in the shown chat page (debug builds: PhoneDebugBridge); its result as text.
    func page(_ js: String, _ t: TimeInterval = 10) -> String? {
        guard let dir = env["YAHUI_CTL"] else { return nil }
        let out = dir + "/eval.out"
        try? FileManager.default.removeItem(atPath: out)
        FileManager.default.createFile(atPath: dir + "/eval.js", contents: Data(js.utf8))
        guard waitFor(t, { FileManager.default.fileExists(atPath: out) }) else { return nil }
        return try? String(contentsOfFile: out, encoding: .utf8)
    }

    func pageJSON(_ js: String) -> [String: Any] {
        guard let s = page(js), let d = s.data(using: .utf8), let o = try? JSONSerialization.jsonObject(with: d) as? [String: Any] else { return [:] }
        return o
    }

    /// Native points per unit of the page's `getBoundingClientRect` in `web`. The page's CSS zoom (the
    /// text size) is not always in the boxes: the iPhone's WebKit gives them without it (at XS a box of
    /// 44 is drawn 38 pt) while `innerWidth` is in the web view's own px. `zf`: the zoom the boxes do
    /// not carry; the web view's px per viewport px: its frame width over `innerWidth`.
    func pagePoints(_ web: XCUIElement) -> Double {
        let s = pageJSON("(()=>{const p=document.createElement('div');p.style.cssText='position:absolute;visibility:hidden;left:0;top:0;width:100px;height:100px';"
                         + "document.body.appendChild(p);const m=p.getBoundingClientRect().height/100;p.remove();"
                         + "return JSON.stringify({zf:(parseFloat(document.documentElement.style.zoom)||1)/(m||1),iw:innerWidth})})()")
        guard let zf = s["zf"] as? Double, let iw = s["iw"] as? Double, iw > 0 else { return 1 }
        return Double(web.frame.width) / iw * zf
    }

    /// Taps the page element `selector` (the `index`th match) where the page
    /// draws it: the web view's frame plus the page's own box in native points (`pagePoints`).
    @discardableResult
    func tapPage(_ web: XCUIElement, _ selector: String, index: Int = 0) -> Bool {
        let js = "yahuiChat.frames(\(String(data: try! JSONEncoder().encode(selector), encoding: .utf8)!))"
        guard let s = page(js), let d = s.data(using: .utf8),
              let a = try? JSONSerialization.jsonObject(with: d) as? [[String: Any]], a.count > index,
              let x = a[index]["x"] as? Double, let y = a[index]["y"] as? Double,
              let w = a[index]["w"] as? Double, let h = a[index]["h"] as? Double, w > 0, h > 0 else { return false }
        let k = pagePoints(web)
        let origin = app.windows.firstMatch.coordinate(withNormalizedOffset: .zero)
        origin.withOffset(CGVector(dx: Double(web.frame.minX) + (x + w / 2) * k, dy: Double(web.frame.minY) + (y + h / 2) * k)).tap()
        return true
    }

    /// Taps `selector` once it holds still (a conversation that streams moves its rows: a tap measured a
    /// moment before lands elsewhere). Waits up to `timeout` for two equal frames 0.4 s apart.
    @discardableResult
    func tapPageStable(_ web: XCUIElement, _ selector: String, index: Int = 0, timeout: TimeInterval = 15) -> Bool {
        let js = "yahuiChat.frames(\(String(data: try! JSONEncoder().encode(selector), encoding: .utf8)!))"
        let end = Date().addingTimeInterval(timeout)
        var last: String?
        while Date() < end {
            let now = page(js)
            if let now, now == last, now != "[]" { return tapPage(web, selector, index: index) }
            last = now
            RunLoop.current.run(until: Date().addingTimeInterval(0.4))
        }
        return tapPage(web, selector, index: index)
    }

    func pagerState() -> (commits: Int, catches: Int) {
        let v = el("pane.pagerState").value as? String ?? ""
        let n = v.split(separator: " ").map { $0.split(separator: "=").last.flatMap { Int($0) } ?? -1 }
        return (n.first ?? -1, n.count > 1 ? n[1] : -1)
    }

    /// A drag on the capsule from `from` (0…1 across it) by `dx` points.
    func dragCapsule(from: CGFloat, dx: CGFloat, velocity: XCUIGestureVelocity = .slow, hold: TimeInterval = 0.4) {
        let cap = el("pane.tabCapsule")
        // The current capsule: between the back and pane buttons (52 each), less a peek and a gap.
        let f = cap.frame
        let inner: CGFloat = 52 + 14 + 8
        let w = f.width - 2 * inner
        let start = app.coordinate(withNormalizedOffset: .zero).withOffset(CGVector(dx: f.minX + inner + w * from, dy: f.midY))
        start.press(forDuration: 0.05, thenDragTo: start.withOffset(CGVector(dx: dx, dy: 0)), withVelocity: velocity, thenHoldForDuration: hold)
    }

    // 8. The tab pager: content and capsule follow the finger; a release past
    // half the page (or a flick) settles on the neighbour, a shorter one goes
    // back; the edges rubber-band; a touch catches a settle; the page is the
    // same live page (not reloaded, not laid out again per frame); the
    // keyboard goes when a drag starts; the pane map follows the tab.
    func test8TabPager() throws {
        launch()
        openChatWorkspace()
        select(tab: "long")
        let web = wait(app.webViews.firstMatch, 15, "the long tab's chat page")
        XCTAssertTrue(waitFor(20) { web.staticTexts.count > 3 }, "the page has its history")
        XCTAssertTrue(el("pane.map").exists, "one pane: the pane button is there too (always shown)")
        let marked = page("window.__pagerMark = 7; window.__resizes = 0; addEventListener('resize', () => window.__resizes++); 'ok'")
        XCTAssertEqual(marked, "ok", "the page answers the test bridge")
        // The keyboard goes when a drag starts.
        let composer = wait(self.composer("composer.field"), 10, "the message box")
        sleep(1)  // the tab list's closing animation
        composer.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5)).tap()
        wait(app.keyboards.firstMatch, 10, "the keyboard")
        XCTAssertFalse(app.buttons["Done"].exists || app.toolbars.buttons["Done"].exists, "no WebKit form bar (previous / next / Done) above the keyboard")
        shot("p0-composer-no-form-bar")
        var before = pagerState()

        // Stop mid-way: the pages stay where the finger holds them (frames by the host).
        ctl("record", "p-pager")
        ctl("shoot", "p1-mid-drag")
        dragCapsule(from: 0.9, dx: -150, hold: 1.2)
        ctl("shoot", nil)
        XCTAssertTrue(waitFor(5) { !self.app.keyboards.firstMatch.exists }, "the keyboard went when the drag started")
        XCTAssertTrue(waitFor(3) { self.tabTitle() == "long" }, "released short of half without speed: back to the same tab")
        XCTAssertEqual(pagerState().commits, before.commits, "no tab change")
        // From here the keyboard stays down: any resize of the page would be the pager's.
        sleep(1)
        XCTAssertEqual(page("window.__resizes = 0; yahuiChat.monitor(true); 'ok'"), "ok")

        // Complete: past half, slowly → the next tab, once.
        dragCapsule(from: 0.95, dx: -300, hold: 0.3)
        XCTAssertTrue(waitFor(5) { self.tabTitle() == "empty" }, "past half: the next tab (\(tabTitle()))")
        XCTAssertEqual(pagerState().commits, before.commits + 1, "the selection changed exactly once")
        // Last tab, dragged outward short of the new-tab capsule's armed point (further, letting go opens a new
        // tab): rubber band, stays.
        ctl("shoot", "p2-edge")
        dragCapsule(from: 0.9, dx: -45, hold: 0.6)
        ctl("shoot", nil)
        XCTAssertTrue(waitFor(3) { self.tabTitle() == "empty" }, "the last tab stays")
        XCTAssertEqual(pagerState().commits, before.commits + 1)

        // A flick: short and fast → the previous tab; the long page is the same page.
        dragCapsule(from: 0.3, dx: 90, velocity: XCUIGestureVelocity(1800), hold: 0)
        XCTAssertTrue(waitFor(5) { self.tabTitle() == "long" }, "a flick: the previous tab (\(tabTitle()))")
        XCTAssertEqual(page("String(window.__pagerMark)"), "7", "the same page, not loaded again")
        XCTAssertEqual(page("String(window.__resizes)"), "0", "not laid out again (no resize) by the drags")
        _ = page("yahuiChat.monitor(false)")
        // Frames of the shown page during one held drag (the simulator's own
        // rendering on a headless Mac: recorded, not a device measurement).
        _ = page("yahuiChat.monitor(true); 'ok'")
        dragCapsule(from: 0.9, dx: -150, hold: 1.0)
        let stats = pageJSON("yahuiChat.monitor(false)")
        print("PAGER frames during a held drag: \(stats)")
        XCTAssertGreaterThan(stats["frames"] as? Int ?? -1, 0, "the page kept drawing during the drag: \(stats)")
        XCTAssertEqual(page("String(window.__resizes)"), "0", "still no resize")
        XCTAssertTrue(waitFor(3) { self.tabTitle() == "long" }, "held short: the same tab")

        // To the first tab (two panes: the pane map follows), then outward: rubber band.
        dragCapsule(from: 0.05, dx: 300, hold: 0.2)
        XCTAssertTrue(waitFor(5) { self.tabTitle() == "rich" }, "past half: the previous tab (\(tabTitle()))")
        XCTAssertTrue(el("pane.map").waitForExistence(timeout: 5), "the pane button of the two-pane tab")
        dragCapsule(from: 0.1, dx: 250, hold: 0.4)
        XCTAssertTrue(waitFor(3) { self.tabTitle() == "rich" }, "the first tab stays")

        // Catch during the settle: a flick toward the next tab (the tab changes
        // on release), then a touch right away that drags back; the spring is
        // caught and the drag goes back to the first tab: two changes.
        before = pagerState()
        dragCapsule(from: 0.6, dx: -60, velocity: XCUIGestureVelocity(1400), hold: 0)
        dragCapsule(from: 0.2, dx: 260, velocity: .slow, hold: 0.3)
        let after = pagerState()
        XCTAssertTrue(waitFor(3) { self.tabTitle() == "rich" }, "dragged back: the first tab again")
        XCTAssertEqual(after.commits, before.commits + 2, "on to the next tab on release, back on the drag back")
        if after.catches == before.catches {
            // The second touch came after the spring arrived (the runner's latency): the drag back is a plain one.
            print("PAGER catch not driven: the spring had arrived before the second touch")
        }
        ctl("record", nil)
        shot("p3-after-pager")
    }

    // 8c. The tab pager draws the neighbour tabs' chats beside the shown one, message box included: only the
    // shown page's box is "composer.box", the neighbours' are "composer.box.neighbour" (hidden from VoiceOver),
    // and only the shown box's controls are on the screen, at rest and after a tab switch (a test's tap once went
    // to a neighbour's field one page to the side). XCUITest's tree also lists views hidden from accessibility
    // (iOS 26.3: the task sheet's hidden chevrons are there too), so the neighbours' boxes are counted by name and
    // their controls by where they are.
    func test8cOnlyTheShownBoxIsListed() throws {
        launch()
        openChatWorkspace()
        let window = app.windows.firstMatch.frame
        func onScreen(_ id: String) -> Int {
            app.descendants(matching: .any).matching(identifier: id).allElementsBoundByIndex.filter { window.intersects($0.frame) }.count
        }
        func check(_ when: String) {
            XCTAssertTrue(waitFor(5) { self.count("composer.box") == 1 }, "\(when): one message box: \(count("composer.box"))")
            XCTAssertEqual(count("composer.box.neighbour"), 2, "\(when): both neighbours' boxes are named as such")
            XCTAssertEqual(onScreen("composer.field"), 1, "\(when): one message field on the screen")
            XCTAssertLessThanOrEqual(onScreen("composer.add"), 1, "\(when): at most one \"+\" on the screen")
            let field = composer("composer.field")
            XCTAssertEqual(field.elementType, .textField, "\(when): the shown box's field is the text field")
            XCTAssertTrue(window.contains(field.frame), "\(when): the shown box's field is on the screen: \(field.frame) in \(window)")
        }
        // "long" is the middle tab: both neighbours are chats.
        select(tab: "long")
        wait(composer("composer.field"), 15, "the message box")
        check("long")
        select(tab: "rich")
        wait(composer("composer.field"), 15, "the rich tab's message box")
        // rich is the first tab: long beside it, and empty, now two away, keeps the page it loaded (the pager keeps five).
        XCTAssertTrue(waitFor(5) { self.count("composer.box.neighbour") == 2 }, "rich: long's box and empty's: \(count("composer.box.neighbour"))")
        XCTAssertTrue(waitFor(5) { self.count("composer.box") == 1 }, "after the switch, one message box: \(count("composer.box"))")
        XCTAssertEqual(onScreen("composer.field"), 1, "after the switch, one message field on the screen")
        XCTAssertLessThanOrEqual(onScreen("composer.add"), 1, "after the switch, at most one \"+\" on the screen")
        let field = composer("composer.field")
        XCTAssertEqual(field.elementType, .textField, "after the switch, the shown box's field is the text field")
        XCTAssertTrue(window.contains(field.frame), "the listed field is the shown page's: \(field.frame) in \(window)")
    }

    // 8b. The neighbour is the real pane: a terminal tab beside a chat tab
    // shows its live terminal while dragging (frames by the host), and
    // Reduce Motion still switches (cross-fade).
    func test8bTerminalNeighbourAndReduceMotion() throws {
        launch()
        openChatWorkspace()
        select(tab: "rich")
        // The rich tab's shell pane: a terminal in the tab before long.
        openSwitcher()
        let tiles = app.descendants(matching: .any).matching(NSPredicate(format: "identifier BEGINSWITH 'switcher.tile.'"))
        let shell = try XCTUnwrap(tiles.allElementsBoundByIndex.first { !$0.label.contains("Claude") })
        shell.tap()
        wait(el("terminal.surface"), 30, "the shell pane's terminal")
        dragCapsule(from: 0.95, dx: -300, hold: 0.2)
        XCTAssertTrue(waitFor(5) { self.tabTitle() == "long" }, "the next tab")
        sleep(1)
        ctl("shoot", "p4-terminal-neighbour")
        dragCapsule(from: 0.05, dx: 150, hold: 1.2)
        ctl("shoot", nil)
        XCTAssertTrue(waitFor(3) { self.tabTitle() == "long" }, "held short: stays")
        dragCapsule(from: 0.05, dx: 300, hold: 0.2)
        XCTAssertTrue(waitFor(5) { self.tabTitle() == "rich" }, "back on the rich tab")
        XCTAssertTrue(el("terminal.surface").waitForExistence(timeout: 10), "its terminal, at once")
        // Back to its chat pane for the later tests.
        openSwitcher()
        let claude = try XCTUnwrap(tiles.allElementsBoundByIndex.first { $0.label.contains("Claude") })
        claude.tap()
        // Reduce Motion: a drag still switches tabs (cross-fade, no slide).
        app.terminate()
        launch(["-YahuiReduceMotion"])
        wait(el("pane.tabCapsule"), 30)
        select(tab: "rich")
        dragCapsule(from: 0.95, dx: -300, hold: 0.2)
        XCTAssertTrue(waitFor(5) { self.tabTitle() == "long" }, "Reduce Motion: switched")
        // VoiceOver's adjustable capsule: the same tabs by increment / decrement (accessibility action names).
        XCTAssertTrue(el("pane.tabCapsule").isHittable)
    }

    /// The app's terminal views of tabs (PhoneDebugBridge's geometry): the shown one, the hidden ones and those
    /// opening in the background, each as its tab and its own identity; and how many views the app closed.
    func views() -> (shown: [String: String]?, hidden: [[String: String]], warming: [[String: String]], closed: Int) {
        let v = geometryJSON()["views"] as? [String: Any] ?? [:]
        return (v["shown"] as? [String: String], v["hidden"] as? [[String: String]] ?? [], v["warming"] as? [[String: String]] ?? [],
                v["closed"] as? Int ?? -1)
    }

    // 8d. A tab has a terminal view only while the pane shown of it is drawn as a terminal: picking the tab's chat
    // pane in the switcher closes the shell's view (none of the tab is kept hidden); the agent pane's Show Terminal
    // opens one and Show Chat closes it; a held drag toward a chat tab opens no view; a swipe to the chat tab hides
    // the shell's view and a swipe back shows that same view again.
    func test8dTabViewFollowsTheShownPane() throws {
        launch()
        openChatWorkspace()
        select(tab: "rich")
        let tiles = app.descendants(matching: .any).matching(NSPredicate(format: "identifier BEGINSWITH 'switcher.tile.'"))
        func pick(claude: Bool) throws {
            openSwitcher()
            try XCTUnwrap(tiles.allElementsBoundByIndex.first { $0.label.contains("Claude") == claude }, "the tile").tap()
        }
        func none(of tab: String) -> Bool {
            let v = views()
            return v.shown == nil && !(v.hidden + v.warming).contains { $0["tab"] == tab }
        }
        try pick(claude: false)
        wait(el("terminal.surface"), 30, "the shell pane's terminal")
        XCTAssertTrue(waitFor(15) { self.views().shown?["tab"] != nil }, "the shell's view shown: \(views())")
        let rich = try XCTUnwrap(views().shown?["tab"])
        print("VIEWS8D shell \(Date())")

        try pick(claude: true)
        wait(app.webViews.firstMatch, 15, "the rich tab's chat")
        XCTAssertTrue(waitFor(5) { none(of: rich) }, "the chat pane picked: no view of the tab: \(views())")
        print("VIEWS8D chat-picked \(Date())")

        for _ in 0..<3 {
            if app.buttons["Show Terminal"].exists { break }
            if !el("switcher.done").exists { openSwitcher() }
            let tile = try XCTUnwrap(tiles.allElementsBoundByIndex.first { $0.label.contains("Claude") })
            tile.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.3)).press(forDuration: 1.5)
            _ = app.buttons["Show Terminal"].waitForExistence(timeout: 3)
        }
        wait(app.buttons["Show Terminal"], 5).tap()
        wait(el("terminal.surface"), 20, "the agent's terminal")
        XCTAssertTrue(waitFor(15) { self.views().shown?["tab"] == rich }, "Show Terminal: the tab's view shown: \(views())")
        print("VIEWS8D show-terminal \(Date())")
        menu("toGUI")
        wait(app.webViews.firstMatch, 10, "the chat again")
        XCTAssertTrue(waitFor(5) { none(of: rich) }, "Show Chat: no view of the tab: \(views())")
        print("VIEWS8D show-chat \(Date())")

        try pick(claude: false)
        wait(el("terminal.surface"), 30, "the shell pane's terminal again")
        XCTAssertTrue(waitFor(15) { self.views().shown?["tab"] == rich }, "the shell's view shown: \(views())")
        let shell = try XCTUnwrap(views().shown?["id"])
        let closed = views().closed
        print("VIEWS8D shell-again \(Date())")
        dragCapsule(from: 0.9, dx: -150, hold: 1.2)
        XCTAssertTrue(waitFor(3) { self.tabTitle() == "rich" }, "held short: rich")
        let held = views()
        XCTAssertTrue(held.hidden.isEmpty && held.warming.isEmpty && held.closed == closed, "a held drag toward long (a chat) opened no view: \(held)")
        print("VIEWS8D held-drag \(Date())")

        dragCapsule(from: 0.95, dx: -300, hold: 0.2)
        XCTAssertTrue(waitFor(5) { self.tabTitle() == "long" }, "the next tab")
        XCTAssertTrue(waitFor(5) { let v = self.views(); return v.shown == nil && v.hidden.contains { $0["id"] == shell } },
                      "on long: the shell's view hidden, not closed: \(views())")
        print("VIEWS8D swiped-away \(Date())")
        dragCapsule(from: 0.05, dx: 300, hold: 0.2)
        XCTAssertTrue(waitFor(5) { self.tabTitle() == "rich" }, "back on the rich tab")
        wait(el("terminal.surface"), 10, "its terminal")
        XCTAssertTrue(waitFor(5) { self.views().shown?["id"] == shell }, "back: the same view shown again: \(views())")
        print("VIEWS8D swiped-back \(Date())")
        // Back to its chat pane for the later tests.
        try pick(claude: true)
        wait(app.webViews.firstMatch, 15, "the rich tab's chat")
    }

    // 9. The terminal key bar: a latched ⌃ keeps its glyph (white on the
    // link fill); the row scrolls so the arrows are reachable; ••• opens the
    // more keys in a grid above the row and closes it again; hide keyboard
    // stays fixed at the row's end (on the iPad in landscape too).
    func test9KeyBar() throws {
        launch()
        openChatWorkspace()
        select(tab: "rich")
        openSwitcher()
        let tiles = app.descendants(matching: .any).matching(NSPredicate(format: "identifier BEGINSWITH 'switcher.tile.'"))
        try XCTUnwrap(tiles.allElementsBoundByIndex.first { !$0.label.contains("Claude") }).tap()
        let term = wait(el("terminal.surface"), 30)
        term.tap()
        wait(app.keyboards.firstMatch, 10)
        let ctrl = wait(el("terminal.mod.2"), 5, "⌃")
        let off = inkPixels(ctrl)
        ctrl.tap()
        XCTAssertEqual(ctrl.value as? String, "latched")
        let on = inkPixels(ctrl)
        shot("k1-ctrl-latched")
        XCTAssertGreaterThan(on, 20, "the latched ⌃ shows its glyph (light pixels on the fill): \(on), off \(off)")
        ctrl.tap()
        ctrl.tap()
        XCTAssertEqual(ctrl.value as? String, "off")
        // The row: the arrows reachable by scrolling it.
        let right = el("terminal.key.Right")
        XCTAssertTrue(right.exists)
        if !right.isHittable {
            el("terminal.keyRow").swipeLeft()
            sleep(1)
        }
        XCTAssertTrue(right.isHittable, "→ reachable (scrolled into view): \(right.frame) in \(app.windows.firstMatch.frame)")
        shot("k2-keybar-scrolled")
        right.tap()
        // ••• and hide keyboard stay at the row's trailing end, whatever the row's scroll.
        let more = el("terminal.more"), hide = el("terminal.hideKeyboard")
        XCTAssertTrue(more.isHittable && hide.isHittable, "••• and hide keyboard fixed on the row")
        XCTAssertGreaterThan(hide.frame.minX, more.frame.minX, "hide keyboard last")
        // ••• opens the more keys in a grid above the row; the row stays.
        let row = el("terminal.keyRow")
        let rowFrame = row.frame
        more.tap()
        XCTAssertEqual(more.value as? String, "open")
        let f12 = wait(el("terminal.key.F12"), 5, "F12 in the grid")
        let home = el("terminal.key.Home")
        XCTAssertTrue(f12.isHittable && home.isHittable && el("terminal.key.$").isHittable, "every more key without scrolling")
        XCTAssertLessThanOrEqual(f12.frame.maxY, row.frame.minY + 1, "the grid is above the row")
        XCTAssertEqual(row.frame.minY, rowFrame.minY, accuracy: 1, "the row stays where it was")
        XCTAssertTrue(el("terminal.mod.2").exists && hide.isHittable, "the row's keys and hide keyboard still there")
        XCTAssertTrue(term.frame.maxY <= el("terminal.key.|").frame.minY + 60, "the terminal ends above the grid")
        shot("k3-more-keys")
        // A grid key with a latched ⌃: sent like a typed key; the grid stays open.
        el("terminal.mod.2").tap()
        home.tap()
        XCTAssertEqual(el("terminal.mod.2").value as? String, "off", "the latched ⌃ went with the key")
        XCTAssertTrue(f12.exists, "the grid stays open after a key")
        // ⌃ Home leaves the tail of its sequence on the shell's line (";5H"): ⌃U clears the line, so the tests
        // that type a command into this shell later (the iPad's test2) start on an empty one.
        el("terminal.mod.2").tap()
        app.typeText("u")
        if env["YAHUI_CTL"] != nil {
            var line = ""
            XCTAssertTrue(waitFor(10) {
                line = self.herdrRead().components(separatedBy: "\n").last { !$0.trimmingCharacters(in: .whitespaces).isEmpty }?
                    .trimmingCharacters(in: .whitespaces) ?? ""
                return line == "$"
            }, "⌃U cleared the shell's line: \(line)")
        }
        // Landscape (the iPad; the iPhone is portrait only): hide keyboard still on the row.
        if UIDevice.current.userInterfaceIdiom == .pad {
            XCUIDevice.shared.orientation = .landscapeLeft
            sleep(2)
            shot("k4-more-keys-landscape")
            XCTAssertTrue(hide.isHittable && more.isHittable, "hide keyboard and ••• in landscape")
            XCTAssertTrue(el("terminal.key.F12").isHittable, "the grid in landscape, every key reachable")
            XCUIDevice.shared.orientation = .portrait
            sleep(2)
        }
        // ••• again closes the grid.
        more.tap()
        XCTAssertTrue(waitFor(5) { !self.el("terminal.key.F12").exists }, "the grid closed")
        XCTAssertEqual(more.value as? String, "closed")
        hide.tap()
        // Back to the chat pane.
        openSwitcher()
        try XCTUnwrap(tiles.allElementsBoundByIndex.first { $0.label.contains("Claude") }).tap()
    }

    /// Pixels of a key much lighter than its fill (the glyph on a dark or link fill) or much darker (on a white key).
    func inkPixels(_ e: XCUIElement) -> Int {
        guard let cg = e.screenshot().image.cgImage else { return 0 }
        let w = cg.width, h = cg.height
        var px = [UInt8](repeating: 0, count: w * h * 4)
        let ctx = CGContext(data: &px, width: w, height: h, bitsPerComponent: 8, bytesPerRow: w * 4,
                            space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)
        ctx?.draw(cg, in: CGRect(x: 0, y: 0, width: w, height: h))
        // The fill: the colour at the key's centre-left (inside, beside the glyph).
        func lum(_ i: Int) -> Int { (Int(px[i]) * 3 + Int(px[i + 1]) * 6 + Int(px[i + 2])) / 10 }
        let fill = lum(((h / 2) * w + w / 8) * 4)
        var n = 0
        for y in h / 4..<(3 * h / 4) { for x in w / 4..<(3 * w / 4) where abs(lum((y * w + x) * 4) - fill) > 90 { n += 1 } }
        return n
    }

    // 9c. Chat controls on iPhone, tapped: a request card (constructed on the
    // page as the Mac's chat checks do; its answer goes through the app and
    // the source, which refuses it in words), the `/` menu and the model /
    // effort chips.
    func test9cRequestsMenuChips() throws {
        launch()
        openChatWorkspace()
        select(tab: "rich")
        if !app.webViews.firstMatch.waitForExistence(timeout: 5) {
            // The tab's focused pane is its shell: the Claude pane.
            openSwitcher()
            let tiles = app.descendants(matching: .any).matching(NSPredicate(format: "identifier BEGINSWITH 'switcher.tile.'"))
            try XCTUnwrap(tiles.allElementsBoundByIndex.first { $0.label.contains("Claude") }).tap()
        }
        let web = wait(app.webViews.firstMatch, 15)
        XCTAssertTrue(waitFor(20) { web.staticTexts.count > 3 })
        // A request card.
        let req = #"{"id":"rq_constructed","kind":"permission","title":"Would you like to run the following command?","message":{"text":"Reason: constructed request for the iPhone checks"},"subject":{"command":"ls -la"},"options":[{"id":"o1","label":"Yes, proceed (y)","kind":"allow_once"},{"id":"o2","label":"No, and tell the agent what to do differently (esc)","kind":"reject_once"}]}"#
        let inject = "(()=>{const h=JSON.parse(yahuiChat.__headerJSON());window.__savedCaps=h.capabilities||{};const live=Object.assign({}, h.live||{activity:{state:'idle'}}, {requests:[\(req)]});"
            + "const caps=Object.assign({}, h.capabilities||{}); caps.available=[...(caps.available||[]).filter(x=>x!=='prompt.submit'),'request.answer'];"
            + "caps.unavailable=Object.assign({}, caps.unavailable||{}, {'prompt.submit':'request_pending'});"
            + "yahuiChat.apply({header:{live, capabilities:caps}}); return 'ok'})()"
        XCTAssertEqual(page(inject), "ok")
        let yes = web.buttons.matching(NSPredicate(format: "label CONTAINS 'Yes, proceed'")).firstMatch
        wait(yes, 10, "the request card's first option")
        shot("c1-request-card")
        XCTAssertTrue(yes.isHittable, "the option can be tapped")
        // The answer's result comes back from the app (after the client
        // library and the source): recorded here, as a live refresh may take
        // the constructed card away before the result shows on it.
        XCTAssertEqual(page("(()=>{const f=yahuiChat.answerResult;yahuiChat.answerResult=function(r){window.__answerResult=(typeof r==='string'?JSON.parse(r):r);return f.apply(this,arguments)};return 'ok'})()"), "ok")
        yes.tap()
        var result = ""
        let answered = waitFor(30) {
            result = self.page("JSON.stringify(window.__answerResult||null)") ?? ""
            return result.contains("requestId")
        }
        shot("c2-request-answered")
        XCTAssertTrue(answered, "the tap sent request.answer and its result came back: \(result)")
        XCTAssertTrue(result.contains("rq_constructed") && result.contains("\"optionId\":\"o1\""), "for this request and option: \(result)")
        _ = page("(()=>{const h=JSON.parse(yahuiChat.__headerJSON());yahuiChat.apply({header:{live:Object.assign({}, h.live||{}, {requests:[]}),capabilities:window.__savedCaps}});return 'ok'})()")
        XCTAssertTrue(waitFor(5) { !yes.exists }, "the card goes with the request")
        // The `/` menu: the agent's list when the source has one, else a constructed one.
        let composer = wait(self.composer("composer.field"), 10)
        sleep(1)
        // An earlier run's draft (drafts are kept per conversation) goes first.
        _ = page("(()=>{yahuiChat.composer.input('');return 'ok'})()")
        composer.tap()
        wait(app.keyboards.firstMatch, 10)
        composer.typeText("/")
        let typed = page("JSON.stringify(JSON.parse(yahuiChat.debug()).composer)") ?? ""
        print("COMPOSER after typing /: \(typed)")
        XCTAssertTrue(typed.contains("\"draftLength\":1"), "the / reached the composer: \(typed)")
        _ = waitFor(5) { ((self.pageJSON("yahuiChat.debug()")["menu"] as? [String: Any])?["open"] as? Bool) == true }
        var menu = pageJSON("yahuiChat.debug()")["menu"] as? [String: Any] ?? [:]
        let real = (menu["rows"] as? [String] ?? []).count
        if real == 0 {
            _ = page("yahuiChat.commands({commands:[{text:'/compact',description:'Compact the conversation',origin:'builtin',behavior:'prompt'},{text:'/review',description:'Review the changes',origin:'builtin',behavior:'prompt'}],settings:[{category:'model',switch:'command',options:[{value:'opus',label:'Opus'},{value:'sonnet',label:'Sonnet'}]},{category:'effort',switch:'command',options:[{value:'low',label:'Low'},{value:'high',label:'High'}]}],notes:[]}); 'ok'")
            _ = waitFor(5) { ((self.pageJSON("yahuiChat.debug()")["menu"] as? [String: Any])?["rows"] as? [String] ?? []).count > 0 }
            menu = pageJSON("yahuiChat.debug()")["menu"] as? [String: Any] ?? [:]
        }
        let rows = menu["rows"] as? [String] ?? []
        XCTAssertFalse(rows.isEmpty, "the `/` menu lists commands (\(real) from the agent): \(menu)")
        shot("c3-slash-menu")
        if let first = rows.first {
            // A real tap where the page draws the row (its text is split by the match mark).
            XCTAssertTrue(tapPage(web, "#cmdmenu [data-cmd=\"0\"]"), "the menu's first row on the page")
            XCTAssertTrue(waitFor(5) { (self.pageJSON("yahuiChat.debug()")["composer"] as? [String: Any])?["draftLength"] as? Int ?? 0 >= first.count },
                          "tapping the row put the command in the composer")
            XCTAssertTrue(waitFor(5) { (composer.value as? String ?? "").hasPrefix(first) }, "and in the box's field: \(composer.value ?? "")")
            XCTAssertTrue(waitFor(5) { self.app.keyboards.firstMatch.exists }, "the field keeps the keyboard")
        }
        // The model and effort: the box's capsule (the phone's composer is native; the page sends it the
        // chips' state, it draws no chips of its own). Choices need the agent's settings and setting.set;
        // the stand-in agent has neither, so they are constructed on the page (as the request above), and
        // the sheet's choice goes through the page's real handlers.
        _ = page("yahuiChat.commands({commands:[{text:'/compact',description:'Compact the conversation',origin:'builtin',behavior:'prompt'}],settings:[{category:'model',switch:'command',options:[{value:'opus',label:'Opus'},{value:'sonnet',label:'Sonnet'}]},{category:'effort',switch:'command',options:[{value:'low',label:'Low'},{value:'high',label:'High'}]}],notes:[]}); 'ok'")
        _ = page("(()=>{const h=JSON.parse(yahuiChat.__headerJSON());const caps=Object.assign({}, h.capabilities||{});caps.available=[...(caps.available||[]),'setting.set'];yahuiChat.apply({header:{live:Object.assign({}, h.live||{}, {settings:[{category:'model',value:'opus'},{category:'effort',value:'low'}]}),capabilities:caps}});return 'ok'})()")
        let models = self.composer("composer.models")
        let shown = waitFor(10) { models.exists && models.label.contains("Opus") && models.label.contains("Low") && models.isEnabled }
        if !shown { print("COMPOSERSTATE \(page("yahuiChat.composer.state()") ?? "-")") }
        XCTAssertTrue(shown, "the capsule shows the model and effort, and can be tapped: \(models.exists ? models.label : "no capsule")")
        // The capsule opens "Select model".
        models.tap()
        wait(el("modelSheet.row.sonnet"), 5, "the sheet's models")
        shot("c4-chip-menu")
        // Not the current model: setting.set, the sheet closes, the capsule waits for the agent. The stand-in agent
        // has no setting.set (the capability is the page's only), so its source refuses it and the capsule goes
        // back to the model it is on. The answer is held on the page until the waiting capsule is checked (it can
        // come back faster than a check), then given to the page.
        XCTAssertEqual(page("(()=>{const f=yahuiChat.settingResult;window.__held=[];yahuiChat.settingResult=r=>{window.__held.push(r)};"
                            + "window.__release=()=>{yahuiChat.settingResult=f;window.__held.forEach(r=>f(r));return JSON.stringify(window.__held)};return 'ok'})()"), "ok")
        el("modelSheet.row.sonnet").tap()
        XCTAssertTrue(waitFor(5) { !self.el("modelSheet.close").exists }, "choosing a model closed the sheet")
        XCTAssertTrue(waitFor(10) { (self.page("JSON.stringify(window.__held.map(r=>[r.category,r.value]))") ?? "") == "[[\"model\",\"sonnet\"]]" },
                      "setting.set sent for the model asked for, and answered: \(page("JSON.stringify(window.__held)") ?? "")")
        XCTAssertTrue(waitFor(5) { models.label.hasPrefix("Sonnet") }, "the box's capsule draws the model asked for while it waits: \(models.label)")
        shot("c5-chip-chosen")
        let answer = page("window.__release()") ?? ""
        print("MODELCHIP the answer: \(answer)")
        // Its answer given: the capsule draws what the page says (the stand-in refused: back on Opus).
        let chip = "JSON.parse(yahuiChat.composer.state()).chips.find(c=>c.cat==='model').label"
        XCTAssertTrue(waitFor(10) { !models.label.hasPrefix("Sonnet") || answer.contains("\"delivered\"") }, "the answer reached the capsule: \(models.label)")
        XCTAssertTrue(waitFor(5) { models.label.hasPrefix(self.page(chip) ?? "?") }, "the capsule draws the page's model: \(models.label), the page \(page(chip) ?? "-")")
        // Leave the composer empty for later runs.
        _ = page("(()=>{yahuiChat.composer.input('');return 'ok'})()")
    }

    // MARK: - Layout probe (opt-in: YAHUI_LAYOUT_PROBE)

    /// The geometry of the screen and the shown terminal (PhoneDebugBridge).
    func geometry(_ name: String) {
        guard let dir = env["YAHUI_CTL"] else { return }
        let out = dir + "/geometry.out"
        try? FileManager.default.removeItem(atPath: out)
        ctl("geometry", "")
        _ = waitFor(5) { FileManager.default.fileExists(atPath: out) }
        let g = (try? String(contentsOfFile: out, encoding: .utf8)) ?? "none"
        print("GEOMETRY \(name) \(g)")
        if let shots = env["YAHUI_SHOTS"] { try? g.write(toFile: shots + "/" + name + ".json", atomically: true, encoding: .utf8) }
    }

    func test9zLayoutProbe() throws {
        try XCTSkipUnless(env["YAHUI_LAYOUT_PROBE"] != nil, "opt-in: YAHUI_LAYOUT_PROBE")
        launch()
        openChatWorkspace()
        select(tab: "rich")
        _ = wait(app.webViews.firstMatch, 15, "the chat page")
        sleep(2)
        shot("L1-chat"); geometry("L1-chat")
        let composer = wait(el("composer.field"), 15, "the message box")
        composer.tap()
        _ = wait(app.keyboards.firstMatch, 10)
        sleep(1)
        shot("L2-chat-keyboard"); geometry("L2-chat-keyboard")
        app.swipeDown()
        // The shell pane (a terminal).
        openSwitcher()
        let tiles = app.descendants(matching: .any).matching(NSPredicate(format: "identifier BEGINSWITH 'switcher.tile.'"))
        try XCTUnwrap(tiles.allElementsBoundByIndex.first { !$0.label.contains("Claude") }).tap()
        let term = wait(el("terminal.surface"), 30, "the shell pane's terminal")
        sleep(3)
        shot("L3-terminal"); geometry("L3-terminal")
        term.tap()
        _ = wait(app.keyboards.firstMatch, 10)
        app.typeText("clear; stty size; printf '%*s\\n' $(tput cols) | tr ' ' '#'\n")
        sleep(3)
        shot("L4-terminal-keyboard"); geometry("L4-terminal-keyboard")
        wait(el("terminal.hideKeyboard"), 5).tap()
        sleep(3)
        shot("L5-terminal-no-keyboard"); geometry("L5-terminal-no-keyboard")
        // A one-pane tab.
        select(tab: "empty")
        sleep(3)
        shot("L6-one-pane"); geometry("L6-one-pane")
    }

    // MARK: - The pane button, the popups and the keyboard

    /// A point in the app's window.
    func point(_ x: CGFloat, _ y: CGFloat) -> XCUICoordinate {
        app.coordinate(withNormalizedOffset: .zero).withOffset(CGVector(dx: x, dy: y))
    }

    /// The pane button is always there; a tap opens its menu (the Mac's commands); the content
    /// steps back while a popup is in front (behind the menu not dimmed) and a tap beside it closes it;
    /// the tab list the same; a drag from the pane button shows the switcher and letting go on
    /// a pane switches to it; let go elsewhere, the switcher stays.
    func test9ePaneButtonAndPopups() throws {
        launch()
        openChatWorkspace()
        select(tab: "rich")
        _ = wait(app.webViews.firstMatch, 15, "the Claude pane's chat")
        let win = app.windows.firstMatch.frame
        let button = wait(el("pane.map"), 10, "the pane button")
        let back = el("pane.back")
        XCTAssertEqual(button.frame.maxX, win.maxX - 12, accuracy: 2, "the pane button at the top right")
        XCTAssertEqual(back.frame.minX, win.minX + 12, accuracy: 2, "back at the top left")
        shot("n3-top-bar-rich")
        XCTAssertEqual(recede(), 0, accuracy: 0.01, "at rest: the content in place")

        // The menu.
        button.tap()
        for id in ["newTab", "splitRight", "splitDown", "toTUI", "switchPane", "closePane", "closeTab"] {
            XCTAssertTrue(el("pane.menu.\(id)").waitForExistence(timeout: 5), "the menu offers \(id)")
        }
        XCTAssertTrue(waitFor(3) { abs(self.recede() - 1) < 0.01 }, "the content stepped back: \(recede())")
        XCTAssertFalse(el("switcher.backdrop").exists, "no dimmed backdrop")
        shot("n2-pane-menu")
        point(win.midX, win.maxY - 120).tap()
        XCTAssertTrue(waitFor(3) { !self.el("pane.menu").exists }, "a tap beside the menu closes it")
        XCTAssertTrue(waitFor(3) { abs(self.recede()) < 0.01 }, "the content back in place: \(recede())")

        // The tab list, the same presentation.
        el("pane.tabCapsule").tap()
        wait(el("tablist.long"), 5)
        XCTAssertTrue(waitFor(3) { abs(self.recede() - 1) < 0.01 }, "behind the tab list too: \(recede())")
        shot("n4-tab-list")
        point(win.midX, win.maxY - 120).tap()
        XCTAssertTrue(waitFor(3) { !self.el("tablist.long").exists }, "a tap beside the tab list closes it")

        // Drag from the pane button to the shell's tile (the right half of the panel): switched at once.
        let tiles = app.descendants(matching: .any).matching(NSPredicate(format: "identifier BEGINSWITH 'switcher.tile.'"))
        let from = button.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5))
        // Where the tiles are: open the switcher once to read them, then close it.
        openSwitcher()
        let shell = try XCTUnwrap(tiles.allElementsBoundByIndex.first { !$0.label.contains("Claude") }).frame
        let claude = try XCTUnwrap(tiles.allElementsBoundByIndex.first { $0.label.contains("Claude") }).frame
        el("switcher.done").tap()
        XCTAssertTrue(waitFor(3) { !self.el("switcher.done").exists })
        from.press(forDuration: 0.1, thenDragTo: point(shell.midX, shell.midY), withVelocity: .slow, thenHoldForDuration: 0.5)
        XCTAssertTrue(el("terminal.surface").waitForExistence(timeout: 10), "let go on the shell's tile: the shell pane at once")
        XCTAssertTrue(waitFor(3) { !self.el("switcher.done").exists }, "and the switcher closed")
        shot("n2-dragged-to-shell")
        // Let go elsewhere: the switcher stays; a tap on a tile switches.
        from.press(forDuration: 0.1, thenDragTo: point(win.midX, win.maxY - 100), withVelocity: .slow, thenHoldForDuration: 0.3)
        XCTAssertTrue(el("switcher.done").waitForExistence(timeout: 3), "let go beside the tiles: the switcher stays open")
        shot("n2-switcher-stays")
        point(claude.midX, claude.midY).tap()
        XCTAssertTrue(app.webViews.firstMatch.waitForExistence(timeout: 10), "a tap on Claude's tile: its chat")

        // One pane: the button is still there and its menu still opens.
        select(tab: "long")
        XCTAssertTrue(el("pane.map").exists, "a one-pane tab has the pane button")
        shot("n3-top-bar-long")
        menu("switchPane")
        XCTAssertEqual(tiles.count, 1, "one tile")
        el("switcher.done").tap()

        // Reduce Motion: the popups fade, nothing tilts (seen on the shot).
        app.terminate()
        launch(["-YahuiReduceMotion"])
        openChatWorkspace()
        wait(el("pane.map"), 10).tap()
        wait(el("pane.menu.switchPane"), 5)
        sleep(1)
        shot("n4-menu-reduce-motion")
        point(win.midX, win.maxY - 120).tap()
    }

    /// New Tab and Close Tab from the pane menu (the Mac's commands; a confirmation when the Mac asks one).
    func test9fNewAndCloseTab() {
        launch()
        openChatWorkspace()
        select(tab: "empty")
        menu("newTab")
        XCTAssertTrue(waitFor(20) { !["empty", "rich", "long"].contains(self.tabTitle()) }, "a new tab, shown: \(tabTitle())")
        let made = tabTitle()
        shot("n2-new-tab")
        menu("closeTab")
        // The confirmation dialog (an action sheet on the iPhone), as on the iPad.
        let confirm = app.sheets.firstMatch
        if confirm.waitForExistence(timeout: 3) {
            shot("n2-close-tab-confirm")
            confirm.buttons.allElementsBoundByIndex.first { $0.label.localizedCaseInsensitiveContains("close") }?.tap()
        }
        XCTAssertTrue(waitFor(20) { self.tabTitle() != made }, "the new tab closed: \(tabTitle())")
        el("pane.tabCapsule").tap()
        XCTAssertFalse(el("tablist.\(made)").waitForExistence(timeout: 2), "gone from the tab list")
        point(app.windows.firstMatch.frame.midX, app.windows.firstMatch.frame.maxY - 120).tap()
    }

    /// The terminal's keyboard can be hidden: a key on the bar, or a swipe down on it; a tap on
    /// the terminal brings it back.
    func test9dHideKeyboard() throws {
        launch()
        openChatWorkspace()
        select(tab: "rich")
        openSwitcher()
        let tiles = app.descendants(matching: .any).matching(NSPredicate(format: "identifier BEGINSWITH 'switcher.tile.'"))
        try XCTUnwrap(tiles.allElementsBoundByIndex.first { !$0.label.contains("Claude") }).tap()
        let term = wait(el("terminal.surface"), 30, "the shell's terminal")
        term.tap()
        wait(app.keyboards.firstMatch, 10, "the keyboard")
        let hide = wait(el("terminal.hideKeyboard"), 5, "the hide-keyboard key on the bar")
        XCTAssertTrue(hide.isHittable, "fixed at the row's end, no scrolling")
        shot("n5-key-bar")
        hide.tap()
        XCTAssertTrue(waitFor(5) { !self.app.keyboards.firstMatch.exists }, "the key hid the keyboard")
        term.tap()
        XCTAssertTrue(app.keyboards.firstMatch.waitForExistence(timeout: 10), "a tap on the terminal brings it back")
        let bar = wait(el("terminal.keyBar"), 5)
        let c = bar.coordinate(withNormalizedOffset: CGVector(dx: 0.3, dy: 0.2))
        c.press(forDuration: 0.02, thenDragTo: c.withOffset(CGVector(dx: 0, dy: 160)), withVelocity: .fast, thenHoldForDuration: 0)
        XCTAssertTrue(waitFor(5) { !self.app.keyboards.firstMatch.exists }, "a swipe down on the bar hid the keyboard")
        term.tap()
        XCTAssertTrue(app.keyboards.firstMatch.waitForExistence(timeout: 10), "and back again")
        // Back to the chat pane for the later tests.
        openSwitcher()
        try XCTUnwrap(tiles.allElementsBoundByIndex.first { $0.label.contains("Claude") }).tap()
    }

    // MARK: - A file link opens the viewer in a sheet (docs/01-overview/01.04)

    /// A tap on a file link in a chat message: the viewer in a bottom sheet (its title, Done), the
    /// file read on the machine, at its line; Done (or a swipe down) closes it.
    func test9gFileSheetFromLink() throws {
        launch()
        openChatWorkspace()
        select(tab: "rich")
        let web = wait(app.webViews.firstMatch, 15, "the chat page")
        XCTAssertTrue(waitFor(20) { web.staticTexts.count > 3 })
        let t0 = Date()
        // The rich answer links src/main.rs#L12. The list draws only the rows near the view: reveal each answer until it is drawn.
        let link = "a[data-link=\"src/main.rs#L12\"]"
        if page("document.querySelector('\(link.replacingOccurrences(of: "\"", with: "\\\""))') ? 'y' : 'n'") != "y",
           let s = page("yahuiChat.rowKeys('answer')"), let keys = try? JSONSerialization.jsonObject(with: Data(s.utf8)) as? [String] {
            for k in keys {
                _ = page("yahuiChat.reveal(\(String(data: try! JSONEncoder().encode(k), encoding: .utf8)!)); 'ok'")
                RunLoop.current.run(until: Date().addingTimeInterval(0.4))
                if page("document.querySelector('a[data-link=\"src/main.rs#L12\"]') ? 'y' : 'n'") == "y" { break }
            }
        }
        XCTAssertTrue(tapPage(web, link), "the link on the page")
        let sheet = app.navigationBars["main.rs"]
        XCTAssertTrue(sheet.waitForExistence(timeout: 15), "the sheet with the file's name")
        let viewer = app.webViews.matching(NSPredicate(format: "label == 'File viewer'")).firstMatch
        XCTAssertTrue(viewer.waitForExistence(timeout: 10), "the viewer in it")
        XCTAssertTrue(waitFor(15) { viewer.staticTexts.allElementsBoundByIndex.contains { $0.label.contains("line 6") } },
                      "the file's text around line 12")
        print("FILESHEET first text after \(Int(Date().timeIntervalSince(t0) * 1000)) ms")
        shot("f1-file-sheet")
        el("fileSheet.close").tap()
        XCTAssertTrue(waitFor(5) { !sheet.exists }, "Done closes it")
    }

    /// A link's long press in the chat (the page's own menu does not open on touch): Yahui's menu, titled
    /// with the link as the message wrote it. A file link: Copy Link Address, Open File, which opens the
    /// file sheet. A localhost link of the Mac (another machine to the phone): Copy Link Address, Open
    /// Through Forward with "Only available inside Yahui", Copy Forwarded Address. A tap outside closes the menu.
    func test9gbChatLinkMenu() throws {
        launch()
        openChatWorkspace()
        select(tab: "rich")
        let web = wait(app.webViews.firstMatch, 15, "the chat page")
        XCTAssertTrue(waitFor(20) { web.staticTexts.count > 3 })
        let file = "a[data-link=\"src/main.rs#L12\"]"
        revealAnswer(file)
        XCTAssertNotNil(pressPage(web, file), "the file link on the page")
        wait(linkMenuItem("Copy Link Address"), 5, "the link's menu")
        let everywhere = app.staticTexts.matching(NSPredicate(format: "label == %@", "src/main.rs#L12")).count
        let onThePage = web.staticTexts.matching(NSPredicate(format: "label == %@", "src/main.rs#L12")).count
        XCTAssertTrue(everywhere > onThePage, "the menu's title: the link as the message wrote it")
        XCTAssertTrue(linkMenuItem("Open File").exists, "Open File")
        XCTAssertFalse(linkMenuItem("Open Link").exists, "no Open Link for a file")
        shot("gb1-file-link-menu")
        linkMenuItem("Open File").tap()
        let sheet = app.navigationBars["main.rs"]
        XCTAssertTrue(sheet.waitForExistence(timeout: 15), "Open File: the sheet with the file's name")
        el("fileSheet.close").tap()
        XCTAssertTrue(waitFor(5) { !sheet.exists }, "Done closes it")
        let forward = "a[data-link*='localhost:\(env["YAHUI_FORWARD_PORT"] ?? "47811")']"
        revealAnswer(forward)
        let forwardLink = try XCTUnwrap(pressPage(web, forward), "the localhost link on the page")
        wait(linkMenuItem("Copy Link Address"), 5, "the link's menu")
        let items = ["Copy Link Address", "Open Through Forward", "Only available inside Yahui", "Copy Forwarded Address"]
        for t in items.dropFirst() {
            XCTAssertTrue(linkMenuItem(t).exists, t)
        }
        XCTAssertFalse(linkMenuItem("Open Link").exists, "no Open Link for a forwarded link")
        XCTAssertFalse(linkMenuItem("Stop Forwarding").exists, "no Stop Forwarding while no forward exists")
        shot("gb2-forward-link-menu")
        tapOutsideLinkMenu(around: forwardLink, items: items, shot: "gb3-menu-after-tap-outside")
    }

    /// An item of the shown context menu (a menu item or a button, by the system's version).
    func linkMenuItem(_ label: String) -> XCUIElement {
        app.descendants(matching: .any).matching(NSPredicate(format: "label == %@ AND (elementType == %d OR elementType == %d)", label,
                                                             XCUIElement.ElementType.menuItem.rawValue, XCUIElement.ElementType.button.rawValue)).firstMatch
    }

    /// Closes the shown link menu as a person does: a tap on the dimmed screen around it, in the window's middle
    /// column, in the larger free band above or below the menu's `items` and the pressed `link` (window points; 40 pt
    /// around them for the menu's title and edges and the lifted link), inside the safe area and above a keyboard. The
    /// status bar's band is not the app's: a tap there leaves the menu open. Not closed: a screenshot (`name`).
    func tapOutsideLinkMenu(around link: CGRect, items: [String], shot name: String) {
        let win = app.windows.firstMatch.frame
        let safe = geometryJSON()["safe_area"] as? [Double] ?? []
        XCTAssertEqual(safe.count, 4, "the window's safe area in the app's geometry")
        let top = win.minY + CGFloat(safe.first ?? 0)
        var bottom = win.maxY - CGFloat(safe.count == 4 ? safe[2] : 0)
        let keyboard = app.keyboards.firstMatch
        if keyboard.exists { bottom = min(bottom, keyboard.frame.minY) }
        // The link given as a point (no size) still counts: 1 pt around it.
        var taken = link.insetBy(dx: -1, dy: -1)
        for name in items {
            let item = linkMenuItem(name)
            if item.exists { taken = taken.union(item.frame) }
        }
        taken = taken.insetBy(dx: 0, dy: -40)
        let above = taken.minY - top, below = bottom - taken.maxY
        XCTAssertGreaterThan(max(above, below), 40, "room beside the menu: the menu and the link \(taken), the safe area \(top)–\(bottom)")
        let p = CGPoint(x: win.midX, y: above > below ? top + above / 2 : taken.maxY + below / 2)
        app.windows.firstMatch.coordinate(withNormalizedOffset: .zero).withOffset(CGVector(dx: p.x - win.minX, dy: p.y - win.minY)).tap()
        let closed = waitFor(5) { !self.linkMenuItem("Copy Link Address").exists }
        if !closed { shot(name) }
        XCTAssertTrue(closed, "a tap outside closes the menu: at \(p), the menu and the link \(taken), the safe area \(top)–\(bottom)")
    }

    /// Long-presses the page element `selector` where the page draws it (as `tapPage`); its frame in the window,
    /// nil when the page does not draw it.
    @discardableResult
    func pressPage(_ web: XCUIElement, _ selector: String) -> CGRect? {
        let js = "yahuiChat.frames(\(String(data: try! JSONEncoder().encode(selector), encoding: .utf8)!))"
        guard let s = page(js), let d = s.data(using: .utf8),
              let a = try? JSONSerialization.jsonObject(with: d) as? [[String: Any]], let f = a.first,
              let x = f["x"] as? Double, let y = f["y"] as? Double,
              let w = f["w"] as? Double, let h = f["h"] as? Double, w > 0, h > 0 else { return nil }
        let k = pagePoints(web)
        let frame = CGRect(x: Double(web.frame.minX) + x * k, y: Double(web.frame.minY) + y * k, width: w * k, height: h * k)
        let origin = app.windows.firstMatch.coordinate(withNormalizedOffset: .zero)
        origin.withOffset(CGVector(dx: frame.midX, dy: frame.midY)).press(forDuration: 1.0)
        return frame
    }

    /// A link in the terminal by touch. A long press on it shows its menu, titled with the target, the link
    /// lifted (screenshots); a long press beside it shows the edit menu as before; a tap on it brings up the
    /// keyboard and opens nothing. Copy Link Address copies the target (pasted back through the edit menu),
    /// Open Link opens the browser, Open File the file sheet. A tap outside closes the menu; a drag that
    /// leaves the link before the menu shows opens none.
    func test9gcTerminalLinks() throws {
        launch()
        openChatWorkspace()
        select(tab: "rich")
        openSwitcher()
        let tiles = app.descendants(matching: .any).matching(NSPredicate(format: "identifier BEGINSWITH 'switcher.tile.'"))
        try XCTUnwrap(tiles.allElementsBoundByIndex.first { !$0.label.contains("Claude") }).tap()
        let term = wait(el("terminal.surface"), 30, "the shell's terminal")
        func screen() -> String { term.value as? String ?? "" }
        func hideKeyboard() {
            if el("terminal.hideKeyboard").waitForExistence(timeout: 5) { el("terminal.hideKeyboard").tap() }
            XCTAssertTrue(waitFor(5) { !self.app.keyboards.firstMatch.exists }, "the keyboard hid")
        }
        var rows = try showLinks(term)
        // The web link's menu (T1).
        let docs = try cell(term, 10, rows.link)
        docs.press(forDuration: 1.0)
        wait(linkMenuItem("Copy Link Address"), 5, "the terminal link's menu")
        XCTAssertTrue(app.staticTexts.matching(NSPredicate(format: "label == %@", "https://example.com/a")).count > 0, "the menu's title: the target")
        XCTAssertTrue(linkMenuItem("Open Link").exists, "Open Link")
        XCTAssertFalse(linkMenuItem("Open File").exists, "no Open File for a web link")
        shot("gc1-terminal-link-menu")
        tapOutsideLinkMenu(around: CGRect(origin: docs.screenPoint, size: .zero), items: ["Copy Link Address", "Open Link"],
                           shot: "gc1b-menu-after-tap-outside")
        // Copy Link Address; beside the link the edit menu as before (T2), its Paste gives the target back. Other text
        // on the pasteboard first (pairing left the invite there: a copy that did not happen must not paste it).
        UIPasteboard.general.string = "nothing copied"
        try cell(term, 10, rows.link).press(forDuration: 1.0)
        wait(linkMenuItem("Copy Link Address"), 5, "the link's menu again").tap()
        XCTAssertTrue(waitFor(5) { !self.linkMenuItem("Copy Link Address").exists }, "the menu closed after Copy")
        try cell(term, 7, rows.plain).press(forDuration: 1.2)
        let paste = wait(linkMenuItem("Paste"), 5, "the edit menu beside the link")
        XCTAssertFalse(linkMenuItem("Copy Link Address").exists, "no link menu on plain text")
        shot("gc2-edit-menu-beside-link")
        paste.tap()
        XCTAssertTrue(waitFor(10) { screen().contains("https://example.com/a") }, "Copy Link Address copied the target: \(screen())")
        wait(el("terminal.mod.2"), 5, "⌃ on the key bar").tap()
        app.typeText("c")
        hideKeyboard()
        // A tap on the link opens nothing.
        let safari = XCUIApplication(bundleIdentifier: "com.apple.mobilesafari")
        rows = try showLinks(term)
        try cell(term, 10, rows.link).tap()
        sleep(2)
        XCTAssertEqual(app.state, .runningForeground, "a tap on a link opened nothing")
        XCTAssertNotEqual(safari.state, .runningForeground, "no browser after a tap")
        hideKeyboard()
        // Open Link: the browser (T1).
        rows = try showLinks(term)
        try cell(term, 10, rows.link).press(forDuration: 1.0)
        wait(linkMenuItem("Open Link"), 5, "Open Link").tap()
        XCTAssertTrue(safari.wait(for: .runningForeground, timeout: 15), "Open Link: the browser")
        shot("gc3-open-link-browser")
        app.activate()
        wait(term, 15, "the terminal again")
        // A path on the terminal's machine: Open File, the file sheet (T3).
        try cell(term, 10, rows.path).press(forDuration: 1.0)
        wait(linkMenuItem("Open File"), 5, "the path's menu")
        XCTAssertTrue(app.staticTexts.matching(NSPredicate(format: "label == %@", "./src/main.rs:12")).count > 0, "the menu's title: the path")
        XCTAssertFalse(linkMenuItem("Open Link").exists, "no Open Link for a path")
        shot("gc4-terminal-path-menu")
        linkMenuItem("Open File").tap()
        let sheet = app.navigationBars["main.rs"]
        XCTAssertTrue(sheet.waitForExistence(timeout: 15), "Open File: the sheet with the file's name")
        let viewer = app.webViews.matching(NSPredicate(format: "label == 'File viewer'")).firstMatch
        XCTAssertTrue(waitFor(15) { viewer.staticTexts.allElementsBoundByIndex.contains { $0.label.contains("line 6") } },
                      "the file's text around line 12")
        shot("gc5-terminal-path-file-sheet")
        el("fileSheet.close").tap()
        XCTAssertTrue(waitFor(5) { !sheet.exists }, "Done closes it")
        // A drag that leaves the link before the menu shows: no menu.
        let start = try cell(term, 10, rows.link)
        start.press(forDuration: 0.15, thenDragTo: start.withOffset(CGVector(dx: 140, dy: 0)))
        XCTAssertFalse(linkMenuItem("Copy Link Address").waitForExistence(timeout: 2), "no menu after a drag away from the link")
        // A URL the terminal wrapped: the menu on its second row (`aaaa/b.html`, a path by itself) shows the system's
        // loading row, then a section titled with the whole URL, with Open Link instead of Open File.
        let wrapped = try showWrappedLink(term)
        let second = try cell(term, 3, wrapped.row + 1)
        second.press(forDuration: 1.0)
        wait(linkMenuItem("Copy Link Address"), 5, "the wrapped link's menu")
        XCTAssertTrue(waitFor(5) { self.app.staticTexts.matching(NSPredicate(format: "label == %@", wrapped.url)).count > 0 },
                      "the menu's title: the whole URL")
        XCTAssertTrue(waitFor(5) { self.linkMenuItem("Open Link").exists && !self.linkMenuItem("Open File").exists },
                      "the whole URL's item: Open Link")
        shot("gc6-wrapped-link-menu")
        tapOutsideLinkMenu(around: CGRect(origin: second.screenPoint, size: .zero), items: ["Copy Link Address", "Open Link"],
                           shot: "gc6b-menu-after-tap-outside")
        // Back to the chat pane for the later tests.
        openSwitcher()
        try XCTUnwrap(tiles.allElementsBoundByIndex.first { $0.label.contains("Claude") }).tap()
    }

    /// Clears the shell's screen and prints a plain line, an OSC 8 link (`docs`, to https://example.com/a,
    /// columns 9–12) and a path (`./src/main.rs:12`, columns 4–19); the rows they are on.
    func showLinks(_ term: XCUIElement) throws -> (plain: Int, link: Int, path: Int) {
        try run("clear; printf 'some plain text here\\nopen the \\e]8;;https://example.com/a\\e\\\\docs\\e]8;;\\e\\\\ page\\nsee ./src/main.rs:12 now\\n'")
        var lines: [String] = []
        XCTAssertTrue(waitFor(15) {
            lines = (term.value as? String ?? "").components(separatedBy: "\n")
            return lines.contains { $0.hasPrefix("open the docs page") } && !lines.contains { $0.contains("printf") }
        }, "the lines on the screen: \(lines)")
        func row(_ s: String) throws -> Int { try XCTUnwrap(lines.firstIndex { $0.hasPrefix(s) }, "\(s) on the screen: \(lines)") }
        return (try row("some plain text here"), try row("open the docs page"), try row("see ./src/main.rs:12"))
    }

    /// Clears the shell's screen and prints a URL 4 characters wider than the terminal's grid, then `/b.html`: the
    /// terminal wraps it, its second row is `aaaa/b.html`. The URL and the row it starts on.
    func showWrappedLink(_ term: XCUIElement) throws -> (url: String, row: Int) {
        let s = try XCTUnwrap((geometryJSON()["surfaces"] as? [[String: Any]])?.first { $0["host"] != nil && $0["pinned"] != nil },
                              "the shown terminal's grid in the app's geometry")
        let cols = Int(try XCTUnwrap((s["pinned"] as? [Double])?.first))
        let url = "https://example.com/" + String(repeating: "a", count: max(4, cols - 16)) + "/b.html"
        let firstRow = String(url.prefix(cols))
        try run("clear; echo \(url)")
        var lines: [String] = []
        XCTAssertTrue(waitFor(15) {
            lines = (term.value as? String ?? "").components(separatedBy: "\n")
            return lines.contains { $0.hasPrefix(firstRow) } && !lines.contains { $0.contains("echo") }
        }, "the wrapped URL on the screen (\(cols) columns): \(lines)")
        let row = try XCTUnwrap(lines.firstIndex { $0.hasPrefix(firstRow) }, "the URL's first row: \(lines)")
        XCTAssertTrue(lines.indices.contains(row + 1) && lines[row + 1].hasPrefix("aaaa/b.html"), "its second row: \(lines)")
        return (url, row)
    }

    /// The middle of cell (`col`, `row`) of the terminal `term`, the cell size from the app's geometry.
    func cell(_ term: XCUIElement, _ col: Int, _ row: Int) throws -> XCUICoordinate {
        let s = try XCTUnwrap((geometryJSON()["surfaces"] as? [[String: Any]])?.first { (($0["scale"] as? Double) ?? 0) > 0 && $0["cell_px"] != nil },
                              "a terminal's cell size in the app's geometry")
        let px = try XCTUnwrap(s["cell_px"] as? [Double]), scale = try XCTUnwrap(s["scale"] as? Double)
        return term.coordinate(withNormalizedOffset: .zero)
            .withOffset(CGVector(dx: (Double(col) + 0.5) * px[0] / scale, dy: (Double(row) + 0.5) * px[1] / scale))
    }

    /// The pane menu's Changes…: the sheet with the workspace's changes, a file's unified diff pushed in it.
    func test9hChangesSheet() throws {
        launch()
        openChatWorkspace()
        select(tab: "rich")
        let t0 = Date()
        menu("changes")
        let sheet = wait(el("changesSheet"), 15, "the Changes sheet")
        XCTAssertTrue(sheet.exists)
        let row = el("changesSheet.row.src/lib.rs")
        XCTAssertTrue(row.waitForExistence(timeout: 15), "src/lib.rs listed")
        print("CHANGESSHEET list after \(Int(Date().timeIntervalSince(t0) * 1000)) ms")
        shot("g1-changes-sheet")
        let t1 = Date()
        row.tap()
        let viewer = app.webViews.matching(NSPredicate(format: "label == 'File viewer'")).firstMatch
        XCTAssertTrue(viewer.waitForExistence(timeout: 10), "the diff in the sheet")
        XCTAssertTrue(waitFor(15) { viewer.staticTexts.allElementsBoundByIndex.contains { $0.label.contains("_000") } }, "the changed line")
        print("CHANGESSHEET diff after \(Int(Date().timeIntervalSince(t1) * 1000)) ms")
        shot("g2-changes-diff")
        el("changesSheet.close").tap()
        XCTAssertTrue(waitFor(5) { !self.el("changesSheet").exists }, "Done closes it")
    }

    /// Reveals the rich answers until `selector` is drawn (the list draws only the rows near the view).
    func revealAnswer(_ selector: String) {
        let q = "document.querySelector(\(String(data: try! JSONEncoder().encode(selector), encoding: .utf8)!)) ? 'y' : 'n'"
        if page(q) == "y" { return }
        guard let s = page("yahuiChat.rowKeys('answer')"), let keys = try? JSONSerialization.jsonObject(with: Data(s.utf8)) as? [String] else { return }
        for k in keys {
            _ = page("yahuiChat.reveal(\(String(data: try! JSONEncoder().encode(k), encoding: .utf8)!)); 'ok'")
            RunLoop.current.run(until: Date().addingTimeInterval(0.4))
            if page(q) == "y" { return }
        }
    }

    /// A localhost link of the Mac (another machine to the phone): the forwarded page in the app's web sheet.
    func test9iForwardSheet() throws {
        launch()
        openChatWorkspace()
        select(tab: "rich")
        let web = wait(app.webViews.firstMatch, 15, "the chat page")
        XCTAssertTrue(waitFor(20) { web.staticTexts.count > 3 })
        let link = "a[data-link*='localhost:\(env["YAHUI_FORWARD_PORT"] ?? "47811")']"
        revealAnswer(link)
        let t0 = Date()
        XCTAssertTrue(tapPage(web, link), "the localhost link on the page")
        let sheet = wait(el("forwardSheet"), 20, "the forward's web sheet")
        let page = app.webViews.matching(NSPredicate(format: "label == 'Forwarded page'")).firstMatch
        XCTAssertTrue(page.waitForExistence(timeout: 10), "the forwarded page")
        XCTAssertTrue(waitFor(20) { page.staticTexts.allElementsBoundByIndex.contains { $0.label.contains("hello-forward") } },
                      "the Mac's server answered through the forward")
        print("FORWARDSHEET page after \(Int(Date().timeIntervalSince(t0) * 1000)) ms")
        shot("i1-forward-sheet")
        el("forwardSheet.done").tap()
        XCTAssertTrue(waitFor(5) { !sheet.exists }, "Done closes it")
    }

    /// The box's "+" (Photo Library, Choose Files; the pick stubbed by YAHUI_UITEST_PICK): a chip; sent with text; the
    /// echo's image opens the native image viewer (pinch zooms, a drag while zoomed pans, a swipe down at the fit closes).
    func test9jAttachAndImageViewer() throws {
        app.launchEnvironment["YAHUI_UITEST_PICK"] = "1"
        launch()
        openChatWorkspace()
        select(tab: "rich")
        let web = wait(app.webViews.firstMatch, 15, "the chat page")
        XCTAssertTrue(waitFor(20) { web.staticTexts.count > 3 })
        wait(composer("composer.add"), 10, "the box's +").tap()
        wait(app.buttons["Photo Library"], 5, "Photo Library")
        XCTAssertTrue(app.buttons["Choose Files"].exists, "Choose Files")
        shot("j1-plus-menu")
        app.buttons["Choose Files"].tap()
        let ready = waitFor(25) { ((self.pageJSON("yahuiChat.attachments()")["chips"] as? [[String: Any]])?.first?["state"] as? String) == "ready" }
        if !ready { shot("j0-chip-not-ready"); print("ATTACHCHIP not ready at \(Date().timeIntervalSince1970)") }
        XCTAssertTrue(ready,
                      "a ready chip: " + (((pageJSON("yahuiChat.attachments()")["chips"] as? [[String: Any]]) ?? []).map {
                          "\($0["name"] ?? "?") \($0["state"] ?? "?") \($0["error"] ?? "")" }.joined(separator: "; ")))
        XCTAssertTrue(waitFor(5) { self.app.descendants(matching: .any).matching(NSPredicate(format: "identifier BEGINSWITH 'composer.file.'")).count == 1 },
                      "the chip in the box")
        shot("j2-chip")
        let field = composer("composer.field")
        field.tap()
        field.typeText("What colour?")
        composer("composer.send").tap()
        let thumbs = "document.querySelectorAll(\".node-user .yx-thumb[data-act='img'] img\").length"
        // The echo's (the last user message's) image drawn: decoded, in a thumbnail a finger can tap (the picked
        // image is 2×2 px: its thumbnail was once 4×4 pt, and the taps below hit nothing).
        let drawn = "(() => { const t = [...document.querySelectorAll(\".node-user .yx-thumb[data-act='img']:has(img)\")].at(-1); if (!t) return 'no image';"
            + " const i = t.querySelector('img'), r = t.getBoundingClientRect();"
            + " return i.complete && i.naturalWidth > 0 && r.width >= 44 && r.height >= 44 ? 'drawn' : `${i.complete ? i.naturalWidth + 'x' + i.naturalHeight : 'loading'} in ${r.width}x${r.height}`; })()"
        let ok = waitFor(40) { self.page(drawn) == "drawn" }
        XCTAssertTrue(ok, "the echo's image, drawn and at least 44×44: " + (ok ? "" : page(drawn) ?? "no answer"))
        // The thumbnails with their image (the same ones counted), once the list holds still.
        let n = Int(page(thumbs) ?? "1") ?? 1
        let thumb = ".node-user .yx-thumb[data-act='img']:has(img)"
        XCTAssertTrue(tapPageStable(web, thumb, index: max(0, n - 1)), "the image")
        // The native viewer (ImagePagerController), not the page's.
        let close = app.buttons["imageViewer.close"]
        var opened = close.waitForExistence(timeout: 5)
        if !opened {
            print("IMAGEVIEWER first tap opened nothing; tapping again once still")
            tapPageStable(web, thumb, index: max(0, n - 1))
            opened = close.waitForExistence(timeout: 8)
        }
        XCTAssertTrue(opened, "the viewer")
        XCTAssertEqual(pageJSON("yahuiChat.imageViewer()")["open"] as? Bool, false, "the page's own viewer stays closed")
        // The pager walks all the pane's images (the rich tab's own and earlier runs' sends), not this one alone.
        XCTAssertTrue(app.buttons["imageViewer.prev"].exists || app.buttons["imageViewer.next"].exists, "the pane's other images: Previous or Next")
        let image = app.images["picked.png"]
        XCTAssertTrue(image.waitForExistence(timeout: 10), "the image in the viewer")
        image.pinch(withScale: 2.5, velocity: 2)
        RunLoop.current.run(until: Date().addingTimeInterval(0.5))
        shot("j3-image-viewer")
        // Zoomed in, a drag down pans: the viewer stays.
        let mid = image.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.45))
        mid.press(forDuration: 0.05, thenDragTo: mid.withOffset(CGVector(dx: 0, dy: 260)))
        RunLoop.current.run(until: Date().addingTimeInterval(0.5))
        XCTAssertTrue(close.exists, "zoomed in, a drag down pans")
        // Back to fit (a double tap), then a swipe down closes; the pane is where it was.
        image.doubleTap()
        RunLoop.current.run(until: Date().addingTimeInterval(0.4))
        mid.press(forDuration: 0.05, thenDragTo: mid.withOffset(CGVector(dx: 0, dy: 260)))
        XCTAssertTrue(waitFor(5) { !close.exists }, "a swipe down closes it")
        XCTAssertTrue(web.exists, "back on the pane")
    }

    /// `s` as a JavaScript string literal.
    func jsString(_ s: String) -> String { String(data: try! JSONEncoder().encode(s), encoding: .utf8)! }

    /// The rich tab's completed sub-agent (chat_fixture.py `rich`): launched by call `toolu_task`, child
    /// `a1explore`, "Explore gateway reader", with a recorded transcript. The tab's other sub-agent
    /// (`a2review`, running) has none, so the tests name this one.
    static let childCall = "t:toolu_task"
    static let childTitle = "Explore gateway reader"
    /// Its Open on its launch row (inside the turn's work fold).
    static let childOpen = ".wk-r[data-act=\"tool\"][data-target=\"t:toolu_task\"] .sa-open"

    /// Reveals the launch row of the completed sub-agent (`childCall`) and opens its fold, so its Open is
    /// drawn. Returns the child conversation its Open asks for (the link's `data-target`), "" if not drawn.
    /// A finished turn's calls come as one work item whose calls load when its fold opens, so before that
    /// the call is no row the page can reveal: the folds are revealed and opened in turn, from the first,
    /// and one that does not hold the call is closed again.
    @discardableResult
    func revealChildOpen() -> String {
        let target = "(()=>{const a=document.querySelector(\(jsString(Self.childOpen)));return a?a.dataset.target:''})()"
        // The fold `reveal` put at the top of the view, clicked when its `aria-expanded` is `from`: 'clicked' or 'left'.
        let toggleTop = { (from: String) in
            "(()=>{const v=document.getElementById('scroller').getBoundingClientRect();let best=null,d=1e9;"
                + "for(const h of document.querySelectorAll('.row .wk-h[data-act=\"fold\"]')){const r=h.closest('.row').getBoundingClientRect();"
                + "if(r.bottom<=v.top||r.top>=v.bottom)continue;const x=Math.abs(r.top-v.top);if(x<d){d=x;best=h}}"
                + "if(best&&best.getAttribute('aria-expanded')==='\(from)'){best.click();return 'clicked'}return 'left'})()"
        }
        if let t = page(target), !t.isEmpty { return t }
        let folds = page("yahuiChat.rowKeys('fold')").flatMap { try? JSONDecoder().decode([String].self, from: Data($0.utf8)) } ?? []
        for key in [Self.childCall] + folds {
            guard page("yahuiChat.reveal(\(jsString(key))) ? 'ok' : 'none'") == "ok" else { continue }
            RunLoop.current.run(until: Date().addingTimeInterval(0.4))
            let opened = page(toggleTop("false")) == "clicked"
            if waitFor(5, { !(self.page(target) ?? "").isEmpty }) { return page(target) ?? "" }
            if opened { _ = page(toggleTop("true")) }
        }
        return page(target) ?? ""
    }

    /// Clicks the completed sub-agent's Open in the page (for a tap that missed the link).
    func clickChildOpen() {
        _ = page("(()=>{const a=document.querySelector(\(jsString(Self.childOpen)));if(a)a.click();return 'ok'})()")
    }

    /// The sub-agent sheet's own chat page (its web view's label; the pane's page behind it is "Conversation").
    func sheetPage() -> XCUIElement { app.webViews.matching(NSPredicate(format: "label == 'Sub-agent conversation'")).firstMatch }

    /// The words the sheet's page shows.
    func sheetWords() -> String { sheetPage().staticTexts.allElementsBoundByIndex.map { $0.label }.joined(separator: " | ") }

    /// A row of the rich tab's sub-agent transcript (its answer; chat_fixture.py `rich`, agent-a1explore).
    static let childAnswer = "cached per pane with a byte budget"

    /// A sub-agent on the iPhone: a native sheet (title, status, Read-only, Done) with its conversation drawn
    /// by the chat page, read-only (no composer, the page's note); medium detent shows the chat behind;
    /// Done closes it; reopened, it is where it was.
    func test9kSubagentSheet() throws {
        launch()
        openChatWorkspace()
        select(tab: "rich")
        let web = wait(app.webViews.firstMatch, 15, "the chat page")
        XCTAssertTrue(waitFor(20) { web.staticTexts.count > 3 })
        let child = revealChildOpen()
        XCTAssertFalse(child.isEmpty, "the Open of the sub-agent \(Self.childTitle) (call \(Self.childCall))")
        XCTAssertTrue(tapPageStable(web, Self.childOpen), "the sub-agent's Open")
        if !el("subagentSheet.title").waitForExistence(timeout: 6) {
            // The tap may have missed (the running conversation moved the link between finding it and
            // tapping it): record where the link is now, then click it in the page. If the sheet comes
            // then, the tap missed; if not, the app did not present it.
            shot("k0-no-sheet")
            let where_ = page("(()=>{const a=document.querySelector(\(jsString(Self.childOpen)));if(!a)return 'gone';const r=a.getBoundingClientRect();return JSON.stringify([r.x,r.y,r.width,r.height])})()") ?? "?"
            clickChildOpen()
            let viaClick = el("subagentSheet.title").waitForExistence(timeout: 10)
            print("SUBAGENTSHEET the tap opened nothing; link now at \(where_); a click in the page opened it: \(viaClick)")
            XCTAssertTrue(viaClick, "the app presents the sheet when the page asks (the tap had missed)")
        }
        let sheet = wait(el("subagentSheet.title"), 1, "the sub-agent sheet's title")
        XCTAssertEqual(sheet.label, Self.childTitle, "the sheet of the sub-agent that was opened (\(child))")
        XCTAssertTrue(app.staticTexts["Read-only"].exists, "Read-only in the title bar")
        let sub = wait(sheetPage(), 10, "the sheet's own chat page")
        XCTAssertTrue(waitFor(20) { self.sheetWords().contains(Self.childAnswer) }, "the sub-agent's transcript in the sheet: \(sheetWords().prefix(300))")
        XCTAssertTrue(sheetWords().contains("Read-only. Results return"), "the page's read-only note")
        XCTAssertFalse(sub.textViews.firstMatch.exists, "no composer in the sheet")
        shot("k1-subagent-sheet")
        // Pulled down to medium: the main conversation shows behind.
        let grab = app.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.12))
        grab.press(forDuration: 0.05, thenDragTo: app.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5)))
        RunLoop.current.run(until: Date().addingTimeInterval(0.8))
        XCTAssertTrue(el("subagentSheet.title").exists, "still open at medium")
        shot("k2-subagent-sheet-medium")
        el("subagentSheet.done").tap()
        XCTAssertTrue(waitFor(5) { !self.el("subagentSheet.title").exists }, "Done closes it")
        // Reopened: the same sub-agent, where its page was.
        XCTAssertEqual(revealChildOpen(), child, "the same sub-agent's Open")
        XCTAssertTrue(tapPageStable(web, Self.childOpen), "Open again")
        if !el("subagentSheet.title").waitForExistence(timeout: 6) {
            // A tap that missed the moving link (as above): the page's own click, recorded as such.
            print("SUBAGENTSHEET the second tap opened nothing; a click in the page instead")
            clickChildOpen()
        }
        XCTAssertTrue(el("subagentSheet.title").waitForExistence(timeout: 10), "reopened")
        XCTAssertEqual(el("subagentSheet.title").label, Self.childTitle, "reopened: the same sub-agent")
        // Reopened, its page shows content again (it once stayed blank the second time).
        let sub2 = wait(sheetPage(), 10, "the reopened sheet's own chat page")
        XCTAssertTrue(waitFor(20) { self.sheetWords().contains(Self.childAnswer) }, "the reopened page's transcript: \(sheetWords().prefix(300))")
        let ink = inkFraction(sub2, above: sub2.frame.maxY - 40)
        shot("k3-subagent-sheet-reopened")
        XCTAssertGreaterThan(ink, 0.004, "the reopened sheet draws its rows (ink \(ink))")
        el("subagentSheet.done").tap()
    }

    /// Live work three turns back (seen with agy; here a scripted Claude Code stand-in with background
    /// work): no work strip over the message box; the box's tasks button says "2 running" (44 pt to tap at XS,
    /// L and XXXL); a real tap opens the tasks sheet with both tasks under Running, neither a button (a
    /// shell row only says what it is) and no stop anywhere; when both commands end the button says 0.
    /// The agent is made on the Mac (the test stack: CTL/bg-on, bg-finish, bg-off).
    func test9lPinnedLiveWork() throws {
        guard let ctl = env["YAHUI_CTL"] else { throw XCTSkip("no control directory: the agent is made on the Mac") }
        let fm = FileManager.default
        try? fm.removeItem(atPath: ctl + "/bg.done")
        fm.createFile(atPath: ctl + "/bg-on", contents: Data())
        defer { fm.createFile(atPath: ctl + "/bg-off", contents: Data()) }
        XCTAssertTrue(waitFor(150) { fm.fileExists(atPath: ctl + "/bg.done") }, "the agent made on the Mac")
        // The server and build tasks (chat_fixture.py `bgwork`).
        let server = "npm run serve", build = "cargo build --release"
        let sizes = ["UICTContentSizeCategoryXS", "UICTContentSizeCategoryL", "UICTContentSizeCategoryXXXL"]
        for (i, size) in sizes.enumerated() {
            launch(["-UIPreferredContentSizeCategoryName", size])
            if el("pane.back").waitForExistence(timeout: 3) { el("pane.back").tap() }
            workspaceRow("bg-work").tap()
            _ = wait(app.webViews.firstMatch, 15, "the chat page")
            let button = composer("composer.tasks")
            XCTAssertTrue(waitFor(20) { button.exists && button.label.contains("2 running") }, "\(size): the tasks button counts both running tasks: \(button.label)")
            XCTAssertEqual(page("String(document.querySelectorAll('#dock-activity .tb.work').length)"), "0", "\(size): no work strip over the box")
            XCTAssertGreaterThanOrEqual(button.frame.height, 43.5, "\(size): 44 pt to tap \(button.frame)")
            XCTAssertGreaterThanOrEqual(button.frame.width, 43.5, "\(size): 44 pt to tap \(button.frame)")
            shot("9l-tasks-button-\(size)")
            button.tap()
            XCTAssertTrue(el("taskSheet.running").waitForExistence(timeout: 5), "\(size): the tasks sheet, Running open")
            let rows = app.descendants(matching: .any).matching(NSPredicate(format: "identifier BEGINSWITH 'taskSheet.row.'"))
            XCTAssertTrue(waitFor(5) { rows.count >= 2 }, "\(size): a row per task")
            let labels = rows.allElementsBoundByIndex.map { $0.label }.joined(separator: " | ")
            XCTAssertTrue(labels.contains(server) && labels.contains(build), "\(size): both tasks named: \(labels)")
            XCTAssertEqual(app.buttons.matching(NSPredicate(format: "identifier BEGINSWITH 'taskSheet.row.'")).count, 0, "\(size): a shell row is not a button")
            // No stop in the sheet. The chat's own box under it is not the tasks' (its Stop response while the agent works).
            XCTAssertEqual(app.buttons.matching(NSPredicate(format: "label CONTAINS[c] 'stop' AND NOT (identifier BEGINSWITH 'composer.')")).count, 0,
                           "\(size): nothing offers to stop a task")
            shot("9l-tasks-sheet-\(size)")
            el("taskSheet.close").tap()
            XCTAssertTrue(waitFor(5) { !self.el("taskSheet").exists }, "\(size): closed")
            if i == sizes.count - 1 {
                fm.createFile(atPath: ctl + "/bg-finish", contents: Data())
                XCTAssertTrue(waitFor(30) { button.label.contains("0 running") }, "nothing runs once both end: \(button.label)")
                shot("9l-tasks-done")
            }
            app.terminate()
        }
    }

    /// The tasks sheet's sub-agent row pushes the sub-agent's conversation inside the sheet, and the
    /// back button returns to the list; closed, the chat is where it was. The rich tab's completed sub-agent
    /// (`childTitle`), its conversation from its Open, with two running shell tasks as a stand-in for the
    /// tab's live tasks (the scripted agent has none running).
    func test9oTasksSheetSubagent() throws {
        launch()
        openChatWorkspace()
        select(tab: "rich")
        let web = wait(app.webViews.firstMatch, 15, "the chat page")
        XCTAssertTrue(waitFor(20) { web.staticTexts.count > 3 })
        let child = revealChildOpen()
        XCTAssertFalse(child.isEmpty, "the sub-agent \(Self.childTitle)'s conversation (its Open)")
        // Started minutes ago, as live tasks are: their elapsed time reads in minutes.
        let apply = "(()=>{const ago=s=>new Date(Date.now()-s*1000).toISOString();"
            + "yahuiChat.apply({header:{live:{activity:{state:'idle',observed_at:'x'},requests:[],queue:[],schedules:[],settings:[],tasks:["
            + "{id:'bg-1',kind:'background_shell',state:'running',title:'npm run serve',started_at:ago(252)},"
            + "{id:'bg-2',kind:'background_shell',state:'running',title:'cargo build --release',started_at:ago(95)},"
            + "{id:'sa-1',kind:'subagent',state:'completed',title:\(jsString(Self.childTitle)),duration_ms:64000,child_conversation:\(jsString(child))}]}}});return 'ok'})()"
        XCTAssertTrue(waitFor(20) { self.page(apply) == "ok" }, "the stand-in tasks applied")
        let button = composer("composer.tasks")
        XCTAssertTrue(waitFor(10) { button.exists && button.label.contains("2 running") }, "the button counts the running ones only: \(button.label)")
        let scrollTop = "String(Math.round(document.getElementById('scroller').scrollTop))"
        let before = page(scrollTop) ?? "?"
        button.tap()
        XCTAssertTrue(el("taskSheet.finished").waitForExistence(timeout: 5), "the tasks sheet")
        XCTAssertFalse(el("taskSheet.row.sa-1").exists, "Finished starts closed")
        el("taskSheet.finished").tap()
        let row = app.buttons["taskSheet.row.sa-1"]
        XCTAssertTrue(row.waitForExistence(timeout: 5), "the sub-agent row, a button, once Finished is open")
        XCTAssertTrue(row.label.contains(Self.childTitle), row.label)
        shot("9o-tasks-sheet")
        row.tap()
        XCTAssertTrue(el("subagentSheet.title").waitForExistence(timeout: 10), "its conversation pushed")
        XCTAssertEqual(el("subagentSheet.title").label, Self.childTitle)
        XCTAssertTrue(el("taskSheet").exists, "inside the tasks sheet, no second sheet")
        _ = wait(sheetPage(), 10, "the sub-agent's chat page")
        XCTAssertTrue(waitFor(20) { self.sheetWords().contains(Self.childAnswer) }, "its transcript: \(sheetWords().prefix(300))")
        shot("9o-tasks-subagent")
        let back = app.navigationBars.buttons.matching(NSPredicate(format: "label == 'Background tasks' OR label == 'Back'")).firstMatch
        XCTAssertTrue(back.waitForExistence(timeout: 5), "the back button")
        back.tap()
        XCTAssertTrue(waitFor(5) { !self.el("subagentSheet.title").exists }, "back at the list")
        XCTAssertTrue(app.buttons["taskSheet.row.sa-1"].exists, "the list as it was, Finished open")
        el("taskSheet.close").tap()
        XCTAssertTrue(waitFor(5) { !self.el("taskSheet").exists }, "closed")
        XCTAssertEqual(page(scrollTop), before, "the chat where it was read")
    }

    /// A sub-agent that is over with no outcome recorded (`ended`) in the tasks sheet: not counted, under
    /// Finished as "Sub-agent · Result unknown · 1m 21s"; a tap pushes its conversation with the chip "Result
    /// unknown" (in secondary: the screenshot). A stand-in for the tab's live tasks: the rich tab's completed
    /// sub-agent's conversation as the ended one's, next to a running shell.
    func test9obTasksSheetEndedSubagent() throws {
        launch()
        openChatWorkspace()
        select(tab: "rich")
        let web = wait(app.webViews.firstMatch, 15, "the chat page")
        XCTAssertTrue(waitFor(20) { web.staticTexts.count > 3 })
        let child = revealChildOpen()
        XCTAssertFalse(child.isEmpty, "the sub-agent \(Self.childTitle)'s conversation (its Open)")
        let apply = "(()=>{const ago=s=>new Date(Date.now()-s*1000).toISOString();"
            + "yahuiChat.apply({header:{live:{activity:{state:'idle',observed_at:'x'},requests:[],queue:[],schedules:[],settings:[],tasks:["
            + "{id:'bg-1',kind:'background_shell',state:'running',title:'npm run serve',started_at:ago(252)},"
            + "{id:'sa-e',kind:'subagent',state:'ended',title:\(jsString(Self.childTitle)),started_at:ago(400),ended_at:ago(319),"
            + "duration_ms:81234,child_conversation:\(jsString(child))}]}}});return 'ok'})()"
        XCTAssertTrue(waitFor(20) { self.page(apply) == "ok" }, "the stand-in tasks applied")
        let button = composer("composer.tasks")
        XCTAssertTrue(waitFor(10) { button.exists && button.label.contains("1 running") }, "the ended one is not counted: \(button.label)")
        button.tap()
        XCTAssertTrue(el("taskSheet.finished").waitForExistence(timeout: 5), "the tasks sheet, with Finished")
        XCTAssertFalse(app.buttons["taskSheet.row.sa-e"].exists, "not under Running (open); Finished starts closed")
        el("taskSheet.finished").tap()
        let row = app.buttons["taskSheet.row.sa-e"]
        XCTAssertTrue(row.waitForExistence(timeout: 5), "the ended sub-agent under Finished")
        XCTAssertTrue(row.label.contains("Sub-agent · Result unknown · 1m 21s"), row.label)
        shot("9ob-tasks-sheet-ended")
        row.tap()
        XCTAssertTrue(el("subagentSheet.title").waitForExistence(timeout: 10), "its conversation pushed")
        let chip = el("subagentSheet.state")
        XCTAssertTrue(chip.waitForExistence(timeout: 5), "the state chip")
        XCTAssertEqual(chip.label, "Result unknown")
        shot("9ob-subagent-ended-chip")
        let back = app.navigationBars.buttons.matching(NSPredicate(format: "label == 'Background tasks' OR label == 'Back'")).firstMatch
        XCTAssertTrue(back.waitForExistence(timeout: 5), "the back button")
        back.tap()
        XCTAssertTrue(waitFor(5) { !self.el("subagentSheet.title").exists }, "back at the list")
        el("taskSheet.close").tap()
        XCTAssertTrue(waitFor(5) { !self.el("taskSheet").exists }, "closed")
    }

    /// "Send now" on a queued message (agy's steer): 44 pt tall to tap at XS, L and XXXL in the
    /// phone's page. A stand-in: the queue and the steer gesture are applied to the `empty` tab's page
    /// (the page tests' state); the scripted agent has no steer gesture of its own.
    func test9mSendNowButton() {
        for size in ["UICTContentSizeCategoryXS", "UICTContentSizeCategoryL", "UICTContentSizeCategoryXXXL"] {
            launch(["-UIPreferredContentSizeCategoryName", size])
            openChatWorkspace()
            select(tab: "empty")
            _ = wait(app.webViews.firstMatch, 15, "the chat page")
            let text = "Please also list the largest file."
            let apply = "(()=>{yahuiChat.apply({header:{capabilities:{available:['prompt.submit','agent.interrupt','agent.steer'],unavailable:{}},"
                + "live:{activity:{state:'working',observed_at:'x'},requests:[],queue:[{id:'screen:0',text:{text:'\(text)'},delivery:'queued'}],tasks:[],schedules:[],settings:[]}}});"
                + "yahuiChat.setOutbox([{commandId:'c1',kind:'prompt.submit',text:'\(text)',receipt:'delivered',resolved:false,unseen:false,queue:'queued'}]);return 'ok'})()"
            XCTAssertTrue(waitFor(20) { self.page(apply) == "ok" }, "\(size): the stand-in queue applied")
            var box: [String: Any] = [:]
            let shown = waitFor(10) {
                box = self.pageJSON("(()=>{const b=document.querySelector('#tray .yx-steer');if(!b)return '{}';const r=b.getBoundingClientRect();return JSON.stringify({h:r.height,w:r.width,t:b.textContent})})()")
                return box["h"] != nil
            }
            shot("9m-send-now-\(size)")
            print("SENDNOW \(size) \(box)")
            XCTAssertTrue(shown && (box["t"] as? String) == "Send now", "\(size): Send now on the queued message \(box)")
            XCTAssertGreaterThanOrEqual(box["h"] as? Double ?? 0, 43.5, "\(size): 44 pt to tap \(box)")
            _ = page("(()=>{yahuiChat.setOutbox([]);return 'ok'})()")
            app.terminate()
        }
    }

    /// The phone's 44 pt targets (a CSS slip once cost the `::after` rule of .sa-x,
    /// .msg-copy, … its selector list): the shown .msg-copy and .sa-x reach 44 pt by their
    /// `::after`; Edit on a held message is 44 pt tall. At XS, L and XXXL.
    func test9nPhoneHitAreas() {
        for size in ["UICTContentSizeCategoryXS", "UICTContentSizeCategoryL", "UICTContentSizeCategoryXXXL"] {
            launch(["-UIPreferredContentSizeCategoryName", size])
            openChatWorkspace()
            select(tab: "rich")
            let web = wait(app.webViews.firstMatch, 15, "the chat page")
            XCTAssertTrue(waitFor(20) { web.staticTexts.count > 3 })
            // The first such control brought into view (the rich tab opens at its end, where none may be).
            let measure = "(()=>{const f=document.querySelector('.msg-copy,.sa-x,.cb-copy,.sa-all');if(f)f.scrollIntoView({block:'center'});"
                + "const o={};for(const s of ['.msg-copy','.sa-x','.cb-copy','.sa-all']){"
                + "const el=[...document.querySelectorAll(s)].find(e=>e.getClientRects().length);if(!el)continue;"
                + "const a=getComputedStyle(el,'::after');const r=el.getBoundingClientRect();"
                + "o[s]={w:parseFloat(a.width)||0,h:parseFloat(a.height)||0,content:a.content,bw:r.width,bh:r.height}}"
                + "return JSON.stringify(o)})()"
            var hits: [String: Any] = [:]
            // One rule gives all four their 44 pt ::after; the rich tab shows some of them (a message's
            // copy button only on some answers): every one shown is measured, at least one must be.
            _ = waitFor(20) { hits = self.pageJSON(measure); return !hits.isEmpty }
            if hits.isEmpty {
                // None in this page's content (it varies with the text size): the rule itself, on one
                // probe button per class in the touch page's pane, removed after.
                let probe = "(()=>{const b=document.documentElement.dataset.input==='touch'&&document.getElementById('pane');if(!b)return '{}';const o={};"
                    + "for(const c of ['msg-copy','sa-x','cb-copy','sa-all']){const e=document.createElement('button');e.className=c;"
                    + "e.textContent='x';b.appendChild(e);const a=getComputedStyle(e,'::after');const r=e.getBoundingClientRect();"
                    + "o['.'+c+' (probe)']={w:parseFloat(a.width)||0,h:parseFloat(a.height)||0,content:a.content,bw:r.width,bh:r.height};e.remove()}"
                    + "return JSON.stringify(o)})()"
                _ = waitFor(10) { hits = self.pageJSON(probe); return !hits.isEmpty }
            }
            print("HITAREAS \(size) \(hits)")
            XCTAssertFalse(hits.isEmpty, "\(size): a copy or sub-agent control is measured \(hits)")
            for (sel, v) in hits {
                let d = v as? [String: Any] ?? [:]
                XCTAssertGreaterThanOrEqual(d["w"] as? Double ?? 0, 43.5, "\(size): \(sel) 44 pt wide to tap \(d)")
                XCTAssertGreaterThanOrEqual(d["h"] as? Double ?? 0, 43.5, "\(size): \(sel) 44 pt tall to tap \(d)")
            }
            app.terminate()
            launch(["-UIPreferredContentSizeCategoryName", size])
            openChatWorkspace()
            select(tab: "empty")
            _ = wait(app.webViews.firstMatch, 15, "the chat page")
            let text = "Please also list the largest file."
            let apply = "(()=>{yahuiChat.apply({header:{capabilities:{available:['prompt.submit','agent.interrupt','agent.steer','agent.edit_queued'],unavailable:{}},"
                + "live:{activity:{state:'working',observed_at:'x'},requests:[],queue:[{id:'screen:0',text:{text:'\(text)'},delivery:'queued'}],tasks:[],schedules:[],settings:[]}}});"
                + "yahuiChat.setOutbox([{commandId:'c1',kind:'prompt.submit',text:'\(text)',receipt:'delivered',resolved:false,unseen:false,queue:'queued'}]);return 'ok'})()"
            XCTAssertTrue(waitFor(20) { self.page(apply) == "ok" }, "\(size): the stand-in queue applied")
            var box: [String: Any] = [:]
            let shown = waitFor(10) {
                box = self.pageJSON("(()=>{const b=document.querySelector('#tray .yx-edit');if(!b)return '{}';const r=b.getBoundingClientRect();return JSON.stringify({h:r.height,w:r.width,t:b.textContent})})()")
                return box["h"] != nil
            }
            shot("9n-edit-\(size)")
            print("EDITBTN \(size) \(box)")
            XCTAssertTrue(shown, "\(size): Edit on the held message \(box)")
            XCTAssertGreaterThanOrEqual(box["h"] as? Double ?? 0, 43.5, "\(size): Edit 44 pt to tap \(box)")
            _ = page("(()=>{yahuiChat.setOutbox([]);return 'ok'})()")
            app.terminate()
        }
    }

    /// The sub-agent sheet's states: a sub-agent that cannot be watched says so (not Loading forever, no
    /// composer); by real taps, opened with the hub away, it says it is loading
    /// or that it could not load (in words), never a blank sheet; with the hub back its conversation shows
    /// (reopened if the failure stayed). Hub away: the test stack (CTL/hub-down, 8 s).
    func test9kbSubagentSheetStates() throws {
        guard let ctl = env["YAHUI_CTL"] else { throw XCTSkip("no control directory: the hub is not stopped here") }
        launch()
        openChatWorkspace()
        select(tab: "rich")
        let web = wait(app.webViews.firstMatch, 15, "the chat page")
        XCTAssertTrue(waitFor(20) { web.staticTexts.count > 3 })
        // A sub-agent that cannot be watched (no such conversation), asked for as the page's Open asks: the
        // watch fails before the sheet's page is ready, and the page says so (it stayed on Loading).
        _ = page("(()=>{window.webkit.messageHandlers.yahui.postMessage({type:'openChild',conversationId:'missing-child',title:'Missing',sheet:true,state:'failed'});return 'ok'})()")
        wait(el("subagentSheet.title"), 10, "the sheet of a sub-agent that cannot be watched")
        let missing = wait(sheetPage(), 10, "its own chat page")
        let failed = waitFor(20) { self.sheetWords().contains("Couldn't load this conversation") }
        shot("k3b-subagent-sheet-unavailable")
        XCTAssertTrue(failed, "an explicit failure, not Loading: \(sheetWords().prefix(300))")
        XCTAssertFalse(missing.textViews.firstMatch.exists, "no composer in the failed sheet")
        el("subagentSheet.done").tap()
        XCTAssertTrue(waitFor(5) { !self.el("subagentSheet.title").exists }, "Done closes it")
        // The completed sub-agent (it has a transcript to show once the hub is back).
        let child = revealChildOpen()
        XCTAssertFalse(child.isEmpty, "the Open of the sub-agent \(Self.childTitle) (call \(Self.childCall))")
        let fm = FileManager.default
        try? fm.removeItem(atPath: ctl + "/hub-back")
        fm.createFile(atPath: ctl + "/hub-down", contents: Data())
        let away = waitFor(20) { self.el("pane.tabCapsule").label.contains("Reconnecting") || self.el("pane.tabCapsule").label.contains("Offline") }
        XCTAssertTrue(tapPageStable(web, Self.childOpen), "the sub-agent's Open, the hub away")
        wait(el("subagentSheet.title"), 10, "the sheet, the hub away")
        XCTAssertEqual(el("subagentSheet.title").label, Self.childTitle, "the hub away: the sheet of the sub-agent that was opened (\(child))")
        wait(sheetPage(), 10, "the sheet's own chat page")
        let words = { self.sheetWords() }
        var seen: [String] = []
        _ = waitFor(7) {
            let w = words()
            if w.contains("Loading"), !seen.contains("loading") { seen.append("loading"); self.shot("k4-subagent-sheet-loading") }
            if w.contains("Couldn't load"), !seen.contains("failed") { seen.append("failed"); self.shot("k5-subagent-sheet-failed") }
            return seen.contains("failed")
        }
        print("SHEETSTATES away=\(away) seen=\(seen) words=\(words().prefix(300))")
        XCTAssertFalse(seen.isEmpty, "the sheet says it is loading or that it could not load (not blank)")
        XCTAssertTrue(waitFor(60) { fm.fileExists(atPath: ctl + "/hub-back") }, "the hub came back (the test stack)")
        var shown = waitFor(30) { words().contains(Self.childAnswer) }
        if !shown {
            // The failure stays until the sheet is opened again (a new watch).
            el("subagentSheet.done").tap()
            _ = waitFor(5) { !self.el("subagentSheet.title").exists }
            XCTAssertEqual(revealChildOpen(), child, "the hub back: the same sub-agent's Open")
            XCTAssertTrue(tapPageStable(web, Self.childOpen), "Open again, the hub back")
            wait(el("subagentSheet.title"), 10, "the sheet again")
            wait(sheetPage(), 10, "the sheet's own chat page again")
            shown = waitFor(30) { words().contains(Self.childAnswer) }
        }
        shot("k6-subagent-sheet-hub-back")
        print("SHEETSTATES back shown=\(shown)")
        XCTAssertEqual(el("subagentSheet.title").label, Self.childTitle, "the hub back: still the sheet of \(Self.childTitle)")
        XCTAssertTrue(shown, "with the hub back the sub-agent's conversation shows")
        el("subagentSheet.done").tap()
    }

    // MARK: - Scrolling at the bottom with touch (the worst case on a real iPhone)

    func scrollState() -> [String: Any] {
        pageJSON("(()=>{const s=document.getElementById('scroller');return JSON.stringify({top:s.scrollTop,dist:s.scrollHeight-s.clientHeight-s.scrollTop,following:JSON.parse(yahuiChat.debug()).following})})()")
    }

    /// The pane switcher opened while a terminal holds the keyboard: the keyboard goes (a terminal performs no
    /// action but copy and paste, so the resign action sent to nil went past it and the keyboard stayed).
    func test9pSwitcherPutsTheTerminalsKeyboardAway() throws {
        launch()
        openChatWorkspace()
        select(tab: "rich")
        openSwitcher()
        let tiles = app.descendants(matching: .any).matching(NSPredicate(format: "identifier BEGINSWITH 'switcher.tile.'"))
        let shell = try XCTUnwrap(tiles.allElementsBoundByIndex.first { !$0.label.contains("Claude") })
        shell.tap()
        let term = wait(el("terminal.surface"), 30, "the shell pane's terminal")
        term.tap()
        wait(app.keyboards.firstMatch, 10, "the software keyboard")
        openSwitcher()
        XCTAssertTrue(waitFor(5) { !self.app.keyboards.firstMatch.exists }, "the keyboard put away as the switcher opens")
        el("switcher.done").tap()
    }

    func test9xTouchScrollAtTheBottom() {
        launch()
        openChatWorkspace()
        select(tab: "rich")
        let web = wait(app.webViews.firstMatch, 15, "the chat page")
        // To the bottom first (an earlier test may have left the page scrolled): Jump to latest, as a person would.
        _ = page("(()=>{const s=document.getElementById('scroller');s.scrollTop=s.scrollHeight;return 'ok'})()")
        XCTAssertTrue(waitFor(15) { (self.scrollState()["following"] as? Bool) == true }, "the page at the bottom, following: \(scrollState()) \(page("1+1") ?? "no bridge")")
        let start = web.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.45))
        // A slow drag down (the content moves up) of 60 pt from the bottom: it leaves the bottom and stays
        // where the finger left it, with no shaking back to the bottom.
        start.press(forDuration: 0.15, thenDragTo: start.withOffset(CGVector(dx: 0, dy: 60)), withVelocity: .slow, thenHoldForDuration: 0.3)
        var samples: [[String: Any]] = []
        for _ in 0..<6 { samples.append(scrollState()); RunLoop.current.run(until: Date().addingTimeInterval(0.4)) }
        let dists = samples.compactMap { $0["dist"] as? Double }
        print("SCROLL slow-up \(samples)")
        XCTAssertTrue(samples.allSatisfy { ($0["following"] as? Bool) == false }, "a slow drag up leaves the bottom: \(samples)")
        XCTAssertTrue((dists.min() ?? 0) > 20, "it stays away from the bottom: \(dists)")
        XCTAssertTrue(((dists.max() ?? 0) - (dists.min() ?? 0)) < 3, "it does not move by itself (no jitter): \(dists)")
        // Back to the bottom with a drag up past the end (the bounce): it follows again and rests at the bottom.
        start.press(forDuration: 0.05, thenDragTo: start.withOffset(CGVector(dx: 0, dy: -300)), withVelocity: .fast, thenHoldForDuration: 0)
        XCTAssertTrue(waitFor(5) { let s = self.scrollState(); return (s["following"] as? Bool) == true && ((s["dist"] as? Double) ?? 99) < 2 },
                      "after the bounce at the bottom it follows: \(scrollState())")
        // A slow drag of a few points only (the old jitter's case): it leaves the bottom too.
        start.press(forDuration: 0.15, thenDragTo: start.withOffset(CGVector(dx: 0, dy: 14)), withVelocity: .slow, thenHoldForDuration: 0.3)
        let few = (0..<4).map { _ -> [String: Any] in let s = scrollState(); RunLoop.current.run(until: Date().addingTimeInterval(0.3)); return s }
        print("SCROLL few-points \(few)")
        XCTAssertTrue(few.allSatisfy { ($0["following"] as? Bool) == false }, "a few points up leave the bottom and stay: \(few)")
        shot("s1-scrolled-up")
    }
}
