import UIKit
import XCTest

/// The pane menu's Show Terminal and Show Chat on a chat drawn by ZeroKit: the chat goes and comes back, slowly and
/// quickly, while an answer streams, with the keyboard up, with a selection, with find open, in landscape and right
/// after the pane opened. Each time the chat is back it draws again, and the app keeps running.
extension ZeroKitTouchChatTests {
    /// The pane menu's `id` (`toTUI`, `toGUI`), tapped as soon as it shows (`settle`: the chat, `chat` its identifier,
    /// or the terminal is waited for after).
    func switchPane(_ id: String, settle: Bool, chat: String = "pane.chat.zerokit") {
        el("pane.map").tap()
        wait(el("pane.menu.\(id)"), 4, "the pane menu's \(id)").tap()
        guard settle else { return }
        if id == "toTUI" {
            XCTAssertTrue(waitFor(10) { !self.el(chat).exists }, "the chat gave way to the terminal")
        } else {
            wait(el(chat), 10, "the chat again")
        }
    }

    /// To the terminal and back `times` times; then the chat is back, draws (ZeroKit's) and the app runs.
    func switchAndBack(_ times: Int, settle: Bool, _ what: String, chat id: String = "pane.chat.zerokit",
                       file: StaticString = #filePath, line: UInt = #line) {
        for i in 0..<times {
            switchPane("toTUI", settle: settle, chat: id)
            if settle { Thread.sleep(forTimeInterval: 0.4) }
            switchPane("toGUI", settle: settle, chat: id)
            XCTAssertEqual(app.state, .runningForeground, "\(what): the app runs after switch \(i + 1)", file: file, line: line)
        }
        let chat = wait(el(id), 10, "the chat after \(what)")
        guard id == "pane.chat.zerokit" else {
            chat.swipeDown(velocity: .slow)
            XCTAssertEqual(app.state, .runningForeground, "\(what): the app runs", file: file, line: line)
            return
        }
        let before = Int(state()["frames"] ?? "") ?? -1
        chat.swipeDown(velocity: .slow)
        XCTAssertTrue(waitFor(4) { (Int(self.state()["frames"] ?? "") ?? -1) > before }, "\(what): the chat draws again", file: file, line: line)
        XCTAssertEqual(app.state, .runningForeground, "\(what): the app runs", file: file, line: line)
        print("mem after \(what): \(state()["mem"] ?? "-")")
    }

    /// The long demo with the chat page (the renderer iOS starts with), kingfish's chat open.
    func openWebChat(_ extra: [String: String] = [:]) -> XCUIElement {
        app.launchArguments = ["-YahuiReset", "-appearanceTheme", "light"]
        app.launchEnvironment["YAHUI_UITEST_DEMO"] = "1"
        app.launchEnvironment["YAHUI_UITEST_DEMO_LONG"] = "1"
        for (k, v) in extra { app.launchEnvironment[k] = v }
        app.launch()
        app.showHomeTab("Machines")
        wait(el("home.row.kingfish"), 15, "kingfish on build-box").tap()
        let chat = wait(el("pane.chat"), 15, "the chat page")
        XCTAssertTrue(app.webViews.firstMatch.waitForExistence(timeout: 15), "the chat page's web view")
        return chat
    }

    func testSwitchingTheChatPageToTheTerminalAndBack() {
        _ = openWebChat(["YAHUI_UITEST_DEMO_STREAM": "1"])
        Thread.sleep(forTimeInterval: 2)
        switchAndBack(3, settle: true, "slow switches of the page", chat: "pane.chat")
        switchAndBack(6, settle: false, "quick switches of the page", chat: "pane.chat")
        let field = el("composer.field")
        for _ in 0..<2 {
            field.tap()
            field.typeText("d")
            switchAndBack(1, settle: true, "a switch of the page with the keyboard up", chat: "pane.chat")
        }
        XCUIDevice.shared.orientation = .landscapeLeft
        defer { XCUIDevice.shared.orientation = .portrait }
        Thread.sleep(forTimeInterval: 1)
        switchAndBack(3, settle: true, "switches of the page in landscape", chat: "pane.chat")
        XCUIDevice.shared.orientation = .portrait
        el("pane.back").tap()
        wait(el("home.row.kingfish"), 10, "kingfish on build-box").tap()
        switchAndBack(3, settle: false, "quick switches of the page right after opening", chat: "pane.chat")
        shot("crash-07-page")
    }

    func testSwitchingToTheTerminalAndBack() {
        let chat = openChat(["YAHUI_UITEST_DEMO_STREAM": "1"])
        _ = chat; Thread.sleep(forTimeInterval: 2)
        print("mem at start: \(state()["mem"] ?? "-")")
        switchAndBack(3, settle: true, "slow switches while streaming")
        switchAndBack(6, settle: false, "quick switches while streaming")
        shot("crash-01-back")
    }

    func testSwitchingToTheTerminalWithTheKeyboardUp() {
        let chat = openChat()
        atRest(chat)
        for _ in 0..<3 {
            let field = el("composer.field")
            field.tap()
            field.typeText("d")
            XCTAssertTrue(app.keyboards.firstMatch.waitForExistence(timeout: 3), "the software keyboard")
            switchAndBack(1, settle: true, "a switch with the keyboard up")
        }
        shot("crash-02-keyboard")
    }

    func testSwitchingToTheTerminalWithASelection() {
        let chat = openChat()
        atRest(chat)
        for _ in 0..<3 {
            chat.coordinate(withNormalizedOffset: CGVector(dx: 0.4, dy: 0.35)).press(forDuration: 1.0)
            _ = waitFor(3) { (self.state()["sel"] ?? "none") != "none" }
            print("selection before the switch: \(state()["sel"] ?? "-")")
            switchAndBack(1, settle: true, "a switch with a selection")
        }
        shot("crash-03-selection")
    }

    func testSwitchingToTheTerminalWithFindOpen() {
        let chat = openChat()
        atRest(chat)
        for _ in 0..<3 {
            if !el("find.bar").exists { openFind() }
            typeFind("lock")
            switchAndBack(1, settle: true, "a switch with find open")
        }
        shot("crash-04-find")
    }

    func testSwitchingToTheTerminalInLandscape() {
        let chat = openChat(["YAHUI_UITEST_DEMO_STREAM": "1"])
        _ = chat; Thread.sleep(forTimeInterval: 2)
        XCUIDevice.shared.orientation = .landscapeLeft
        defer { XCUIDevice.shared.orientation = .portrait }
        Thread.sleep(forTimeInterval: 1)
        switchAndBack(3, settle: true, "slow switches in landscape")
        switchAndBack(4, settle: false, "quick switches in landscape")
        XCUIDevice.shared.orientation = .portrait
        switchAndBack(2, settle: true, "switches back in portrait")
        shot("crash-05-landscape")
    }

    func testSwitchingToTheTerminalRightAfterOpening() {
        openChat()
        // At once, before the conversation has come to rest.
        switchAndBack(4, settle: false, "quick switches right after opening")
        el("pane.back").tap()
        wait(el("home.row.kingfish"), 10, "kingfish on build-box").tap()
        switchPane("toTUI", settle: false)
        switchPane("toGUI", settle: false)
        switchAndBack(1, settle: true, "a switch right after opening again")
        shot("crash-06-opening")
    }
}
