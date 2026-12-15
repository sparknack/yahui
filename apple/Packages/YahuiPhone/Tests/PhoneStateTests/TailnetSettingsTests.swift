import AppState
import Foundation
import Testing
@testable import PhoneState

/// The node as Settings › Tailscale sees it: every call is logged, and the test moves its status on.
final class FakeTailnetNode: TailnetNode, @unchecked Sendable {
    let available: Bool
    private let lock = NSLock()
    private var current = TailnetInfo()
    private var waiting: [Int: CheckedContinuation<TailnetInfo, Never>] = [:]
    private var nextWaiter = 0
    private var nextCalls = 0
    private var events: [String] = []
    private var failures: [String: String] = [:]
    private var holding = false
    private var held: CheckedContinuation<Void, Never>?

    init(available: Bool = true) { self.available = available }

    var log: [String] { lock.withLock { events } }
    func record(_ event: String) { lock.withLock { events.append(event) } }
    /// `call` ("start", "login", "logout") throws `message` from now on; nil: it succeeds again.
    func failing(_ call: String, _ message: String?) { lock.withLock { failures[call] = message } }

    /// How often `nextStatus` was called, and how many calls wait now (one per status loop).
    var statusCalls: Int { lock.withLock { nextCalls } }
    var waiters: Int { lock.withLock { waiting.count } }

    /// The next start waits until `releaseStart` (a start still under way).
    func holdStarts() { lock.withLock { holding = true } }
    var startHeld: Bool { lock.withLock { held != nil } }
    func releaseStart() {
        let c = lock.withLock { () -> CheckedContinuation<Void, Never>? in
            holding = false
            defer { held = nil }
            return held
        }
        c?.resume()
    }

    /// Changes the status and hands it to whoever waits for the next one.
    func publish(_ change: (inout TailnetInfo) -> Void) {
        let (status, ready) = lock.withLock { () -> (TailnetInfo, [CheckedContinuation<TailnetInfo, Never>]) in
            change(&current)
            current.seq += 1
            let ready = Array(waiting.values)
            waiting = [:]
            return (current, ready)
        }
        for c in ready { c.resume(returning: status) }
    }

    func asksForLogin(page: String = "") { publish { $0.state = .needsLogin; $0.authURL = page } }

    func joins() {
        publish {
            $0.state = .running
            $0.authURL = ""
            $0.tailnet = "example.ts.net"
            $0.name = "yahui-test-phone.example.ts.net"
            $0.addresses = ["fd7a:115c:a1e0::7", "100.64.0.7"]
        }
    }

    private func check(_ call: String) throws {
        if let m = lock.withLock({ failures[call] }) { throw TailnetFailure(message: m) }
    }

    func start(directory: String, hostname: String, controlURL: String) async throws {
        record("start \(directory) \(hostname) \(controlURL.isEmpty ? "-" : controlURL)")
        if lock.withLock({ holding }) {
            await withCheckedContinuation { (c: CheckedContinuation<Void, Never>) in
                let go = lock.withLock { () -> Bool in
                    guard holding else { return true }
                    held = c
                    return false
                }
                if go { c.resume() }
            }
        }
        try check("start")
        publish { $0.state = .starting; $0.error = "" }
    }

    func stop() {
        record("stop")
        publish { $0.state = .off; $0.authURL = "" }
    }

    func status() -> TailnetInfo { lock.withLock { current } }

    /// Waits for a change; a cancelled caller gets the current status at once.
    func nextStatus(seen: Int64) async -> TailnetInfo {
        let id = lock.withLock { () -> Int in
            nextCalls += 1
            nextWaiter += 1
            return nextWaiter
        }
        return await withTaskCancellationHandler {
            await withCheckedContinuation { (c: CheckedContinuation<TailnetInfo, Never>) in
                let now: TailnetInfo? = lock.withLock {
                    if current.seq != seen || Task.isCancelled { return current }
                    waiting[id] = c
                    return nil
                }
                if let now { c.resume(returning: now) }
            }
        } onCancel: {
            let (c, now) = lock.withLock { (waiting.removeValue(forKey: id), current) }
            c?.resume(returning: now)
        }
    }

    func login() async throws {
        record("login")
        try check("login")
        publish { $0.authURL = "https://login.example.com/a/2" }
    }

    func logout() async throws {
        record("logout")
        try check("logout")
        publish { $0 = TailnetInfo(seq: $0.seq, state: .needsLogin) }
    }

    func wake() { record("wake") }
}

private struct NoSpace: LocalizedError {
    var errorDescription: String? { "No space left on device" }
}

@MainActor
private func until(_ what: String, _ f: () -> Bool) async {
    for _ in 0..<400 {
        if f() { return }
        try? await Task.sleep(for: .milliseconds(5))
    }
    Issue.record("timed out waiting for \(what)")
}

/// Lets queued work run: a status loop that should not be there would call the node meanwhile.
@MainActor
private func settle() async {
    try? await Task.sleep(for: .milliseconds(50))
}

@MainActor @Suite struct TailnetSettingsTests {
    /// Settings over `node`; each check of the hubs (`onRunningChanged`) is logged as "recheck".
    func settings(_ node: FakeTailnetNode, storage: PreferenceStorage = MemoryStorage(),
                  defaultName: @escaping () -> String = { "yahui-test-phone" },
                  prepare: @escaping (String) throws -> String = { "/Users/example/support/" + $0 }) -> TailnetSettings {
        let s = TailnetSettings(node: node, storage: storage, defaultName: defaultName, prepare: prepare)
        s.onRunningChanged = { node.record("recheck") }
        return s
    }

    /// On: the node starts in its directory with its name. Sign In opens a session on the page the node
    /// gave; it ends when the state leaves `needs_login`; reaching `running` checks the hubs again.
    @Test func turnOnSignInAndRun() async {
        let node = FakeTailnetNode()
        let storage = MemoryStorage()
        let s = settings(node, storage: storage)
        #expect(s.offered && !s.enabled && s.nodeState == .off)
        await s.setEnabled(true)
        #expect(storage.load(Bool.self, forKey: TailnetSettings.enabledKey) == true)
        #expect(node.log == ["start /Users/example/support/tailnet/default yahui-test-phone -"])
        await until("starting") { s.status.state == .starting }
        node.asksForLogin(page: "https://login.example.com/a/1")
        await until("needs_login") { s.status.state == .needsLogin }
        // No session until Sign In.
        #expect(s.signInSession == nil)
        await s.signIn()
        #expect(s.signInSession?.page == URL(string: "https://login.example.com/a/1"))
        #expect(!node.log.contains("login"))
        node.joins()
        await until("running") { s.status.state == .running }
        #expect(s.signInSession == nil)
        #expect(node.log.filter { $0 == "recheck" }.count == 1)
        #expect(s.status.tailnet == "example.ts.net" && s.status.shortName == "yahui-test-phone")
        #expect(s.status.address == "100.64.0.7")
        #expect(s.nodeState == .running && s.problem == nil)
    }

    /// Sign In with no page yet asks the node for one and opens it when it comes. Cancelled, a new page is
    /// not opened until Sign In again; waiting for approval ends the session.
    @Test func signInAsksTheNodeForAPage() async {
        let node = FakeTailnetNode()
        let s = settings(node)
        await s.setEnabled(true)
        node.asksForLogin()
        await until("needs_login") { s.status.state == .needsLogin }
        await s.signIn()
        #expect(node.log.contains("login"))
        await until("the page") { s.signInSession != nil }
        #expect(s.signInSession?.page == URL(string: "https://login.example.com/a/2"))
        s.sessionEnded(s.signInSession!.id)
        #expect(s.signInSession == nil)
        node.publish { $0.authURL = "https://login.example.com/a/3" }
        await until("the new page in the status") { s.status.authURL.hasSuffix("/a/3") }
        #expect(s.signInSession == nil)
        await s.signIn()
        #expect(s.signInSession?.page == URL(string: "https://login.example.com/a/3"))
        node.publish { $0.state = .needsApproval; $0.authURL = "" }
        await until("needs_approval") { s.status.state == .needsApproval }
        #expect(s.signInSession == nil)
        #expect(s.nodeState == .needsApproval)
        // Sign In is only for `needs_login`.
        await s.signIn()
        #expect(node.log.filter { $0 == "login" }.count == 1)
    }

    /// Only a web page opens in the session; for anything else the node is asked for a page.
    @Test func onlyAWebPageIsShown() async {
        let node = FakeTailnetNode()
        let s = settings(node)
        await s.setEnabled(true)
        node.asksForLogin(page: "file:///Users/example/page")
        await until("needs_login") { s.status.state == .needsLogin }
        await s.signIn()
        #expect(node.log.contains("login"))
        await until("the web page") { s.signInSession != nil }
        #expect(s.signInSession?.page == URL(string: "https://login.example.com/a/2"))
    }

    // MARK: - The sign-in session

    /// Settings over a node waiting for a sign-in on `page`.
    func waitingForSignIn(_ node: FakeTailnetNode, page: String = "https://login.example.com/a/1") async -> TailnetSettings {
        let s = settings(node)
        await s.setEnabled(true)
        node.asksForLogin(page: page)
        await until("needs_login") { s.status.state == .needsLogin }
        return s
    }

    /// Cancel (in the page, or in the system's prompt before it) ends the session: a page the node gives
    /// meanwhile opens nothing, and Sign In opens a new session, told apart from the one cancelled.
    @Test func cancelEndsTheSessionUntilSignIn() async {
        let node = FakeTailnetNode()
        let s = await waitingForSignIn(node)
        await s.signIn()
        let first = s.signInSession
        #expect(first?.page == URL(string: "https://login.example.com/a/1"))
        s.sessionEnded(first!.id)
        #expect(s.signInSession == nil)
        node.publish { $0.authURL = "https://login.example.com/a/3" }
        await until("the new page in the status") { s.status.authURL.hasSuffix("/a/3") }
        await settle()
        #expect(s.signInSession == nil)
        await s.signIn()
        #expect(s.signInSession?.page == URL(string: "https://login.example.com/a/3"))
        #expect(s.signInSession?.id != first?.id)
        #expect(!node.log.contains("login"))
    }

    /// Sign In while a session is taken for open (the system took it away without ending it) opens a new
    /// one on the same page, without asking the node again.
    @Test func signInReplacesTheSessionOpen() async {
        let node = FakeTailnetNode()
        let s = await waitingForSignIn(node)
        await s.signIn()
        let first = s.signInSession
        await s.signIn()
        #expect(s.signInSession != nil && s.signInSession?.id != first?.id)
        #expect(s.signInSession?.page == first?.page)
        #expect(!node.log.contains("login"))
    }

    /// The end of a session already replaced, or already ended by the app, changes nothing: the session open
    /// now stays, until its own end.
    @Test func aLateEndLeavesTheSessionOpen() async {
        let node = FakeTailnetNode()
        let s = await waitingForSignIn(node)
        await s.signIn()
        let first = s.signInSession!.id
        await s.signIn()
        let second = s.signInSession!.id
        s.sessionEnded(first)
        #expect(s.signInSession?.id == second)
        s.sessionEnded(second)
        #expect(s.signInSession == nil)
        // Ended by the app (the node signed in), then the session's own end arrives.
        await s.signIn()
        let third = s.signInSession!.id
        node.publish { $0.state = .needsApproval; $0.authURL = "" }
        await until("needs_approval") { s.status.state == .needsApproval }
        #expect(s.signInSession == nil)
        s.sessionEnded(third)
        node.asksForLogin(page: "https://login.example.com/a/4")
        await until("needs_login again") { s.status.state == .needsLogin }
        await s.signIn()
        let fourth = s.signInSession
        s.sessionEnded(third)
        #expect(s.signInSession == fourth && fourth?.page == URL(string: "https://login.example.com/a/4"))
    }

    /// The background leaves the session open: away in another app (to confirm the sign-in there) and back,
    /// the node is woken and the same session is still open; the sign-in done there ends it. Sign In after a
    /// session lost meanwhile (the system took it away without telling the app) opens a new one on the same
    /// page, without asking the node again.
    @Test func theBackgroundLeavesTheSessionOpen() async {
        let node = FakeTailnetNode()
        let s = await waitingForSignIn(node)
        await s.signIn()
        let first = s.signInSession
        #expect(first != nil)
        // Back from the background: the app wakes the node, nothing else.
        s.wake { node.record("recheck") }
        #expect(Array(node.log.suffix(2)) == ["wake", "recheck"])
        #expect(s.signInSession == first)
        node.joins()
        await until("running") { s.status.state == .running }
        #expect(s.signInSession == nil)

        let other = FakeTailnetNode()
        let lost = await waitingForSignIn(other)
        await lost.signIn()
        let gone = lost.signInSession
        lost.wake {}
        // The session is gone from the screen; the model still takes it for open.
        #expect(lost.signInSession == gone)
        await lost.signIn()
        #expect(lost.signInSession != nil && lost.signInSession?.id != gone?.id)
        #expect(lost.signInSession?.page == gone?.page)
        #expect(!other.log.contains("login"))
    }

    /// Off stops the node and keeps its identity: on again starts the same directory, with no sign-out.
    /// Sign Out leaves the tailnet; the hubs are checked again on every arrival at and departure from
    /// `running`.
    @Test func offKeepsTheIdentityAndSignOutLeaves() async {
        let node = FakeTailnetNode()
        let storage = MemoryStorage()
        let s = settings(node, storage: storage)
        await s.setEnabled(true)
        node.joins()
        await until("running") { s.status.state == .running }
        await s.setEnabled(false)
        #expect(storage.load(Bool.self, forKey: TailnetSettings.enabledKey) == false)
        await until("off") { s.status.state == .off }
        await s.setEnabled(true)
        let starts = node.log.filter { $0.hasPrefix("start ") }
        #expect(starts.count == 2 && starts.first == starts.last)
        #expect(node.log.contains("stop") && !node.log.contains("logout"))
        node.joins()
        await until("running again") { s.status.state == .running }
        await s.signOut()
        #expect(node.log.contains("logout"))
        await until("needs_login") { s.status.state == .needsLogin }
        // running, off, running, signed out.
        #expect(node.log.filter { $0 == "recheck" }.count == 4)
        // Sign Out only while in (or waiting to be let into) the tailnet.
        await s.signOut()
        #expect(node.log.filter { $0 == "logout" }.count == 1)
    }

    /// The control server changes only while off; another one is another identity, in its own directory.
    @Test func controlServerOnlyWhileOff() async {
        let node = FakeTailnetNode()
        let storage = MemoryStorage()
        let s = settings(node, storage: storage)
        #expect(s.editable)
        s.setControlURL(" https://control.example.com ")
        #expect(storage.load(String.self, forKey: TailnetSettings.controlKey) == " https://control.example.com ")
        await s.setEnabled(true)
        #expect(!s.editable)
        s.setControlURL("https://other.example.com")
        #expect(s.controlURL == " https://control.example.com ")
        let dir = TailnetSettings.directoryName(control: "https://control.example.com")
        #expect(node.log == ["start /Users/example/support/\(dir) yahui-test-phone https://control.example.com"])
        await s.setEnabled(false)
        s.setControlURL("")
        #expect(storage.load(String.self, forKey: TailnetSettings.controlKey) == "")
        await s.setEnabled(true)
        #expect(node.log.last == "start /Users/example/support/tailnet/default yahui-test-phone -")
    }

    @Test func directoryNames() {
        #expect(TailnetSettings.directoryName(control: "") == "tailnet/default")
        #expect(TailnetSettings.directoryName(control: " \n") == "tailnet/default")
        let a = TailnetSettings.directoryName(control: "https://control.example.com")
        #expect(a.hasPrefix("tailnet/custom-") && a.count == "tailnet/custom-".count + 16)
        #expect(TailnetSettings.directoryName(control: " https://control.example.com\n") == a)
        #expect(TailnetSettings.directoryName(control: "http://127.0.0.1:8080") != a)
        #if canImport(CryptoKit)
        // The first 16 hex digits of the URL's SHA-256.
        #expect(a == "tailnet/custom-77a33a33cd60818b")
        #expect(TailnetSettings.directoryName(control: "http://127.0.0.1:8080") == "tailnet/custom-d30a576c03187167")
        #endif
    }

    @Test func hostNames() {
        #expect(TailnetSettings.hostname(deviceName: "Test Phone", pad: false) == "yahui-test-phone")
        // Accents folded, other characters dropped, runs of separators one hyphen.
        #expect(TailnetSettings.hostname(deviceName: "  José’s iPhone 15 ", pad: false) == "yahui-joses-iphone-15")
        #expect(TailnetSettings.hostname(deviceName: "iPad_Pro.2", pad: true) == "yahui-ipad-pro-2")
        #expect(TailnetSettings.hostname(deviceName: "--a -- b--", pad: false) == "yahui-a-b")
        // Nothing left: the kind of device.
        #expect(TailnetSettings.hostname(deviceName: nil, pad: false) == "yahui-iphone")
        #expect(TailnetSettings.hostname(deviceName: "", pad: true) == "yahui-ipad")
        #expect(TailnetSettings.hostname(deviceName: "测试 😀", pad: false) == "yahui-iphone")
        // At most 63 characters, never ending in a hyphen.
        let long = TailnetSettings.hostname(deviceName: String(repeating: "a", count: 80), pad: false)
        #expect(long == "yahui-" + String(repeating: "a", count: 57) && long.count == 63)
        let cut = TailnetSettings.hostname(deviceName: String(repeating: "a", count: 56) + " b", pad: false)
        #expect(cut == "yahui-" + String(repeating: "a", count: 56))
    }

    /// The default name's rule without the prefix: what a typed name is kept as.
    @Test func dnsLabels() {
        #expect(TailnetSettings.dnsLabel("Test Phone 2") == "test-phone-2")
        #expect(TailnetSettings.dnsLabel("  José’s iPhone 15 ") == "joses-iphone-15")
        #expect(TailnetSettings.dnsLabel("iPad_Pro.2") == "ipad-pro-2")
        #expect(TailnetSettings.dnsLabel("--a -- b--") == "a-b")
        #expect(TailnetSettings.dnsLabel("machine-a") == "machine-a")
        // Nothing left.
        #expect(TailnetSettings.dnsLabel("测试 😀").isEmpty)
        #expect(TailnetSettings.dnsLabel(" . _ - ").isEmpty)
        // At most 63 characters, never ending in a hyphen.
        #expect(TailnetSettings.dnsLabel(String(repeating: "a", count: 80)) == String(repeating: "a", count: 63))
        #expect(TailnetSettings.dnsLabel(String(repeating: "a", count: 62) + " b") == String(repeating: "a", count: 62))
        #expect(TailnetSettings.dnsLabel("abc def", limit: 4) == "abc")
    }

    /// A name typed while off is kept as a DNS label, stored, and is the name the node starts with.
    @Test func customNameReachesTheStart() async {
        let node = FakeTailnetNode()
        let storage = MemoryStorage()
        let s = settings(node, storage: storage)
        #expect(s.customName.isEmpty && s.name == "yahui-test-phone")
        s.setCustomName("Test Phone 2")
        #expect(s.customName == "test-phone-2" && s.name == "test-phone-2")
        #expect(storage.load(String.self, forKey: TailnetSettings.nameKey) == "test-phone-2")
        await s.setEnabled(true)
        #expect(node.log == ["start /Users/example/support/tailnet/default test-phone-2 -"])
    }

    /// Nothing valid typed, or the field cleared: no name of the user's, and the default applies.
    @Test func anEmptyNameFallsBackToTheDefault() async {
        let node = FakeTailnetNode()
        let storage = MemoryStorage()
        let s = settings(node, storage: storage)
        s.setCustomName("Phone")
        #expect(s.customName == "phone")
        s.setCustomName("测试 😀")
        #expect(s.customName.isEmpty && s.name == "yahui-test-phone")
        #expect(storage.load(String.self, forKey: TailnetSettings.nameKey) == "")
        s.setCustomName("Phone")
        s.setCustomName("")
        #expect(s.customName.isEmpty)
        #expect(storage.load(String.self, forKey: TailnetSettings.nameKey) == "")
        await s.setEnabled(true)
        #expect(node.log == ["start /Users/example/support/tailnet/default yahui-test-phone -"])
    }

    /// The name changes only while off, like the control server. The node, already registered, starts
    /// with the new name in the same directory (the same identity).
    @Test func nameOnlyWhileOff() async {
        let node = FakeTailnetNode()
        let storage = MemoryStorage()
        let s = settings(node, storage: storage)
        s.setCustomName("first")
        await s.setEnabled(true)
        #expect(!s.editable)
        s.setCustomName("second")
        s.setCustomName("")
        #expect(s.customName == "first")
        #expect(storage.load(String.self, forKey: TailnetSettings.nameKey) == "first")
        await s.setEnabled(false)
        #expect(s.editable)
        s.setCustomName("second")
        await s.setEnabled(true)
        #expect(node.log.filter { $0.hasPrefix("start ") } == [
            "start /Users/example/support/tailnet/default first -",
            "start /Users/example/support/tailnet/default second -",
        ])
    }

    /// The name is kept with the preferences: a new model (the next launch) starts the node with it.
    @Test func theNameOutlivesTheModel() async {
        let storage = MemoryStorage()
        settings(FakeTailnetNode(), storage: storage).setCustomName("Test Phone 2")
        storage.save(true, forKey: TailnetSettings.enabledKey)
        let node = FakeTailnetNode()
        let s = settings(node, storage: storage)
        #expect(s.customName == "test-phone-2")
        await s.launched()
        #expect(node.log == ["start /Users/example/support/tailnet/default test-phone-2 -"])
    }

    /// The name field's placeholder: while off, the default name as it is now; while on, the name the node
    /// was started with, also when the default changes meanwhile (the device renamed).
    @Test func placeholderIsTheNameInUse() async {
        var device = "yahui-test-phone"
        let node = FakeTailnetNode()
        let s = settings(node, defaultName: { device })
        #expect(s.namePlaceholder == "yahui-test-phone")
        device = "yahui-other-phone"
        #expect(s.namePlaceholder == "yahui-other-phone")
        await s.setEnabled(true)
        device = "yahui-third-phone"
        #expect(s.namePlaceholder == "yahui-other-phone")
        await s.setEnabled(false)
        #expect(s.namePlaceholder == "yahui-third-phone")
        s.setCustomName("Test Phone 2")
        await s.setEnabled(true)
        #expect(s.namePlaceholder == "test-phone-2")
    }

    /// A start that fails, a state directory that cannot be made, a sign-in that fails and the node's
    /// own last failure are shown in their words; turning off clears a failed action.
    @Test func failuresInTheNodesWords() async {
        let node = FakeTailnetNode()
        node.failing("start", "control server unreachable")
        let s = settings(node)
        await s.setEnabled(true)
        #expect(s.problem == "control server unreachable")
        await s.setEnabled(false)
        #expect(s.problem == nil)
        node.failing("start", nil)
        await s.setEnabled(true)
        #expect(s.problem == nil)
        node.publish { $0.state = .needsLogin; $0.error = "login failed: denied" }
        await until("the node's failure") { s.problem == "login failed: denied" }
        node.failing("login", "no sign-in page")
        await s.signIn()
        // A failed action before the node's own failure.
        #expect(s.problem == "no sign-in page")
        #expect(s.signInSession == nil)

        let other = FakeTailnetNode()
        let full = settings(other, prepare: { _ in throw NoSpace() })
        await full.setEnabled(true)
        #expect(full.problem == "No space left on device")
        #expect(other.log.isEmpty)
    }

    /// At launch the node starts when the setting is on, once, and its status is followed; when off it is
    /// neither started nor followed.
    @Test func launchStartsWhenOn() async {
        let storage = MemoryStorage()
        storage.save(true, forKey: TailnetSettings.enabledKey)
        storage.save("https://control.example.com", forKey: TailnetSettings.controlKey)
        let node = FakeTailnetNode()
        let s = settings(node, storage: storage)
        #expect(s.enabled && s.controlURL == "https://control.example.com" && !s.editable)
        await s.launched()
        await s.launched()
        #expect(node.log.filter { $0.hasPrefix("start ") }.count == 1)
        await until("starting") { s.status.state == .starting && node.waiters == 1 }

        let quiet = FakeTailnetNode()
        let off = settings(quiet)
        await off.launched()
        await settle()
        #expect(quiet.log.isEmpty && quiet.statusCalls == 0)
    }

    /// The status is followed only while the setting is on: no call to the node's `nextStatus` while off,
    /// the loop ends once it has taken `off`, and on again shows the node's state at once.
    @Test func followedOnlyWhileOn() async {
        let node = FakeTailnetNode()
        let s = settings(node)
        await s.launched()
        await settle()
        #expect(node.statusCalls == 0)
        await s.setEnabled(true)
        await until("starting") { s.status.state == .starting }
        node.joins()
        await until("running") { s.status.state == .running }
        await s.setEnabled(false)
        await until("off taken, the loop ended") { s.status.state == .off && node.waiters == 0 }
        let calls = node.statusCalls
        // A change while off is not followed.
        node.publish { $0.error = "stopped" }
        await settle()
        #expect(node.statusCalls == calls && node.waiters == 0 && s.status.error.isEmpty)
        // On again: the node's state at once, and one loop.
        await s.setEnabled(true)
        await until("starting again") { s.status.state == .starting }
        await until("one loop") { node.waiters == 1 }
        await settle()
        #expect(node.waiters == 1)
    }

    /// Off then on quickly, twice (before the loop took `off`, and after): never two loops at once, and
    /// the page shows the node's state right after on.
    @Test func oneLoopAtATime() async {
        let node = FakeTailnetNode()
        let s = settings(node)
        await s.setEnabled(true)
        await until("starting") { s.status.state == .starting && node.waiters == 1 }
        // Off and on before the loop has taken `off`: the loop goes on.
        await s.setEnabled(false)
        await s.setEnabled(true)
        await until("starting again") { s.status.state == .starting && node.waiters == 1 }
        await settle()
        #expect(node.waiters == 1)
        // Off, taken (the loop ends), then on: a new loop, the only one.
        await s.setEnabled(false)
        await until("off taken") { s.status.state == .off && node.waiters == 0 }
        await s.setEnabled(true)
        await until("starting, a third time") { s.status.state == .starting && node.waiters == 1 }
        await settle()
        #expect(node.waiters == 1)
        #expect(node.log.filter { $0.hasPrefix("start ") }.count == 3)
    }

    /// Off while the start is still under way: the node ends stopped (the stop came before the start took
    /// effect, so it is stopped again), the page shows `off` and the loop ends.
    @Test func offDuringTheStartLeavesItStopped() async {
        let node = FakeTailnetNode()
        node.holdStarts()
        let s = settings(node)
        let on = Task { await s.setEnabled(true) }
        await until("the start under way") { node.startHeld }
        await s.setEnabled(false)
        node.releaseStart()
        await on.value
        #expect(!s.enabled)
        #expect(node.status().state == .off)
        #expect(node.log.count == 3 && node.log.first?.hasPrefix("start ") == true && Array(node.log.suffix(2)) == ["stop", "stop"])
        await until("off shown, the loop ended") { s.status.state == .off && node.waiters == 0 }
        #expect(s.problem == nil)
    }

    /// The loop does not outlive the model: dropped, its wait ends at once and nothing waits on the node.
    @Test func theLoopEndsWithTheModel() async {
        let node = FakeTailnetNode()
        var s: TailnetSettings? = settings(node)
        await s?.setEnabled(true)
        await until("following") { s?.status.state == .starting && node.waiters == 1 }
        s = nil
        await until("the loop ended") { node.waiters == 0 }
        let calls = node.statusCalls
        node.joins()
        await settle()
        #expect(node.statusCalls == calls && node.waiters == 0)
    }

    /// Back from the background or on a path change: the node (when on) is woken before the hubs are
    /// checked; off, only the hubs are checked.
    @Test func wakeBeforeTheCheck() async {
        let node = FakeTailnetNode()
        let s = settings(node)
        s.wake { node.record("recheck") }
        #expect(node.log == ["recheck"])
        await s.setEnabled(true)
        s.wake { node.record("recheck") }
        #expect(Array(node.log.suffix(2)) == ["wake", "recheck"])
    }

    /// The node's state in a word or two, the same on the page and in the pairing screen's Tailscale row.
    @Test func stateWords() async {
        let node = FakeTailnetNode()
        let s = settings(node)
        #expect(s.stateWords == "Off")
        await s.setEnabled(true)
        await until("starting") { s.status.state == .starting }
        #expect(s.stateWords == "Starting")
        node.asksForLogin()
        await until("needs_login") { s.status.state == .needsLogin }
        #expect(s.stateWords == "Sign In")
        node.publish { $0.state = .needsApproval }
        await until("needs_approval") { s.status.state == .needsApproval }
        #expect(s.stateWords == "Waiting for approval")
        node.joins()
        await until("running") { s.status.state == .running }
        #expect(s.stateWords == "example.ts.net")
        await s.setEnabled(false)
        await until("off") { s.status.state == .off }
        #expect(s.stateWords == "Off")
    }

    /// A build without the node offers no page: nothing starts, waking only checks the hubs, and it is
    /// never idle (pairing does not say to turn it on).
    @Test func notInThisBuild() async {
        let node = FakeTailnetNode(available: false)
        let storage = MemoryStorage()
        storage.save(true, forKey: TailnetSettings.enabledKey)
        let s = settings(node, storage: storage)
        #expect(!s.offered && s.nodeState == nil)
        await s.launched()
        await s.setEnabled(false)
        await s.setEnabled(true)
        s.wake { node.record("recheck") }
        #expect(node.log == ["recheck"])
    }
}

@MainActor @Suite struct TailnetPairingRemedyTests {
    func code(_ addresses: [String]) -> String {
        let a = addresses.map { "\"\($0)\"" }.joined(separator: ",")
        let json = #"{"g":"gw_1","n":"Test Mac","f":"\#(String(repeating: "ab", count: 32))","a":[\#(a)],"c":"C","e":1900000000}"#
        return "yahui-pair:1:" + Data(json.utf8).base64EncodedString().replacingOccurrences(of: "=", with: "")
            .replacingOccurrences(of: "+", with: "-").replacingOccurrences(of: "/", with: "_")
    }

    /// A code that reached no address and has a tailnet address, while the node is in this build and off
    /// or waiting for a sign-in: turn on Tailscale in Settings and sign in. While it starts, waits for
    /// approval or runs, and without a node, the usual words.
    @Test func unreachableWithATailnetAddress() async {
        let pairer = FakePairer()
        pairer.result = .failure(.unreachable("timed out"))
        var state: TailnetInfo.State? = .off
        let f = PhonePairingFlow(pairer: pairer, deviceName: "Test Phone", kind: "iPhone",
                                 now: { Date(timeIntervalSince1970: 1_899_999_900) }, tailnetState: { state }, save: { _ in })
        let failure = PhonePairingFailure.unreachable("timed out")
        // 100.64.0.7 among its addresses.
        await f.submit(fixture)
        #expect(f.phase == .failed(failure))
        #expect(f.remedy(failure) == "Turn on Tailscale in Yahui's Settings and sign in, then try again.")
        state = .needsLogin
        #expect(f.remedy(failure) == PL10n.t("pairing.remedy.tailnet"))
        for other: TailnetInfo.State? in [.starting, .needsApproval, .running, nil] {
            state = other
            #expect(f.remedy(failure) == PL10n.t("pairing.remedy.unreachable"), "node \(String(describing: other))")
        }
        state = .off
        await f.submit(code(["test-mac.example.ts.net:7443"]))
        #expect(f.remedy(failure) == PL10n.t("pairing.remedy.tailnet"))
        await f.submit(code(["[fd7a:115c:a1e0::7]:7443"]))
        #expect(f.remedy(failure) == PL10n.t("pairing.remedy.tailnet"))
        // No tailnet address: the usual words.
        await f.submit(code(["192.0.2.10:7443", "test-mac.local:7443"]))
        #expect(f.remedy(failure) == PL10n.t("pairing.remedy.unreachable"))
        // Another failure keeps its own.
        #expect(f.remedy(.wrongMac) == PhonePairingFailure.wrongMac.remedy)
    }

    /// Set Up Tailscale (the page) is offered exactly when the failure says to turn on Tailscale and sign in.
    @Test func theButtonGoesWithTheRemedy() async {
        let pairer = FakePairer()
        pairer.result = .failure(.unreachable("timed out"))
        var state: TailnetInfo.State? = .off
        let f = PhonePairingFlow(pairer: pairer, deviceName: "Test Phone", kind: "iPhone",
                                 now: { Date(timeIntervalSince1970: 1_899_999_900) }, tailnetState: { state }, save: { _ in })
        var offered = 0
        for c in [fixture, code(["test-mac.example.ts.net:7443"]), code(["192.0.2.10:7443", "test-mac.local:7443"])] {
            state = .off
            await f.submit(c)
            for s: TailnetInfo.State? in [.off, .starting, .needsLogin, .needsApproval, .running, nil] {
                state = s
                for failure: PhonePairingFailure in [.unreachable("timed out"), .wrongMac, .expired, .other("x")] {
                    let says = f.remedy(failure) == PL10n.t("pairing.remedy.tailnet")
                    #expect(f.offersTailnet(failure) == says, "\(failure), node \(String(describing: s))")
                    if says { offered += 1 }
                }
            }
        }
        // Unreachable, off or waiting for a sign-in, for the two codes with a tailnet address.
        #expect(offered == 4)
    }

    /// The failure offers the page; there the node is turned on and runs; back on the failure, Try Again
    /// dials the same code (no new scan), now with the usual words and no button. A code whose time ran out
    /// meanwhile is refused, not dialled.
    @Test func theCodeIsKeptAcrossTheVisit() async {
        let node = FakeTailnetNode()
        let s = tailnet(node)
        let pairer = FakePairer()
        pairer.result = .failure(.unreachable("timed out"))
        var now = Date(timeIntervalSince1970: 1_899_999_900)
        let f = PhonePairingFlow(pairer: pairer, deviceName: "Test Phone", kind: "iPhone", now: { now },
                                 tailnetState: { s.nodeState }, save: { _ in })
        let failure = PhonePairingFailure.unreachable("timed out")
        await f.submit(fixture)
        #expect(f.phase == .failed(failure) && f.offersTailnet(failure) && f.canRetry)
        await s.setEnabled(true)
        node.joins()
        await until("running") { s.status.state == .running }
        #expect(f.phase == .failed(failure) && f.canRetry)
        #expect(!f.offersTailnet(failure) && f.remedy(failure) == PL10n.t("pairing.remedy.unreachable"))
        pairer.result = .success(#"{"gateway_id":"gw"}"#)
        await f.retry()
        #expect(pairer.texts == [fixture, fixture])
        #expect(f.phase == .paired(hubName: "Test Mac"))

        pairer.result = .failure(.unreachable("timed out"))
        await f.submit(fixture)
        #expect(f.phase == .failed(failure))
        now = Date(timeIntervalSince1970: 1_900_000_200)
        await f.retry()
        #expect(f.phase == .failed(.expired))
        #expect(pairer.texts.count == 3)
    }

    // MARK: - A node that is still starting

    /// Settings over `node`, as in the app.
    func tailnet(_ node: FakeTailnetNode) -> TailnetSettings {
        TailnetSettings(node: node, storage: MemoryStorage(), defaultName: { "yahui-test-phone" },
                        prepare: { "/Users/example/support/" + $0 })
    }

    /// Settings with the node turned on and still starting.
    func starting(_ node: FakeTailnetNode) async -> TailnetSettings {
        let s = tailnet(node)
        await s.setEnabled(true)
        await until("starting") { s.status.state == .starting }
        return s
    }

    /// A pairing screen that reads the node's state from `s`, waiting at most `limit` for it to start.
    func flow(_ pairer: any DevicePairing, _ s: TailnetSettings, limit: Duration) -> PhonePairingFlow {
        PhonePairingFlow(pairer: pairer, deviceName: "Test Phone", kind: "iPhone",
                         now: { Date(timeIntervalSince1970: 1_899_999_900) }, tailnetState: { s.nodeState },
                         nodeStartLimit: limit, save: { _ in })
    }

    func pairing(_ f: PhonePairingFlow) -> Bool {
        if case .pairing = f.phase { return true }
        return false
    }

    /// Paired while the node starts: the screen shows the pairing and the code waits; once the node runs it
    /// is dialled, through it, well within the limit.
    @Test func aStartingNodeIsWaitedFor() async {
        let node = FakeTailnetNode()
        let s = await starting(node)
        let pairer = NodeStatePairer(node: node)
        let f = flow(pairer, s, limit: .seconds(5))
        let clock = ContinuousClock()
        let t0 = clock.now
        let run = Task { await f.submit(fixture) }
        await until("pairing") { pairing(f) }
        await settle()
        #expect(pairing(f) && pairer.states.isEmpty, "not dialled while the node starts")
        node.joins()
        await run.value
        #expect(pairer.states == [.running])
        #expect(f.phase == .paired(hubName: "Test Mac"))
        #expect(clock.now - t0 < .seconds(5))
    }

    /// A node still starting at the limit: the code is dialled then, in the state the node is in.
    @Test func aNodeStillStartingPairsAfterTheLimit() async {
        let node = FakeTailnetNode()
        let s = await starting(node)
        let pairer = NodeStatePairer(node: node)
        let f = flow(pairer, s, limit: .milliseconds(300))
        let clock = ContinuousClock()
        let t0 = clock.now
        await f.submit(fixture)
        #expect(clock.now - t0 >= .milliseconds(300))
        #expect(pairer.states == [.starting])
        #expect(f.phase == .paired(hubName: "Test Mac"))
    }

    /// The screen closed while the code waits: it ends at once (not at the limit), back at the entry, and
    /// the code is never dialled, also once the node runs.
    @Test func closingTheScreenEndsTheWait() async {
        let node = FakeTailnetNode()
        let s = await starting(node)
        let pairer = NodeStatePairer(node: node)
        let f = flow(pairer, s, limit: .seconds(5))
        let clock = ContinuousClock()
        let t0 = clock.now
        let run = Task { await f.submit(fixture) }
        await until("pairing") { pairing(f) }
        f.cancel()
        #expect(f.phase == .entry)
        await run.value
        #expect(clock.now - t0 < .seconds(5))
        node.joins()
        await until("running") { s.status.state == .running }
        await settle()
        #expect(pairer.states.isEmpty)
        #expect(f.phase == .entry)
    }

    /// No wait for a code without a tailnet address, nor in a build without the node.
    @Test func noWaitWithoutATailnetAddress() async {
        let node = FakeTailnetNode()
        let s = await starting(node)
        let pairer = NodeStatePairer(node: node)
        let clock = ContinuousClock()
        var t0 = clock.now
        await flow(pairer, s, limit: .seconds(5)).submit(code(["192.0.2.10:7443", "test-mac.local:7443"]))
        #expect(clock.now - t0 < .seconds(5))
        #expect(pairer.states == [.starting])

        let none = FakeTailnetNode(available: false)
        none.publish { $0.state = .starting }
        let other = NodeStatePairer(node: none)
        t0 = clock.now
        await flow(other, tailnet(none), limit: .seconds(5)).submit(fixture)
        #expect(clock.now - t0 < .seconds(5))
        #expect(other.states == [.starting])
    }
}

/// A pairer that notes the node's state when it is handed a code.
final class NodeStatePairer: DevicePairing, @unchecked Sendable {
    let node: FakeTailnetNode
    private let lock = NSLock()
    private var seen: [TailnetInfo.State] = []

    init(node: FakeTailnetNode) { self.node = node }

    var states: [TailnetInfo.State] { lock.withLock { seen } }

    func pair(text: String, deviceName: String, kind: String) async -> Result<String, PhonePairingFailure> {
        let state = node.status().state
        lock.withLock { seen.append(state) }
        return .success(#"{"gateway_id":"gw"}"#)
    }
}
