import Foundation
import Testing
@testable import AppState

// Settings › Machines' versions line (MachineVersions), the same rule on the Mac, iPhone and iPad: the
// gateway's version line as sent, each backend's own version, values not current drawn as such, a value
// not known left out, and under a protocol mismatch which Yahui to update.

@Suite struct MachineVersionsTests {
    static let yahui = "0.0.8 (1a2b3c4d5e6f)"
    static let hubs = [HubInfo(index: 0, gatewayId: "gw_0123456789abcdef", connected: true, name: "studio")]

    static func machine(reachable: Bool = true, gateway: String? = MachineVersionsTests.yahui, tooOld: [String] = [], hubIndex: Int? = 0) -> MachineInfo {
        MachineInfo(id: "machine-a", label: "build box", reachable: reachable, link: reachable ? "online" : "reconnecting",
                    hubIndex: hubIndex, gatewayVersion: gateway, tooOld: tooOld)
    }

    static func runtime(_ id: String, _ backend: String = "herdr", _ version: String? = "0.9.5", live: Bool = true) -> RuntimeInfo {
        RuntimeInfo(id: id, backend: backend, sessionName: "default", live: live, backendVersion: version)
    }

    static func of(_ m: MachineInfo, _ runtimes: [RuntimeInfo], hubs: [HubInfo] = MachineVersionsTests.hubs, device: MachineVersions.Device = .mac) -> MachineVersions {
        MachineVersions.of(machine: m, name: "build box", runtimes: runtimes, hubs: hubs, device: device)
    }

    @Test func onlineHerdrHerdrCoreAndBoth() {
        let herdr = Self.of(Self.machine(), [Self.runtime("r1")])
        #expect(herdr.text == "Yahui 0.0.8 (1a2b3c4d5e6f) · Herdr 0.9.5")
        #expect(herdr.parts.map(\.tone) == [.current, .current] && herdr.remedies.isEmpty)
        let core = Self.of(Self.machine(), [Self.runtime("r2", "herdr-core", "0.1.21")])
        #expect(core.text == "Yahui 0.0.8 (1a2b3c4d5e6f) · Herdr Core 0.1.21")
        let both = Self.of(Self.machine(), [Self.runtime("r1"), Self.runtime("r2", "herdr-core", "0.1.21")])
        #expect(both.text == "Yahui 0.0.8 (1a2b3c4d5e6f) · Herdr 0.9.5 · Herdr Core 0.1.21")
        #expect(both.parts.allSatisfy { $0.tone == .current })
    }

    /// Offline, reconnecting or being updated: the same words, every part not current; no prefix.
    @Test func aMachineNotReachableShowsItsLastValuesNotCurrent() {
        let v = Self.of(Self.machine(reachable: false), [Self.runtime("r1", live: true), Self.runtime("r2", "herdr-core", "0.1.21", live: false)])
        #expect(v.text == "Yahui 0.0.8 (1a2b3c4d5e6f) · Herdr 0.9.5 · Herdr Core 0.1.21", "catalog order, no prefix")
        #expect(v.segments.allSatisfy { $0.tone == .notCurrent }, "the separators too")
        #expect(v.remedies.isEmpty)
    }

    /// A stale runtime while the machine is reachable: after the live ones, its last value not current.
    @Test func aStaleRuntimeComesLastNotCurrent() {
        let v = Self.of(Self.machine(), [Self.runtime("r1", live: false), Self.runtime("r2", "herdr-core", "0.1.21")])
        #expect(v.text == "Yahui 0.0.8 (1a2b3c4d5e6f) · Herdr Core 0.1.21 · Herdr 0.9.5")
        #expect(v.parts.map(\.tone) == [.current, .current, .notCurrent])
        #expect(v.segments.map(\.tone) == [.current, .current, .current, .notCurrent, .notCurrent], "a separator as the part after it")
    }

    /// A value not known is left out; with none, there is no line.
    @Test func aValueNotKnownIsLeftOut() {
        #expect(Self.of(Self.machine(), [Self.runtime("r1", "herdr", nil)]).text == "Yahui 0.0.8 (1a2b3c4d5e6f)", "Herdr never answered")
        #expect(Self.of(Self.machine(), []).text == "Yahui 0.0.8 (1a2b3c4d5e6f)", "no catalog yet")
        #expect(Self.of(Self.machine(gateway: nil), [Self.runtime("r1")]).text == "Herdr 0.9.5", "a hub older than the field")
        let none = Self.of(Self.machine(gateway: nil), [Self.runtime("r1", "herdr", nil)])
        #expect(none.parts.isEmpty && none.isEmpty, "a source older than the fields")
        #expect(Self.of(Self.machine(reachable: false, gateway: nil), []).isEmpty, "never connected")
        let empty = Self.of(Self.machine(gateway: ""), [Self.runtime("r1", "herdr", "")])
        #expect(empty.isEmpty, "an empty string is no value")
    }

    @Test func identicalPartsCollapseAndAnUnknownBackendIsDrawnAsItComes() {
        let twin = Self.of(Self.machine(), [Self.runtime("r1"), Self.runtime("r2")])
        #expect(twin.text == "Yahui 0.0.8 (1a2b3c4d5e6f) · Herdr 0.9.5")
        let liveAndStale = Self.of(Self.machine(), [Self.runtime("r1", live: false), Self.runtime("r2")])
        #expect(liveAndStale.parts.map(\.tone) == [.current, .current], "the live one stays")
        let two = Self.of(Self.machine(), [Self.runtime("r1"), Self.runtime("r2", "herdr", "0.9.6")])
        #expect(two.text == "Yahui 0.0.8 (1a2b3c4d5e6f) · Herdr 0.9.5 · Herdr 0.9.6")
        #expect(Self.of(Self.machine(), [Self.runtime("r3", "zellij", "0.41.2")]).text == "Yahui 0.0.8 (1a2b3c4d5e6f) · zellij 0.41.2")
    }

    /// The source too old: the Yahui part in attention (its separator after it as current), and what to update.
    @Test func aSourceTooOldIsInAttentionWithItsRemedy() {
        let v = Self.of(Self.machine(gateway: "0.0.5 (0a1b2c3d4e5f)", tooOld: ["source"]), [Self.runtime("r1")])
        #expect(v.text == "Yahui 0.0.5 (0a1b2c3d4e5f) · Herdr 0.9.5")
        #expect(v.parts.map(\.tone) == [.attention, .current])
        #expect(v.segments.map(\.tone) == [.attention, .current, .current])
        #expect(v.remedies == ["Update Yahui on build box."])
        let away = Self.of(Self.machine(reachable: false, tooOld: ["source"]), [Self.runtime("r1")])
        #expect(away.parts.map(\.tone) == [.attention, .notCurrent], "attention while not reachable too")
    }

    /// Every party, in the order source, hub, client, each named; this device by its kind.
    @Test func everyPartyTooOldInItsOrder() {
        let v = Self.of(Self.machine(tooOld: ["client", "hub", "source"]), [Self.runtime("r1")])
        #expect(v.remedies == ["Update Yahui on build box.", "Update Yahui on studio.", "Update Yahui on this Mac."])
        #expect(Self.of(Self.machine(tooOld: ["client"]), [], device: .iPhone).remedies == ["Update Yahui on this iPhone."])
        #expect(Self.of(Self.machine(tooOld: ["client"]), [], device: .iPad).remedies == ["Update Yahui on this iPad."])
        #expect(Self.of(Self.machine(tooOld: ["relay", "client"]), []).remedies == ["Update Yahui on this Mac."], "an unknown party: no sentence")
    }

    /// The remedy is shown whether or not a version is known.
    @Test func theRemedyWithoutAnyVersion() {
        let v = Self.of(Self.machine(gateway: nil, tooOld: ["source"]), [])
        #expect(v.parts.isEmpty && v.remedies == ["Update Yahui on build box."] && !v.isEmpty)
    }

    /// The hub: the machine's (`hubIndex`), else the first; its name, else the first 12 characters of its id.
    @Test func theHubIsNamedLikeTheHubsSection() {
        let two = [HubInfo(index: 0, gatewayId: "gw_aaaaaaaaaaaaaaaa", connected: true, name: "studio"),
                   HubInfo(index: 1, gatewayId: "gw_bbbbbbbbbbbbbbbb", connected: true)]
        #expect(Self.of(Self.machine(tooOld: ["hub"], hubIndex: 1), [], hubs: two).remedies == ["Update Yahui on gw_bbbbbbbbb."])
        #expect(Self.of(Self.machine(tooOld: ["hub"], hubIndex: 0), [], hubs: two).remedies == ["Update Yahui on studio."])
        #expect(Self.of(Self.machine(tooOld: ["hub"], hubIndex: nil), [], hubs: two).remedies == ["Update Yahui on studio."])
        let unnamed = [HubInfo(index: 0, gatewayId: "gw_cccccccccccccccc", connected: true, name: "")]
        #expect(Self.of(Self.machine(tooOld: ["hub"]), [], hubs: unnamed).remedies == ["Update Yahui on gw_ccccccccc."])
    }
}
