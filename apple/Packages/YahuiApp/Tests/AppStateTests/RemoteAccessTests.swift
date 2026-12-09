import Foundation
import Testing
@testable import AppState

// Step 3 (docs/02-gateway/02.08-relay.md): Settings › Remote Access and
// how relayed routes read.

@MainActor @Suite struct RemoteAccessTests {
    /// What the gateway prints (relayctl.rs), read as the screen shows it.
    @Test func gatewayLines() throws {
        let line = #"{"event":"relay","configured":true,"pending":false,"url":"https://r.example.workers.dev","relay_id":"0123456789abcdef0123456789abcdef","enabled":true,"credential_sha256":"\#(String(repeating: "c", count: 64))","rotating":false,"secrets_file":"/h/hub/relay-secrets.json","login_command":"cf auth login","dry_run_command":"cf deploy --dry-run --secrets-file '/h/hub/relay-secrets.json'","deploy_command":"cf deploy --secrets-file '/h/hub/relay-secrets.json'","secret_command":"cf deploy --secrets-file '/h/hub/relay-secrets.json'","state":"over_quota","error":"the relay is over its quota (HTTP 429)"}"#
        let v = try #require(try JSONSerialization.jsonObject(with: Data(line.utf8)) as? [String: Any])
        let s = try #require(RelaySetting.parse(v))
        #expect(s.configured && s.link == .overQuota && s.host == "r.example.workers.dev")
        #expect(s.secretCommand == "cf deploy --secrets-file '/h/hub/relay-secrets.json'")
        #expect(s.dryRunCommand?.hasPrefix("cf deploy --dry-run") == true && s.loginCommand == "cf auth login")
        #expect(s.installCommand == nil)
        // A gateway that carries the Worker project: the commands run in the owner's relay folder.
        let dir = "cd '/h/relay/cloudflare' && "
        let inFolder = try #require(RelaySetting.parse([
            "event": "relay", "configured": false, "pending": true,
            "install_command": dir + "npm ci", "login_command": dir + "./node_modules/.bin/cf auth login",
            "deploy_command": dir + "./node_modules/.bin/cf deploy --secrets-file '/h/hub/relay-secrets.json'"]))
        #expect(inFolder.installCommand == dir + "npm ci" && inFolder.loginCommand.hasSuffix("cf auth login"))
        let none = try #require(RelaySetting.parse(["event": "relay", "configured": false]))
        #expect(!none.configured && !none.pending && none.link == .off && none.deployCommand == "cf deploy")
        #expect(RelaySetting.parse(["event": "error"]) == nil)
        let c = try #require(RelayCheck.parse(["event": "relay_check", "version": "1.0.0", "protocol": 1,
                                               "credential_accepted": true, "compatible": true]))
        #expect(c == RelayCheck(version: "1.0.0", compatible: true, credentialAccepted: true, protocolVersion: 1))
    }

    @Test func linkWords() {
        #expect(RelayLink(word: "over_quota") == .overQuota)
        #expect(RelayLink(word: "over_quota").isProblem)
        #expect(RelayLink(word: "connected").title == "Connected")
        #expect(RelayLink(word: nil) == .off)
        #expect(RelayLink(word: "something new") == .off)
    }
}

@Suite struct RelayRouteTests {
    @Test func relayedRoutesNameTheRelay() {
        let a = "relay:https://yahui-relay.example.workers.dev#0123456789abcdef0123456789abcdef"
        #expect(MachineRouteKind.relayDirect.text(address: a) == "Relay · yahui-relay.example.workers.dev")
        #expect(MachineRouteKind.relayViaHub.text(address: a) == "Via Mac (relay) · yahui-relay.example.workers.dev")
        let lines = MachineRouteLine.lines([
            MachineInfo(id: "a", label: "box", reachable: true, link: "online", route: .relayDirect, routeAddress: a)
        ])
        #expect(lines.map(\.route) == ["Relay · yahui-relay.example.workers.dev"])
    }

    @Test func aDeviceOnTheRelayOnTheMac() {
        let d = PairedDevice(id: "d", name: "Phone", permission: .control, connectedVia: ["relay"],
                             routes: [DeviceRouteReport(machineId: "m", kind: .relayDirect,
                                                        address: "relay:https://r.example.workers.dev#00000000000000000000000000000000")])
        #expect(d.status() == "Connected via the relay")
        #expect(d.routeLines(names: ["m": "box"]) == ["box: Relay · r.example.workers.dev"])
        let gone = PairedDevice(id: "d", name: "Phone", permission: .control, lastSeen: Date().addingTimeInterval(-120),
                                lastVia: "relay")
        #expect(gone.status() == "Last seen 2 minutes ago via the relay")
    }

    @Test func machineSyncCarriesTheRelaySwitch() {
        let m = MachineSync(id: "m", label: "box", revision: 1, online: true, relayEnabled: false, relayLink: .off)
        #expect(!m.relayEnabled)
        #expect(MachineSync(id: "m", label: "box").relayEnabled, "on by default")
    }
}
