import Foundation
import Testing
@testable import AppState

// Step 2 (docs/02-gateway/02.07): how a machine is reached, as the screens
// show it, and the Mac's view of its machines' registry copies.

@Suite struct RouteTests {
    @Test func routeKindOrder() {
        #expect(MachineRouteKind.allCases.sorted() == [.direct, .viaHub, .relayDirect, .relayViaHub])
        #expect(MachineRouteKind(rawValue: "via_hub") == .viaHub)
        #expect(MachineRouteKind.direct.text(address: "192.0.2.7:7443") == "Direct · 192.0.2.7")
        #expect(MachineRouteKind.viaHub.text(address: "mac.local:7443") == "Via Mac · mac.local")
        #expect(MachineRouteKind.viaHub.text(address: "unix:/x/hub.sock") == "Via Mac")
    }

    @Test func machineLinesShowTheRouteOnADevice() {
        let lines = MachineRouteLine.lines([
            MachineInfo(id: "a", label: "box", reachable: true, link: "online", route: .direct, routeAddress: "192.0.2.7:7443"),
            MachineInfo(id: "b", label: "gpu", reachable: true, link: "online", route: .viaHub, routeAddress: "[fd7a::1]:7443"),
            // The Mac app itself (its local socket): just connected.
            MachineInfo(id: "c", label: "mac", reachable: true, link: "online", route: .direct, routeAddress: "unix:/h/run/hub.sock"),
            MachineInfo(id: "d", label: "old", reachable: false, link: "online", route: .viaHub)
        ])
        #expect(lines.map(\.route) == ["Direct · 192.0.2.7", "Via Mac · fd7a::1", "Connected", "Offline"])
    }

    @Test func syncStateWords() {
        let ok = MachineSync(id: "m", label: "box", revision: 4, online: true)
        #expect(ok.synced(to: 4) && ok.status(registry: 4) == "Up to date")
        #expect(MachineSync(id: "m", label: "box", revision: 3, online: false).status(registry: 4).hasPrefix("Not reachable"))
        #expect(MachineSync(id: "m", label: "box", revision: 3, online: true).status(registry: 4) == "Updating…")
        #expect(MachineSync(id: "m", label: "box", revision: 3, online: true, error: "ssh").status(registry: 4) == "Not updated: ssh")
    }
}

@MainActor @Suite struct DeviceStepTwoTests {
    @Test func machinesBehindAndRoutesPerDevice() async {
        let hub = FakeHub()
        hub.revision = 5
        hub.machines = [MachineSync(id: "m1", label: "box", revision: 5, online: true),
                        MachineSync(id: "m2", label: "gpu", revision: 4, online: false)]
        hub.list = [PairedDevice(id: "d", name: "Phone", permission: .control, connectedVia: ["192.0.2.4:7443"],
                                 routes: [DeviceRouteReport(machineId: "mid1", kind: .direct, address: "192.0.2.7:7443"),
                                          DeviceRouteReport(machineId: "mid2", kind: .viaHub, address: "192.0.2.4:7443")])]
        let store = DeviceStore(manager: hub)
        await store.refresh()
        #expect(store.revision == 5)
        #expect(store.machinesBehind.map(\.id) == ["m2"], "a revocation may not have reached gpu yet")
        #expect(store.devices[0].routeLines(names: ["mid1": "box", "mid2": "gpu"])
                == ["box: Direct · 192.0.2.7", "gpu: Via Mac · 192.0.2.4"])
        await store.setDirectAccess(machineId: "m1", on: false)
        #expect(hub.calls.contains("direct m1 false"))
    }

    @Test func renameTrimsAndSkipsNoChange() async {
        let hub = FakeHub()
        hub.list = [PairedDevice(id: "d", name: "iPhone", permission: .read)]
        let store = DeviceStore(manager: hub)
        await store.refresh()
        await store.rename(store.devices[0], to: "  iPhone  ")
        #expect(hub.calls.isEmpty)
        await store.rename(store.devices[0], to: " Anna's iPhone ")
        #expect(hub.calls == ["rename d Anna's iPhone"])
        #expect(store.devices[0].name == "Anna's iPhone")
    }
}
