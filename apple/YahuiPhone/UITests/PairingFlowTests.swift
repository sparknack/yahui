import XCTest

// Pairing with a Mac in the Simulator (docs/02-gateway/02.07): the Mac side is
// a test hub that the test runner starts on the host (loopback only, port 17443,
// a test Herdr added), asked through YAHUI_CTL files:
//   pair-start {"ttl": s?, "image": bool?}  → pair-text (and the QR in Photos: pair-media)
//   pair-tamper → pair-text-tampered;  listen-off → listen-done;  pair-stop
// 1. Paste the text: the name field, paired, Home shows the Mac's workspaces,
//    Settings › Machines shows the route.
// 2. Choose Image: the QR code from the photo library (Vision decodes it).
// 3. Failure screens: an expired code (not dialled), the Mac not listening,
//    another fingerprint ("another computer answered").
// 4. Opt-in (YAHUI_RELAY_TEST, a real relay): paired directly, then with the
//    Mac's listener off the Mac is reached through the relay ("Relay · host").
// Each test starts from a reset app (no saved credential).

final class PairingFlowTests: XCTestCase {
    let env = ProcessInfo.processInfo.environment
    var app: XCUIApplication!

    override func setUpWithError() throws {
        try XCTSkipIf(UIDevice.current.userInterfaceIdiom == .pad, "iPhone only")
        try XCTSkipIf(env["YAHUI_CTL"] == nil, "needs the test stack (YAHUI_CTL)")
        continueAfterFailure = false
        app = XCUIApplication()
    }

    override func tearDown() {
        request("pair-stop", "")
        super.tearDown()
    }

    func launch() {
        app.launchArguments = ["-YahuiReset"]
        if let ctl = env["YAHUI_CTL"] { app.launchEnvironment["YAHUI_CTL"] = ctl }
        app.launch()
    }

    func el(_ id: String) -> XCUIElement { app.descendants(matching: .any).matching(identifier: id).firstMatch }

    @discardableResult
    func wait(_ e: XCUIElement, _ t: TimeInterval = 30, _ what: String = "") -> XCUIElement {
        XCTAssertTrue(e.waitForExistence(timeout: t), "missing \(what.isEmpty ? e.description : what)")
        return e
    }

    func shot(_ name: String) {
        guard let dir = env["YAHUI_SHOTS"] else { return }
        try? XCUIScreen.main.screenshot().pngRepresentation.write(to: URL(fileURLWithPath: dir).appendingPathComponent(name + ".png"))
    }

    // MARK: the host

    var ctl: URL { URL(fileURLWithPath: env["YAHUI_CTL"]!) }

    func request(_ name: String, _ body: String) {
        guard env["YAHUI_CTL"] != nil else { return }
        try? body.write(to: ctl.appendingPathComponent(name), atomically: true, encoding: .utf8)
    }

    func answer(_ name: String, _ t: TimeInterval = 120) -> String? {
        let f = ctl.appendingPathComponent(name)
        let end = Date().addingTimeInterval(t)
        while Date() < end {
            if let s = try? String(contentsOf: f, encoding: .utf8) { return s }
            RunLoop.current.run(until: Date().addingTimeInterval(0.25))
        }
        return nil
    }

    func code(ttl: Int? = nil, image: Bool = false) throws -> String {
        for n in ["pair-text", "pair-media", "pair-text-tampered", "listen-done"] {
            try? FileManager.default.removeItem(at: ctl.appendingPathComponent(n))
        }
        var o: [String: Any] = ["image": image]
        if let ttl { o["ttl"] = ttl }
        request("pair-start", String(data: try JSONSerialization.data(withJSONObject: o), encoding: .utf8)!)
        let text = try XCTUnwrap(answer("pair-text"), "the Mac opened no code")
        XCTAssertTrue(text.hasPrefix("yahui-pair:1:"), "a pairing code: \(text.prefix(20))")
        return text
    }

    // MARK: the phone

    func openPairing() {
        launch()
        wait(el("home.pair"), 15, "the not-paired state").tap()
        wait(el("pair.field"), 10, "the pairing screen")
    }

    func enter(_ text: String) {
        UIPasteboard.general.string = text
        let field = el("pair.field")
        let paste = el("pair.paste")
        if paste.exists { paste.tap() }
        let filled = { (field.value as? String ?? "").hasPrefix("yahui-pair:") }
        let end = Date().addingTimeInterval(3)
        while !filled() && Date() < end { RunLoop.current.run(until: Date().addingTimeInterval(0.25)) }
        if !filled() {
            field.tap()
            field.typeText(text)
        }
        // Out of the editor (the keyboard covers the footer that shows what the code names).
        if app.keyboards.count > 0, app.toolbars.buttons["Done"].exists { app.toolbars.buttons["Done"].tap() }
    }

    /// The failure shown, in words (the Label of pairing.error, the footer of pair.error, or the notice).
    func failureText() -> String {
        for id in ["pairing.error", "pair.error", "pairing.notice"] where el(id).exists { return el(id).label }
        return ""
    }

    /// The failure and the screen's texts, lower-cased (the error Label's own label can be its icon's name).
    func screenWords() -> String {
        (failureText() + " " + app.staticTexts.allElementsBoundByIndex.prefix(12).map { $0.label }.joined(separator: " ")).lowercased()
    }

    func name(_ n: String) {
        let f = wait(el("pairing.name"), 5, "the device name field")
        f.tap()
        if let v = f.value as? String, !v.isEmpty {
            f.typeText(String(repeating: XCUIKeyboardKey.delete.rawValue, count: v.count))
        }
        f.typeText(n)
    }

    // 1. Paste the text.
    func test1PasteTextPairsAndShowsTheMac() throws {
        openPairing()
        let text = try code()
        name("Sim Phone")
        enter(text)
        if !el("pair.found").waitForExistence(timeout: 20) { shot("p1-no-found") }
        wait(el("pair.found"), 1, "what the code names (the Mac and its addresses)")
        shot("p1-pairing-entry")
        el("pair.submit").tap()
        wait(el("pairing.done"), 40, "paired")
        shot("p1-paired")
        el("pairing.close").tap()
        app.showHomeTab("Machines")
        wait(app.descendants(matching: .any).matching(identifier: "home.row.chat-agents").firstMatch, 60,
             "the Mac's workspaces on Home (catalog through the new device key)")
        shot("p1-home")
        app.showHomeTab("Settings")
        wait(el("settings.machines"), 5).tap()
        let row = wait(app.descendants(matching: .any).matching(NSPredicate(format: "identifier BEGINSWITH 'machine.'")).firstMatch,
                       15, "a machine with its route")
        XCTAssertTrue(row.label.contains("127.0.0.1") || row.label.lowercased().contains("direct") || row.label.lowercased().contains("mac"),
                      "the route shown: \(row.label)")
        shot("p1-routes")
    }

    // 2. Choose Image: the QR code from Photos.
    func test2ChooseImagePairs() throws {
        // The system photo picker runs out of process: in the iOS 26 Simulator a tap on its newest
        // photo did not reliably come back to the app (once marked, once not taken, once an image
        // the app reported as "No code found"). Opt in with YAHUI_PICKER_TEST=1; verify by hand.
        try XCTSkipUnless(env["YAHUI_PICKER_TEST"] != nil, "the photo picker is not reliably drivable here")
        openPairing()
        _ = try code(image: true)
        XCTAssertEqual(answer("pair-media"), "ok", "the QR image added to the simulator's photos")
        name("Sim Photo")
        if app.keyboards.buttons["return"].exists { app.keyboards.buttons["return"].tap() }
        el("pairing.image").tap()
        // The system photo picker (out of process): the newest photo is the grid's first cell
        // (the QR just added), tapped by its position on the screen.
        sleep(3)
        let picked = app.wait(for: .runningForeground, timeout: 2)
        app.coordinate(withNormalizedOffset: CGVector(dx: 0.16, dy: 0.43)).tap()
        shot("p2-picker")
        XCTAssertTrue(picked, "an image in the photo picker")
        // The picker marks the photo; on this iOS it returns it with its confirming button.
        for title in ["Add", "Done", "Choose"] {
            let b = app.buttons[title]
            if b.waitForExistence(timeout: 2), b.isHittable { b.tap(); break }
        }
        wait(el("pairing.done"), 40, "paired from the QR image")
        shot("p2-paired")
    }

    // 3. Failure screens.
    func test3FailureScreens() throws {
        // An expired code: not dialled, said so.
        openPairing()
        let expired = try code(ttl: 2)
        sleep(4)
        enter(expired)
        if el("pair.submit").isEnabled { el("pair.submit").tap() }
        let said = el("pairing.error").waitForExistence(timeout: 20) || el("pair.error").waitForExistence(timeout: 2)
            || el("pairing.notice").waitForExistence(timeout: 2)
        shot("p3-expired")
        XCTAssertTrue(said, "an expired code is refused on the phone")
        // Within the phone's 120 s clock-skew allowance it dials an expired code; the Mac's `pair` has
        // ended at expiry and the hub answers "closed", which the phone shows as expired (the code's time is up).
        let words = (failureText() + " " + app.staticTexts.allElementsBoundByIndex.prefix(12).map { $0.label }.joined(separator: " ")).lowercased()
        XCTAssertTrue(words.contains("this code has expired"), "the screen says the code has expired: \(failureText())")
        print("p3 expired: \(failureText())")

        // The Mac not listening: the code's addresses do not answer.
        app.terminate()
        openPairing()
        let text = try code()
        request("listen-off", "")
        XCTAssertNotNil(answer("listen-done", 30))
        enter(text)
        el("pair.submit").tap()
        wait(el("pairing.error"), 40, "the Mac not reachable")
        shot("p3-not-listening")
        print("p3 not listening: \(failureText())")

        // Another fingerprint: another computer answered.
        app.terminate()
        openPairing()
        _ = try code()
        request("pair-tamper", "")
        let tampered = try XCTUnwrap(answer("pair-text-tampered", 30))
        enter(tampered)
        el("pair.submit").tap()
        wait(el("pairing.error"), 40, "the fingerprint mismatch")
        shot("p3-tampered")
        XCTAssertFalse(failureText().isEmpty)
        print("p3 tampered: \(failureText())")
    }

    // 5. Projects on several machines: the same workspaces on This Mac and on a
    //    second machine (fake ssh, the same test Herdr) are the Mac sidebar's Projects; Home shows
    //    them as project → machine → workspaces, and a workspace opens from there.
    func test5ProjectsOnTwoMachines() throws {
        openPairing()
        for n in ["pair-text", "fakebox-state"] { try? FileManager.default.removeItem(at: ctl.appendingPathComponent(n)) }
        request("pair-start", #"{"fakebox": true}"#)
        XCTAssertEqual(answer("fakebox-state", 200), "added", "a second machine on the test hub")
        let text = try XCTUnwrap(answer("pair-text"), "the Mac opened no code")
        name("Sim Projects")
        enter(text)
        wait(el("pair.found"), 20, "what the code names")
        el("pair.submit").tap()
        wait(el("pairing.done"), 40, "paired")
        el("pairing.close").tap()
        app.showHomeTab("Projects")
        // The project row: on two machines (its line says so) once the second machine's catalog is in.
        let project = app.descendants(matching: .any).matching(NSPredicate(format: "identifier == 'home.row.chat-agents' AND label CONTAINS '2 machines'")).firstMatch
        if !project.waitForExistence(timeout: 120) { shot("p5-home-no-projects") }
        wait(project, 1, "the chat-agents project on two machines (Home's Projects)")
        shot("p5-home-projects")
        // Groups open in place: project → machine → worktree, no new screen.
        project.tap()
        wait(el("home.row.This Mac"), 10, "This Mac under the project, in place")
        let box = wait(el("home.row.Fake box"), 10, "the second machine under the project")
        XCTAssertTrue(project.exists, "the project row stays (no screen was pushed)")
        shot("p5-project-machines")
        box.tap()
        let rows = app.descendants(matching: .any).matching(NSPredicate(format: "identifier == 'home.row.chat-agents' AND NOT (label CONTAINS 'machines')"))
        XCTAssertTrue(rows.firstMatch.waitForExistence(timeout: 10), "the project's workspace on the second machine, under it")
        XCTAssertGreaterThan(rows.firstMatch.frame.minY, box.frame.maxY - 1, "listed under its machine")
        // Remembered: after a relaunch the project and the machine are still open.
        app.terminate()
        app.launchArguments = []   // no reset: the pairing, Home's tab and its open groups stay
        app.launch()
        let stillOpen = el("home.row.Fake box").waitForExistence(timeout: 60)
        if !stillOpen {
            shot("p5-relaunch-closed")
            print("p5 relaunch rows: \(app.descendants(matching: .any).matching(NSPredicate(format: "identifier BEGINSWITH 'home.row.'")).allElementsBoundByIndex.map { "\($0.identifier)=\($0.label)|\($0.value as? String ?? "")" })")
        }
        XCTAssertTrue(stillOpen, "the open project is still open after a relaunch")
        XCTAssertTrue(rows.firstMatch.waitForExistence(timeout: 30), "and its open machine too")
        shot("p5-project-open-relaunch")
        let ws = rows.firstMatch
        ws.tap()
        wait(app.descendants(matching: .any).matching(identifier: "pane.tabCapsule").firstMatch, 30, "the workspace opened")
        shot("p5-opened")
    }

    /// A code with its relay only (no direct address), from a test hub on the relay.
    func relayOnlyCode() throws -> String {
        for n in ["pair-text", "relay-state", "listen-done", "pair-text-relay", "pair-events"] {
            try? FileManager.default.removeItem(at: ctl.appendingPathComponent(n))
        }
        request("pair-start", #"{"relay": true}"#)
        XCTAssertEqual(answer("relay-state", 90), "connected", "the test hub on the relay")
        _ = try XCTUnwrap(answer("pair-text"), "the Mac opened no code")
        request("pair-relay-only", "")
        return try XCTUnwrap(answer("pair-text-relay", 10), "the relay-only code")
    }

    func macSaw(_ event: String, _ t: TimeInterval) -> Bool {
        let end = Date().addingTimeInterval(t)
        while Date() < end {
            if let s = try? String(contentsOf: ctl.appendingPathComponent("pair-events"), encoding: .utf8),
               s.split(separator: "\n").contains(Substring(event)) { return true }
            RunLoop.current.run(until: Date().addingTimeInterval(0.25))
        }
        return false
    }

    // 6. Pairing through the relay (02.08): the phone says it waits for approval on the Mac; the
    //    owner allows (paired), declines (the phone says so), or does not answer (timed out).
    func test6RelayPairingWaitsForApproval() throws {
        try XCTSkipUnless(env["YAHUI_RELAY_TEST"] != nil, "needs a relay (YAHUI_RELAY_TEST)")
        for answerWith in ["decline", "none", "allow"] {
            openPairing()
            let text = try relayOnlyCode()
            name("Sim Relay \(answerWith)")
            enter(text)
            wait(el("pair.found"), 20, "what the code names")
            el("pair.submit").tap()
            wait(el("pairing.waiting"), 40, "waiting for approval on the Mac (\(answerWith))")
            XCTAssertTrue(macSaw("approval", 20), "the Mac was asked (\(answerWith))")
            shot("p6-waiting-\(answerWith)")
            switch answerWith {
            case "allow":
                request("pair-answer", "allow")
                wait(el("pairing.done"), 40, "paired after Allow")
                shot("p6-paired")
            case "decline":
                request("pair-answer", "decline")
                wait(el("pairing.error"), 30, "declined")
                shot("p6-declined")
                print("p6 declined: \(screenWords())")
                XCTAssertTrue(screenWords().contains("declined on the mac"), "says it was declined: \(screenWords())")
            default:
                wait(el("pairing.error"), 100, "not approved in time")
                shot("p6-timeout")
                print("p6 timeout: \(screenWords())")
                XCTAssertTrue(screenWords().contains("did not approve in time") && !screenWords().contains("declin"),
                              "a timeout, not a decline: \(screenWords())")
            }
            app.terminate()
        }
    }

    // 4. Through the relay: pairing is direct; with the Mac's listener off the phone
    //    keeps the Mac through the relay and Settings › Machines says so.
    func test4RelayWhenTheMacStopsListening() throws {
        try XCTSkipUnless(env["YAHUI_RELAY_TEST"] != nil, "needs a real relay (YAHUI_RELAY_TEST)")
        openPairing()
        for n in ["pair-text", "relay-state", "listen-done"] {
            try? FileManager.default.removeItem(at: ctl.appendingPathComponent(n))
        }
        request("pair-start", #"{"relay": true}"#)
        XCTAssertEqual(answer("relay-state", 90), "connected", "the test hub on the relay")
        let text = try XCTUnwrap(answer("pair-text"), "the Mac opened no code")
        name("Sim Relay")
        enter(text)
        wait(el("pair.found"), 20, "what the code names")
        el("pair.submit").tap()
        wait(el("pairing.done"), 40, "paired")
        el("pairing.close").tap()
        app.showHomeTab("Machines")
        wait(app.descendants(matching: .any).matching(identifier: "home.row.chat-agents").firstMatch, 60,
             "the Mac's workspaces on Home")
        request("listen-off", "")
        XCTAssertNotNil(answer("listen-done", 30))
        app.showHomeTab("Settings")
        wait(el("settings.machines"), 5).tap()
        let row = wait(app.descendants(matching: .any).matching(NSPredicate(format: "identifier BEGINSWITH 'machine.'")).firstMatch,
                       15, "a machine with its route")
        let end = Date().addingTimeInterval(90)
        while !row.label.contains("Relay ·") && Date() < end { RunLoop.current.run(until: Date().addingTimeInterval(1)) }
        shot("p4-relay")
        // The host is a real relay: only the route's kind is printed.
        print("p4 route kind: \(row.label.contains("Relay ·") ? "Relay" : "not the relay")")
        XCTAssertTrue(row.label.contains("Relay ·"), "the route shown is not the relay")
        // The hub's line names the relay's host, not its raw address with the hub's relay id.
        let hubRoute = el("hub.0.route")
        if hubRoute.exists {
            XCTAssertTrue(hubRoute.label.hasPrefix("Relay ·") && !hubRoute.label.contains("#"), "the hub's route is shown raw")
        }
    }
}
