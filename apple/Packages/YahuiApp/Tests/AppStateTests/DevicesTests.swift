import Foundation
import Testing
@testable import AppState

/// A hub whose answers the test sets; pairing windows are driven by the test.
final class FakeHub: HubManaging, @unchecked Sendable {
    private let lock = NSLock()
    var state = HubState(running: true, version: "0.0.2", gatewayId: "gw_1", name: "Mac", listening: false)
    var list: [PairedDevice] = []
    var login = LoginItemState(enabled: false)
    var listenResult: SetupProblem?
    private(set) var calls: [String] = []
    private(set) var sessions: [FakeSession] = []

    final class FakeSession: PairingSession, @unchecked Sendable {
        let permission: DevicePermission
        let events: @Sendable (PairingEvent) -> Void
        private(set) var cancelled = false
        init(permission: DevicePermission, events: @escaping @Sendable (PairingEvent) -> Void) {
            self.permission = permission; self.events = events
        }
        func cancel() { cancelled = true }
        private(set) var answers: [Bool] = []
        func answer(allow: Bool) { answers.append(allow) }
    }

    private func note(_ c: String) { lock.lock(); calls.append(c); lock.unlock() }

    func status() async -> HubState { state }
    func start() async -> Result<HubState, SetupProblem> { note("start"); state.running = true; return .success(state) }
    func stop() async -> Result<Void, SetupProblem> { note("stop"); state = .stopped; return .success(()) }
    func setListening(_ on: Bool) async -> Result<HubState, SetupProblem> {
        note("listen \(on)")
        if let p = listenResult { return .failure(p) }
        state.listening = on
        state.addresses = on ? ["192.0.2.4:7443"] : []
        return .success(state)
    }
    var machines: [MachineSync] = []
    var revision = 0
    func devices() async -> Result<DeviceList, SetupProblem> { .success(DeviceList(devices: list, revision: revision, machines: machines)) }
    func rename(deviceId: String, name: String) async -> Result<Void, SetupProblem> {
        note("rename \(deviceId) \(name)")
        if let i = list.firstIndex(where: { $0.id == deviceId }) { list[i].name = name }
        return .success(())
    }
    func setDirectAccess(machineId: String, on: Bool) async -> Result<Void, SetupProblem> { note("direct \(machineId) \(on)"); return .success(()) }
    func revoke(deviceId: String) async -> Result<Void, SetupProblem> {
        note("revoke \(deviceId)")
        if let i = list.firstIndex(where: { $0.id == deviceId }) { list[i].revoked = true; list[i].connectedVia = [] }
        return .success(())
    }
    func loginItem() async -> LoginItemState { login }
    func setLoginItem(_ on: Bool) async -> Result<LoginItemState, SetupProblem> {
        note("login \(on)"); login.enabled = on; return .success(login)
    }
    func pair(permission: DevicePermission, events: @escaping @Sendable (PairingEvent) -> Void) -> any PairingSession {
        note("pair \(permission.rawValue)")
        let s = FakeSession(permission: permission, events: events)
        sessions.append(s)
        return s
    }
}

/// Lets queued main-actor tasks run.
@MainActor private func settle() async {
    for _ in 0..<20 { await Task.yield() }
}

private let code = PairingCode(payload: "yahui-pair:1:x", expiresAt: Date().addingTimeInterval(300),
                               addresses: ["192.0.2.4:7443"], hubName: "Mac")

@MainActor @Suite struct DeviceStoreTests {
    @Test func addDeviceOffersToAllowConnectionsFirst() async {
        let hub = FakeHub()
        let store = DeviceStore(manager: hub)
        await store.refresh()
        store.beginAddDevice()
        let flow = store.addFlow!
        #expect(flow.phase == .choose)
        flow.permission = .read
        await flow.showCode()
        #expect(flow.phase == .allowConnections)
        #expect(hub.sessions.isEmpty, "no code before devices may connect")
        await flow.allowAndShowCode()
        #expect(hub.calls.contains("listen true"))
        #expect(store.hub.listening)
        #expect(hub.sessions.count == 1)
        #expect(hub.sessions[0].permission == .read)
        #expect(flow.phase == .starting)
        hub.sessions[0].events(.showing(code))
        await settle()
        #expect(flow.phase == .showing(code))
        #expect((flow.remaining() ?? 0) > 290)
        // Closing the sheet withdraws the code.
        store.endAddDevice()
        #expect(hub.sessions[0].cancelled)
        #expect(store.addFlow == nil)
    }

    @Test func aPairedDeviceEndsTheWindowAndLateEventsAreIgnored() async {
        let hub = FakeHub()
        hub.state.listening = true
        let store = DeviceStore(manager: hub)
        await store.refresh()
        store.beginAddDevice()
        let flow = store.addFlow!
        await flow.showCode()
        #expect(hub.calls == ["pair control"])
        hub.sessions[0].events(.showing(code))
        await settle()
        let phone = PairedDevice(id: "dev_1", name: "Phone", kind: "iPhone", permission: .control, connectedVia: ["192.0.2.4:7443"])
        hub.list = [phone]
        hub.sessions[0].events(.paired(phone))
        await settle()
        #expect(flow.phase == .paired(phone))
        #expect(store.devices == [phone])
        // A new code after expiry; the old window's events no longer count.
        flow.again()
        #expect(hub.sessions.count == 2)
        hub.sessions[0].events(.expired)
        await settle()
        #expect(flow.phase == .starting)
        hub.sessions[1].events(.expired)
        await settle()
        #expect(flow.phase == .expired)
    }

    /// Pairing through the relay (docs 02.08): the line under the code follows the rendezvous; a device
    /// waiting for approval replaces the code (its name as sent, Allow / Decline, a countdown); the
    /// answer goes to the window; declined and timeout end it; closing the sheet while asked declines.
    @Test func aDeviceThroughTheRelayWaitsForTheOwner() async {
        let hub = FakeHub()
        hub.state.listening = true
        let store = DeviceStore(manager: hub)
        await store.refresh()
        store.beginAddDevice()
        let flow = store.addFlow!
        await flow.showCode()
        var c = code
        c.relayState = "connecting"
        hub.sessions[0].events(.showing(c))
        await settle()
        guard case .showing(let shown) = flow.phase else { Issue.record("\(flow.phase)"); return }
        #expect(shown.relayLine == "Also works away from this network, through your relay.")
        hub.sessions[0].events(.relay("unsupported"))
        await settle()
        guard case .showing(let s2) = flow.phase else { Issue.record("\(flow.phase)"); return }
        #expect(s2.relayLine == "Your relay needs an update for this.")
        let ask = PairingApproval(name: "Ana's <b>phone</b>", kind: "phone", expiresAt: Date().addingTimeInterval(60))
        hub.sessions[0].events(.approval(ask))
        await settle()
        #expect(flow.phase == .approval(ask))
        #expect(ask.question == "iPhone “Ana's <b>phone</b>” wants to pair through the relay.")
        #expect((flow.remaining() ?? 0) > 55)
        flow.tick(now: Date().addingTimeInterval(120))
        #expect(flow.phase == .approval(ask), "the hub ends the approval, not the sheet's clock")
        flow.decline()
        #expect(hub.sessions[0].answers == [false])
        hub.sessions[0].events(.declined("declined"))
        await settle()
        #expect(flow.phase == .declined("declined"))
        // A new window: allowed, then the owner closes the sheet while another asks: declined.
        flow.again()
        hub.sessions[1].events(.approval(ask))
        await settle()
        flow.allow()
        #expect(hub.sessions[1].answers == [true])
        flow.again()
        hub.sessions[2].events(.approval(ask))
        await settle()
        flow.close()
        #expect(hub.sessions[2].answers == [false] && hub.sessions[2].cancelled)
    }

    @Test func theCodeExpiresOnThisSideToo() async {
        let hub = FakeHub()
        hub.state.listening = true
        let store = DeviceStore(manager: hub)
        await store.refresh()
        store.beginAddDevice()
        let flow = store.addFlow!
        await flow.showCode()
        let soon = PairingCode(payload: "p", expiresAt: Date().addingTimeInterval(1), addresses: [], hubName: "Mac")
        hub.sessions[0].events(.showing(soon))
        await settle()
        flow.tick(now: Date().addingTimeInterval(5))
        #expect(flow.phase == .expired)
        #expect(hub.sessions[0].cancelled)
    }

    @Test func failingToListenIsShown() async {
        let hub = FakeHub()
        hub.listenResult = SetupProblem(code: "listen_failed", message: "Port in use.")
        let store = DeviceStore(manager: hub)
        await store.refresh()
        store.beginAddDevice()
        let flow = store.addFlow!
        await flow.showCode()
        await flow.allowAndShowCode()
        #expect(flow.phase == .failed(SetupProblem(code: "listen_failed", message: "Port in use.")))
        #expect(hub.sessions.isEmpty)
    }

    @Test func aStoppedHubIsStartedForAddDevice() async {
        let hub = FakeHub()
        hub.state = .stopped
        let store = DeviceStore(manager: hub)
        await store.refresh()
        #expect(store.hub.summary == "Stopped")
        store.beginAddDevice()
        await store.addFlow!.showCode()
        #expect(hub.calls.first == "start")
    }

    @Test func revokeAsksThenDrops() async {
        let hub = FakeHub()
        let a = PairedDevice(id: "a", name: "iPad", permission: .read, lastSeen: Date().addingTimeInterval(-600), lastVia: "100.64.0.2:7443")
        let b = PairedDevice(id: "b", name: "Phone", permission: .control, connectedVia: ["192.0.2.4:7443"])
        hub.list = [a, b]
        let store = DeviceStore(manager: hub)
        await store.refresh()
        #expect(store.activeDevices.map(\.id) == ["b", "a"], "connected first")
        store.askRevoke(b)
        #expect(hub.calls.isEmpty)
        await store.confirmRevoke()
        #expect(hub.calls == ["revoke b"])
        #expect(store.activeDevices.map(\.id) == ["a"])
        #expect(store.revoking == nil)
    }

    @Test func hubControlsAndLoginItem() async {
        let hub = FakeHub()
        let store = DeviceStore(manager: hub)
        await store.stopHub()
        #expect(!store.hub.running)
        await store.startHub()
        #expect(store.hub.running)
        await store.setLoginItem(true)
        #expect(store.loginItem.enabled)
        await store.setListening(true)
        #expect(store.hub.addresses == ["192.0.2.4:7443"])
        #expect(hub.calls == ["stop", "start", "login true", "listen true"])
    }

    @Test func deviceStatusLines() {
        let now = Date()
        let c = PairedDevice(id: "x", name: "P", permission: .control, connectedVia: ["[fd7a:115c::5]:7443"])
        #expect(c.status(now: now) == "Connected via fd7a:115c::5")
        let s = PairedDevice(id: "y", name: "P", permission: .read, lastSeen: now.addingTimeInterval(-7200), lastVia: "mac.tail.ts.net:7443")
        #expect(s.status(now: now) == "Last seen 2 hours ago via mac.tail.ts.net")
        #expect(PairedDevice(id: "z", name: "P", permission: .read).status(now: now) == "Never connected")
        #expect(DeviceRoute.host("192.0.2.4:7443") == "192.0.2.4")
        // A hub reached through the relay: its host, never the relay id.
        #expect(DeviceRoute.shown("relay:https://name.example.workers.dev#0123456789abcdef0123456789abcdef")
                == "Relay · name.example.workers.dev")
        #expect(DeviceRoute.shown("192.0.2.4:7443") == "192.0.2.4:7443")
        #expect(HubState(running: true, connectedDevices: 1).summary == "Running · 1 device connected")
    }
}
