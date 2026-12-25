import UIKit
import XCTest

/// The rich tab's agent pane, chat → terminal → chat in a loop against the test stack (a real terminal view): the chat
/// page first, then ZeroKit; slowly and quickly; with the keyboard up in the terminal before switching back and in the
/// chat before switching away; by the pane menu and by the pane switcher's long-press menu; while the terminal is still
/// attaching; with the app's Home and the system's Home between switches; in landscape. After each switch the app runs.
extension PhoneFlowTests {
    enum SwitchWay { case menu, switcher }

    func chatId(_ zerokit: Bool) -> String { zerokit ? "pane.chat.zerokit" : "pane.chat" }

    /// The agent pane to its terminal or back to its chat, by the pane menu or the switcher tile's long-press menu.
    func flip(toTerminal: Bool, by way: SwitchWay) {
        switch way {
        case .menu:
            menu(toTerminal ? "toTUI" : "toGUI")
        case .switcher:
            let item = app.buttons[toTerminal ? "Show Terminal" : "Show Chat"]
            // A press read as a tap selects the pane (the same one) and closes the switcher: open it again.
            for _ in 0..<3 where !item.exists {
                if !el("switcher.done").exists { openSwitcher() }
                let tiles = app.descendants(matching: .any).matching(NSPredicate(format: "identifier BEGINSWITH 'switcher.tile.'"))
                guard let tile = tiles.allElementsBoundByIndex.first(where: { $0.label.contains("Claude") }) else {
                    XCTFail("the agent's tile in the switcher"); return
                }
                tile.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.3)).press(forDuration: 1.5)
                _ = item.waitForExistence(timeout: 3)
            }
            wait(item, 5, "the tile menu's \(item.label)").tap()
        }
    }

    func assertRuns(_ what: String) {
        XCTAssertEqual(app.state, .runningForeground, "\(what): the app runs")
    }

    /// Chat → terminal → chat once. `settle`: each side is waited for (the terminal's surface drawn), else the next
    /// switch follows at once. `typeInTerminal`: the terminal has the keyboard (a tap if it did not take it) as it
    /// is switched back.
    func roundTrip(_ zk: Bool, by way: SwitchWay, settle: Bool, _ what: String, typeInTerminal: Bool = false) {
        flip(toTerminal: true, by: way)
        assertRuns("\(what), to the terminal")
        if settle {
            let term = wait(el("terminal.surface"), 20, "\(what): the agent's terminal")
            if typeInTerminal {
                if !app.keyboards.firstMatch.waitForExistence(timeout: 3) { term.tap() }
                XCTAssertTrue(app.keyboards.firstMatch.waitForExistence(timeout: 5), "\(what): the keyboard in the terminal")
            } else {
                Thread.sleep(forTimeInterval: 0.5)
            }
        }
        flip(toTerminal: false, by: way)
        assertRuns("\(what), to the chat")
        if settle { wait(el(chatId(zk)), 15, "\(what): the chat again") }
    }

    /// Back to Home (the app's) and into the workspace again: the pane as it was left.
    func homeAndBack() {
        wait(el("pane.back"), 10, "Back").tap()
        workspaceRow("chat-agents").tap()
        wait(el("pane.tabCapsule"), 10, "the tab capsule")
    }

    /// The system's Home and back to the app.
    func systemHomeAndBack() {
        XCUIDevice.shared.press(.home)
        Thread.sleep(forTimeInterval: 2)
        app.activate()
        XCTAssertTrue(app.wait(for: .runningForeground, timeout: 10), "the app back in front")
    }

    /// Settings › Appearance › Renderer: its segment `index` (0 the page, 1 ZeroKit); then the rich tab's chat again.
    func useRenderer(_ index: Int) {
        if el("pane.back").exists { el("pane.back").tap() }
        app.showHomeTab("Settings")
        wait(el("settings.appearance"), 10, "Settings › Appearance").tap()
        wait(el("settings.renderer").buttons.element(boundBy: index), 5, "the renderer's segment \(index)").tap()
        app.navigationBars.buttons.element(boundBy: 0).tap()
        app.showHomeTab("Machines")
        workspaceRow("chat-agents").tap()
        wait(el("pane.tabCapsule"), 10, "the tab capsule")
        select(tab: "rich")
    }

    /// Every way and state of the switch on one renderer.
    func switchLoop(zerokit zk: Bool) {
        let chat = chatId(zk)
        let tag = zk ? "zk" : "web"
        wait(el(chat), 20, "the rich tab's chat")
        // The pane menu, slowly: Show Terminal gives the terminal the keyboard as it shows.
        for i in 0..<3 { roundTrip(zk, by: .menu, settle: true, "\(tag) slow \(i)") }
        // Quickly: each switch at once after the last.
        for i in 0..<6 { roundTrip(zk, by: .menu, settle: false, "\(tag) quick \(i)") }
        wait(el(chat), 15, "\(tag): the chat after the quick switches")
        // The keyboard up in the terminal as it is switched back.
        for i in 0..<3 { roundTrip(zk, by: .menu, settle: true, "\(tag) typing in the terminal \(i)", typeInTerminal: true) }
        // The keyboard up in the chat as it is switched away.
        for i in 0..<3 {
            let field = wait(composer("composer.field"), 10, "\(tag): the message box")
            field.tap()
            XCTAssertTrue(app.keyboards.firstMatch.waitForExistence(timeout: 5), "\(tag): the keyboard in the chat")
            field.typeText("d")
            roundTrip(zk, by: .menu, settle: true, "\(tag) typing in the chat \(i)")
        }
        shot("switch-\(tag)-1-typed")
        // The pane switcher's long-press menu: Show Terminal, Show Chat.
        for i in 0..<3 { roundTrip(zk, by: .switcher, settle: true, "\(tag) switcher \(i)") }
        for i in 0..<2 { roundTrip(zk, by: .switcher, settle: false, "\(tag) switcher quick \(i)") }
        wait(el(chat), 15, "\(tag): the chat after the switcher")
        // While the terminal is still attaching: back to the chat as soon as the terminal's pane shows.
        for i in 0..<4 {
            flip(toTerminal: true, by: .menu)
            wait(el("pane.terminal"), 10, "\(tag) attaching \(i): the terminal's pane")
            flip(toTerminal: false, by: .menu)
            assertRuns("\(tag) attaching \(i)")
            wait(el(chat), 15, "\(tag) attaching \(i): the chat again")
        }
        // The app's Home between the switches, also while the terminal attaches.
        for i in 0..<2 {
            flip(toTerminal: true, by: .menu)
            if i == 0 { wait(el("terminal.surface"), 20, "\(tag) home \(i): the terminal") }
            homeAndBack()
            wait(el("pane.terminal"), 15, "\(tag) home \(i): the terminal again")
            flip(toTerminal: false, by: .menu)
            wait(el(chat), 15, "\(tag) home \(i): the chat")
            homeAndBack()
            wait(el(chat), 15, "\(tag) home \(i): the chat again")
            assertRuns("\(tag) home \(i)")
        }
        // The system's Home between the switches.
        for i in 0..<2 {
            flip(toTerminal: true, by: .menu)
            wait(el("terminal.surface"), 20, "\(tag) system home \(i): the terminal")
            systemHomeAndBack()
            wait(el("pane.terminal"), 15, "\(tag) system home \(i): the terminal again")
            flip(toTerminal: false, by: .menu)
            wait(el(chat), 15, "\(tag) system home \(i): the chat")
            systemHomeAndBack()
            wait(el(chat), 15, "\(tag) system home \(i): the chat again")
        }
        // Landscape.
        XCUIDevice.shared.orientation = .landscapeLeft
        Thread.sleep(forTimeInterval: 1)
        for i in 0..<3 { roundTrip(zk, by: .menu, settle: true, "\(tag) landscape \(i)", typeInTerminal: i == 2) }
        for i in 0..<3 { roundTrip(zk, by: .menu, settle: false, "\(tag) landscape quick \(i)") }
        wait(el(chat), 15, "\(tag): the chat in landscape")
        shot("switch-\(tag)-2-landscape")
        XCUIDevice.shared.orientation = .portrait
        Thread.sleep(forTimeInterval: 1)
        roundTrip(zk, by: .menu, settle: true, "\(tag) portrait again")
        shot("switch-\(tag)-3-end")
        assertRuns("\(tag) at the end")
    }

    // 4b. The agent pane's switch between its chat and its real terminal, in a loop: the chat page, then ZeroKit.
    func test4bTerminalSwitchLoop() {
        // A missed wait goes on to the next switch: what is looked for is a crash, which every later step reports.
        continueAfterFailure = true
        launch()
        openChatWorkspace()
        select(tab: "rich")
        defer {
            XCUIDevice.shared.orientation = .portrait
            useRenderer(0)
        }
        // The chat page first: an earlier run that stopped half way may have left ZeroKit.
        useRenderer(0)
        switchLoop(zerokit: false)
        useRenderer(1)
        switchLoop(zerokit: true)
    }
    // 4c. The system's Home and back, first with the chat shown, then with the agent's terminal shown: the app answers
    // again each time (with the terminal it stopped answering once in 4b).
    func test4cSystemHomeWithTheTerminal() {
        continueAfterFailure = true
        launch()
        openChatWorkspace()
        select(tab: "rich")
        // The chat page: an earlier run that stopped half way may have left ZeroKit.
        useRenderer(0)
        // A launch restores the pane as it was left: its terminal, if an earlier run stopped there.
        if el("pane.terminal").waitForExistence(timeout: 3) { flip(toTerminal: false, by: .menu) }
        wait(el("pane.chat"), 20, "the rich tab's chat")
        func backAnswers(_ what: String, _ id: String) -> Bool {
            systemHomeAndBack()
            Thread.sleep(forTimeInterval: 15)
            let ok = el(id).waitForExistence(timeout: 10)
            XCTAssertTrue(ok, "\(what): the app answers after the system's Home")
            return ok
        }
        guard backAnswers("chat", "pane.chat") else { return }
        for i in 0..<3 {
            flip(toTerminal: true, by: .menu)
            wait(el("terminal.surface"), 20, "terminal \(i): the agent's terminal")
            guard backAnswers("terminal \(i)", "pane.terminal") else { return }
            flip(toTerminal: false, by: .menu)
            wait(el("pane.chat"), 15, "terminal \(i): the chat again")
        }
    }
    // 4d. The shown terminal goes while it holds the keyboard (its shell exits, the pane closes): the pane screen goes
    // on with the tab's other pane and the app answers. The rich tab's shell pane is gone after it: run it last.
    func test4dClosingTheShownTerminalWithItsKeyboard() throws {
        launch()
        openChatWorkspace()
        select(tab: "rich")
        openSwitcher()
        let tiles = app.descendants(matching: .any).matching(NSPredicate(format: "identifier BEGINSWITH 'switcher.tile.'"))
        try XCTUnwrap(tiles.allElementsBoundByIndex.first { !$0.label.contains("Claude") }).tap()
        let term = wait(el("terminal.surface"), 30, "the shell's terminal")
        term.tap()
        wait(app.keyboards.firstMatch, 10, "the keyboard in the terminal")
        ctl("run", "exit")
        XCTAssertTrue(waitFor(30) { !self.el("terminal.surface").exists }, "the shell's terminal gone with its pane")
        Thread.sleep(forTimeInterval: 3)
        assertRuns("the terminal closed")
        XCTAssertTrue(el("pane.tabCapsule").waitForExistence(timeout: 10), "the app answers after the terminal closed")
    }
}
