import AppState
import Foundation
import Testing
import YahuiKit
@testable import YahuiBridge

/// A machine's gateway version line and who is too old, and a runtime's backend version, cross from the
/// library as they come (Settings › Machines' versions line).
@Suite("Versions from the library")
struct VersionsMappingTests {
    static func machine(gateway: String?, upgrade: [UpgradeNotice]) -> Machine {
        Machine(id: "machine-a", label: "build box", herdrName: nil, name: "build box", reachable: true, selectedHub: 0,
                link: .online, protocols: [], upgradeRequired: upgrade, needsUpgrade: !upgrade.isEmpty, routes: [],
                hubKey: nil, activity: nil, lastError: nil, gatewayVersion: gateway, route: nil, routeAddress: nil)
    }

    static func runtime(_ id: String, version: String?) -> Runtime {
        Runtime(id: id, backend: .herdrCore, sessionName: "default", epoch: "e1", freshness: .stale, observedAt: "",
                capabilities: [], revision: "1", launchers: [], backendVersion: version)
    }

    /// The version line as sent; every party too old, once each, in the library's order.
    @Test func aMachineKeepsItsGatewayVersionAndWhoIsTooOld() {
        let m = LiveClient.machine(Self.machine(gateway: "0.0.5 (0a1b2c3d4e5f)", upgrade: [
            UpgradeNotice(protocol: "catalog", tooOld: ["hub", "client"]),
            UpgradeNotice(protocol: "terminal", tooOld: ["client"]),
        ]))
        #expect(m.gatewayVersion == "0.0.5 (0a1b2c3d4e5f)")
        #expect(m.tooOld == ["hub", "client"])
        let plain = LiveClient.machine(Self.machine(gateway: nil, upgrade: []))
        #expect(plain.gatewayVersion == nil && plain.tooOld.isEmpty)
    }

    @Test func aRuntimeKeepsItsBackendVersion() {
        let c = LiveClient.catalog(Catalog(
            machineId: "machine-a", revision: "1", home: nil, stale: false, hub: 0,
            runtimes: [Self.runtime("r1", version: "0.1.21"), Self.runtime("r2", version: nil)],
            workspaces: [], tabs: [], panes: [], terminals: []))
        #expect(c.runtimes.map(\.backendVersion) == ["0.1.21", nil])
        #expect(c.runtimes.map(\.live) == [false, false])
    }
}
