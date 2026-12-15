import XCTest

// The device's own Tailscale node (docs/02-gateway/02.09), against a test control server and a test hub
// on the local test network. Opt-in; skipped unless both are given:
//   YAHUI_TAILNET_CONTROL  the test control server's URL
//   YAHUI_TAILNET_PAIRING  a pairing text of the test hub (or the path of a file that holds one) that names
//                          only the test network's MagicDNS name of the hub (machine-a.example.ts.net:7443).
//                          Never a 100.64.x.y address: on a Mac that runs Tailscale itself, the Simulator
//                          dials such an address into that real tailnet. The tests fail at once when the
//                          text names an address that is not a .ts.net name.
//   YAHUI_TAILNET_LOGIN=1  test 2 too: the sign-in through the system's web authentication session
// 1. A fresh install, the pairing screen's Tailscale row: device name and control server typed, Use
//    Tailscale on, running under the typed name; back on the pairing screen, paired through the node;
//    Settings › Machines names the hub's route as Yahui's own node.
// 2. Sign In: the system's prompt allowed, the control server's page in the session; the app ends the
//    session once the node leaves needs_login; running. Off and on again: running with no new sign-in (the
//    identity is kept).
// Each test starts from a reset app (no pairing, no settings); the node's own state is kept.

final class TailnetTests: XCTestCase {
    let env = ProcessInfo.processInfo.environment
    var app: XCUIApplication!
    /// The checked pairing text.
    var pairing = ""

    struct BadPairingText: Error, CustomStringConvertible {
        let description: String
    }

    override func setUpWithError() throws {
        try XCTSkipIf(UIDevice.current.userInterfaceIdiom == .pad, "iPhone only")
        try XCTSkipIf(env["YAHUI_TAILNET_CONTROL"] == nil || env["YAHUI_TAILNET_PAIRING"] == nil,
                      "needs a test control server and a test hub (YAHUI_TAILNET_CONTROL, YAHUI_TAILNET_PAIRING)")
        continueAfterFailure = false
        pairing = try pairingText()
        app = XCUIApplication()
    }

    func el(_ id: String) -> XCUIElement { app.descendants(matching: .any).matching(identifier: id).firstMatch }

    @discardableResult
    func wait(_ e: XCUIElement, _ t: TimeInterval, _ what: String) -> XCUIElement {
        XCTAssertTrue(e.waitForExistence(timeout: t), "missing \(what)")
        return e
    }

    func until(_ t: TimeInterval, _ f: () -> Bool) -> Bool {
        let end = Date().addingTimeInterval(t)
        while !f() && Date() < end { RunLoop.current.run(until: Date().addingTimeInterval(0.25)) }
        return f()
    }

    func shot(_ name: String) {
        guard let dir = env["YAHUI_SHOTS"] else { return }
        try? XCUIScreen.main.screenshot().pngRepresentation.write(to: URL(fileURLWithPath: dir).appendingPathComponent(name + ".png"))
    }

    /// What the page says is wrong (the node's words), for failure messages.
    func problem() -> String { el("tailnet.problem").exists ? el("tailnet.problem").label : "no problem shown" }

    // MARK: Settings › Tailscale

    var toggle: XCUIElement { el("tailnet.toggle") }
    var isOn: Bool { (toggle.value as? String) == "1" }
    var running: Bool { el("tailnet.address").exists }
    /// Settings › Tailscale takes taps: no sheet over it.
    var pageUncovered: Bool { toggle.exists && toggle.isHittable }

    /// A reset app shows Home with its tab bar while not paired (the pairing tests start there too);
    /// Settings is one of its tabs.
    func openTailscale() {
        app.launchArguments = ["-YahuiReset"]
        app.launch()
        wait(el("home.pair"), 15, "Home, not paired")
        app.showHomeTab("Settings")
        wait(el("settings.machines"), 10, "Settings")
        wait(el("settings.tailnet"), 5, "Settings › Tailscale (the node is in this build)").tap()
        wait(toggle, 5, "Use Tailscale")
    }

    /// The same page from a reset app's pairing screen (Home's Pair, then its Tailscale row): the way in for
    /// a device that reaches its Macs only through the tailnet.
    func openTailscaleFromPairing() {
        app.launchArguments = ["-YahuiReset"]
        app.launch()
        wait(el("home.pair"), 15, "Home, not paired").tap()
        wait(el("pairing.tailnet"), 10, "the pairing screen's Tailscale row (the node is in this build)").tap()
        wait(toggle, 5, "Use Tailscale")
    }

    func setUse(_ on: Bool) {
        if isOn != on {
            if toggle.switches.firstMatch.exists { toggle.switches.firstMatch.tap() } else { toggle.tap() }
        }
        XCTAssertTrue(until(5) { self.isOn == on }, "Use Tailscale \(on ? "on" : "off")")
    }

    func typeControlServer() {
        let field = wait(el("tailnet.controlServer"), 5, "the control server field")
        XCTAssertTrue(field.isEnabled, "the control server is editable while off")
        field.tap()
        if let v = field.value as? String, !v.isEmpty, v != field.placeholderValue {
            field.typeText(String(repeating: XCUIKeyboardKey.delete.rawValue, count: v.count))
        }
        field.typeText(env["YAHUI_TAILNET_CONTROL"]! + "\n")
    }

    /// Types a name for the node; once it is kept the field shows it as a DNS label, `kept`.
    func typeDeviceName(_ typed: String, kept: String) {
        let field = wait(el("tailnet.deviceName"), 5, "the device name field")
        XCTAssertTrue(field.isEnabled, "the device name is editable while off")
        field.tap()
        if let v = field.value as? String, !v.isEmpty, v != field.placeholderValue {
            field.typeText(String(repeating: XCUIKeyboardKey.delete.rawValue, count: v.count))
        }
        field.typeText(typed + "\n")
        XCTAssertTrue(until(5) { (field.value as? String) == kept },
                      "the device name kept as \(kept): \((field.value as? String) ?? "")")
    }

    /// Sign In…: the system asks first whether Yahui may use the control server's site to sign in (its
    /// prompt, outside the app: Continue), then the sign-in page opens in the session over the page. The test
    /// control server completes the sign-in once the page is loaded, so leaving needs_login proves the
    /// session opened it; the app then ends the session. Told by the page, not by the session's own
    /// controls: the state line is back (needs_login has none) and nothing covers the page.
    func signIn() {
        el("tailnet.signIn").tap()
        let allow = XCUIApplication(bundleIdentifier: "com.apple.springboard").buttons["Continue"]
        XCTAssertTrue(allow.waitForExistence(timeout: 15), "the system's prompt to sign in with the control server's site")
        allow.tap()
        var covered = false
        let done = until(120) {
            if !covered, !self.pageUncovered {
                covered = true
                self.shot("t-sign-in")
            }
            return self.pageUncovered && self.el("tailnet.state").exists && !self.el("tailnet.signIn").exists
        }
        XCTAssertTrue(done, "the node left needs_login and the session ended: \(problem())")
    }

    /// Waits for `running` (the node's address shown), signing in when the node asks.
    func waitRunning(_ t: TimeInterval = 120) {
        let end = Date().addingTimeInterval(t)
        while !running && Date() < end {
            if el("tailnet.signIn").exists { signIn() }
            RunLoop.current.run(until: Date().addingTimeInterval(0.5))
        }
        XCTAssertTrue(running, "running (the node's address shown): \(problem())")
    }

    // MARK: Pairing

    /// The pairing text, checked: it names only MagicDNS names of the test network. A tailnet IP address
    /// is also dialled through the system, and on a Mac that runs Tailscale that reaches a real tailnet.
    func pairingText() throws -> String {
        let v = env["YAHUI_TAILNET_PAIRING"]!.trimmingCharacters(in: .whitespacesAndNewlines)
        let text = v.hasPrefix("yahui-pair:") ? v
            : try String(contentsOfFile: v, encoding: .utf8).trimmingCharacters(in: .whitespacesAndNewlines)
        let addresses = try pairingAddresses(text)
        let plain = addresses.filter { Self.host($0).hasPrefix("100.") }
        if !plain.isEmpty {
            throw BadPairingText(description: "YAHUI_TAILNET_PAIRING names \(plain.joined(separator: ", ")): give only the test "
                + "network's MagicDNS name (machine-a.example.ts.net:7443). A 100.x address is dialled through this Mac's own "
                + "Tailscale too, into a real tailnet.")
        }
        let other = addresses.filter { !Self.host($0).lowercased().hasSuffix(".ts.net") }
        if addresses.isEmpty || !other.isEmpty {
            throw BadPairingText(description: "YAHUI_TAILNET_PAIRING must name only the test network's MagicDNS names "
                + "(machine-a.example.ts.net:7443); it names \(addresses.joined(separator: ", ")).")
        }
        return text
    }

    /// The addresses a pairing text names (`yahui-pair:1:` and base64url JSON, `a`).
    func pairingAddresses(_ text: String) throws -> [String] {
        let prefix = "yahui-pair:1:"
        let t = text.filter { !$0.isWhitespace }
        guard t.hasPrefix(prefix) else { throw BadPairingText(description: "YAHUI_TAILNET_PAIRING is not a pairing text") }
        var b64 = String(t.dropFirst(prefix.count)).replacingOccurrences(of: "-", with: "+").replacingOccurrences(of: "_", with: "/")
        while b64.count % 4 != 0 { b64 += "=" }
        guard let data = Data(base64Encoded: b64),
              let o = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any] else {
            throw BadPairingText(description: "YAHUI_TAILNET_PAIRING is not a pairing text")
        }
        return o["a"] as? [String] ?? []
    }

    /// The host of `host:port`, `[v6]:port` or a bare address.
    static func host(_ address: String) -> String {
        if address.hasPrefix("["), let end = address.firstIndex(of: "]") {
            return String(address[address.index(after: address.startIndex)..<end])
        }
        if address.filter({ $0 == ":" }).count == 1, let colon = address.firstIndex(of: ":") {
            return String(address[..<colon])
        }
        return address
    }

    /// On the pairing screen: the text pasted and paired through the node, then the screen closed.
    func pair(_ text: String) {
        let field = wait(el("pair.field"), 10, "the pairing screen")
        UIPasteboard.general.string = text
        if el("pair.paste").exists { el("pair.paste").tap() }
        if !until(3, { (field.value as? String ?? "").hasPrefix("yahui-pair:") }) {
            field.tap()
            field.typeText(text)
        }
        if app.keyboards.count > 0, app.toolbars.buttons["Done"].exists { app.toolbars.buttons["Done"].tap() }
        wait(el("pair.found"), 20, "what the code names")
        el("pair.submit").tap()
        wait(el("pairing.done"), 60, "paired through the node")
        el("pairing.close").tap()
    }

    // 1. From the pairing screen: on, running, paired through the node; the hub's route names Yahui's node.
    func test1PairThroughTheNode() throws {
        let text = pairing
        openTailscaleFromPairing()
        typeDeviceName("Test Phone 2", kept: "test-phone-2")
        typeControlServer()
        setUse(true)
        XCTAssertFalse(el("tailnet.controlServer").isEnabled, "the control server is fixed while on")
        XCTAssertFalse(el("tailnet.deviceName").isEnabled, "the device name is fixed while on")
        waitRunning()
        shot("t1-running")
        let node = el("tailnet.name")
        print("t1 node: \(node.label) \(el("tailnet.address").label)")
        // The test control server names a node when it first registers: on a fresh test network, the
        // name typed.
        XCTAssertTrue("\(node.label) \((node.value as? String) ?? "")".contains("test-phone-2"),
                      "the node runs under the typed name: \(node.label)")
        // The page's own back button (the Home screen's bar is under the pairing sheet).
        app.navigationBars["Tailscale"].buttons.element(boundBy: 0).tap()
        wait(el("pairing.tailnet"), 5, "back on the pairing screen")
        pair(text)
        app.showHomeTab("Settings")
        wait(el("settings.machines"), 5, "Settings › Machines").tap()
        let route = wait(el("hub.0.route"), 30, "the hub's route line")
        XCTAssertTrue(until(60) { route.label.contains("Tailscale (Yahui)") }, "the route names Yahui's own node: \(route.label)")
        shot("t1-hub-route")
    }

    // 2. Sign In through the system's web authentication session; off and on again needs no new sign-in.
    func test2SignInThroughTheBrowser() throws {
        try XCTSkipUnless(env["YAHUI_TAILNET_LOGIN"] == "1", "the test control server's sign-in page (YAHUI_TAILNET_LOGIN=1)")
        openTailscale()
        typeControlServer()
        setUse(true)
        XCTAssertTrue(until(60) { self.running || self.el("tailnet.signIn").exists || self.el("tailnet.signOut").exists },
                      "the node answered: \(problem())")
        // Signed in by an earlier run: out first, so that the session is needed.
        if el("tailnet.signOut").exists { el("tailnet.signOut").tap() }
        wait(el("tailnet.signIn"), 60, "Sign In… (needs_login)")
        signIn()
        XCTAssertTrue(until(60) { self.running }, "running after the sign-in: \(problem())")
        XCTAssertTrue(toggle.isHittable, "the page is back, the session gone")
        shot("t2-running")
        setUse(false)
        XCTAssertTrue(el("tailnet.controlServer").isEnabled, "the control server is editable again while off")
        setUse(true)
        XCTAssertTrue(until(60) { self.running || self.el("tailnet.signIn").exists }, "the node answered: \(problem())")
        XCTAssertTrue(running && !el("tailnet.signIn").exists, "running again with no new sign-in")
        shot("t2-again")
    }
}
