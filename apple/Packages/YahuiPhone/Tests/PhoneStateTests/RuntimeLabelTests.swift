import AppState
import Foundation
import Testing
@testable import PhoneState

/// A machine and its runtime written together (Home's sections, New Workspace's machine rows, Recent
/// Workspaces, Reorder's headers): the runtime is one piece kept whole, the machine's name the piece that
/// gives way first, cut at its end.
@Suite struct RuntimeLabelTests {
    @Test func theRuntimeIsKeptWholeAndTheMachineGivesWayFirst() {
        let l = RuntimeLabel(machine: "machine-a-with-a-long-name", runtime: "herdr-core · yahui-test-hc")
        #expect(l.pieces == [RuntimeLabel.Piece(text: "machine-a-with-a-long-name", fit: .givesFirst),
                             RuntimeLabel.Piece(text: " · herdr-core · yahui-test-hc", fit: .whole)])
        #expect(l.text == "machine-a-with-a-long-name · herdr-core · yahui-test-hc")
        // The order in which pieces give way is the layout priority: the runtime last.
        #expect(RuntimeLabel.Fit.givesFirst.rawValue < RuntimeLabel.Fit.givesNext.rawValue)
        #expect(RuntimeLabel.Fit.givesNext.rawValue < RuntimeLabel.Fit.whole.rawValue)
    }

    @Test func oneRuntimeIsTheMachineAlone() {
        let l = RuntimeLabel(machine: "machine-a")
        #expect(l.pieces == [RuntimeLabel.Piece(text: "machine-a", fit: .givesFirst)])
        #expect(l.text == "machine-a")
    }

    /// Reorder's group header: the group after the runtime gives way after the machine's name.
    @Test func whatFollowsTheRuntimeGivesWayNext() {
        let l = RuntimeLabel(machine: "machine-a", runtime: "herdr · main", after: "Home")
        #expect(l.pieces.map(\.fit) == [.givesFirst, .whole, .givesNext])
        #expect(l.text == "machine-a · herdr · main · Home")
    }

    /// New Workspace's offline machine: the string's own words are kept whole, so "(offline)" is never cut.
    @Test func aTemplatesOwnWordsAreKeptWhole() {
        let l = RuntimeLabel(machine: "machine-a", runtime: "herdr-core · main").within("sheet.newWorkspace.machineOffline")
        #expect(l.text == L10n.t("sheet.newWorkspace.machineOffline", "machine-a · herdr-core · main"))
        #expect(l.pieces.first?.fit == .givesFirst && l.pieces.first?.text == "machine-a")
        #expect(l.pieces.dropFirst().allSatisfy { $0.fit == .whole })
        let alone = RuntimeLabel(machine: "machine-a").within("sheet.newWorkspace.machineOffline")
        #expect(alone.pieces.last == RuntimeLabel.Piece(text: " (offline)", fit: .whole))
    }

    /// Recent Workspaces' entry writes its machine and runtime with the same rule.
    @Test func aRecentEntryUsesTheRule() {
        let e = RecentWorkspaces.Entry(workspace: WorkspaceRef(machineId: "m1", workspaceId: "w1"), name: "alpha",
                                       machine: "machine-a", runtime: "herdr-core · main")
        #expect(e.label == RuntimeLabel(machine: "machine-a", runtime: "herdr-core · main"))
        #expect(RecentWorkspaces.Entry(workspace: e.workspace, name: "alpha", machine: "machine-a").label == RuntimeLabel(machine: "machine-a"))
    }
}

/// Settings › Appearance › Sidebar › Show backends (`AppPreferences.showBackends`, the Mac's preference): off, every
/// place on iPhone and iPad that writes a machine with its runtime writes the machine's name alone; a machine's
/// runtimes keep their own sections, also when the two then read the same.
@MainActor @Suite struct ShowBackendsTouchTests {
    func model() -> AppModel {
        let c = CatalogSnapshot(
            machineId: "m1",
            runtimes: [RuntimeInfo(id: "r1", backend: "herdr", sessionName: "default"),
                       RuntimeInfo(id: "r2", backend: "herdr-core", sessionName: "main")],
            workspaces: [WorkspaceInfo(id: "w1", runtimeId: "r1", label: "meadow"),
                         WorkspaceInfo(id: "w2", runtimeId: "r1", label: "carousel"),
                         WorkspaceInfo(id: "w3", runtimeId: "r2", label: "meadow")])
        let tree = SidebarTree(machines: [SidebarRow(id: "m", kind: .machine, title: "machine-a", machineId: "m1", children: [
            SidebarRow(id: "w1", kind: .workspace, title: "meadow", machineId: "m1", runtimeId: "r1", workspaceId: "w1"),
            SidebarRow(id: "w2", kind: .workspace, title: "carousel", machineId: "m1", runtimeId: "r1", workspaceId: "w2"),
            SidebarRow(id: "w3", kind: .workspace, title: "meadow", machineId: "m1", runtimeId: "r2", workspaceId: "w3"),
        ])])
        let m = AppModel(storage: MemoryStorage())
        m.attach(StaticClient(catalogs: ["m1": c], tree: tree, machines: [MachineInfo(id: "m1", label: "machine-a", reachable: true)]))
        m.flushNow()
        return m
    }

    @Test func onTheRuntimeFollowsTheMachine() {
        let m = model()
        #expect(m.preferences.showBackends, "on by default")
        #expect(HomeModel.machines(model: m).map(\.detail) == ["herdr · default", "herdr-core · main"])
        #expect(HomeReorder.machines(model: m).map(\.label) == [RuntimeLabel(machine: "machine-a", runtime: "herdr · default"),
                                                                       RuntimeLabel(machine: "machine-a", runtime: "herdr-core · main")])
        #expect(RecentWorkspaces.entry(WorkspaceRef(machineId: "m1", workspaceId: "w3"), model: m).label
                == RuntimeLabel(machine: "machine-a", runtime: "herdr-core · main"))
    }

    @Test func offTheMachineAloneInTwoSections() {
        let m = model()
        m.preferences.showBackends = false
        let sections = HomeModel.machines(model: m)
        #expect(sections.map(\.title) == ["machine-a", "machine-a"])
        #expect(sections.map(\.detail) == [nil, nil])
        #expect(sections.map(\.id) == ["m#r1", "m#r2"], "still one section per runtime")
        #expect(sections.map { $0.rows.map(\.id) } == [["w1", "w2"], ["w3"]])
        let sets = HomeReorder.machines(model: m)
        #expect(sets.map(\.label) == [RuntimeLabel(machine: "machine-a"), RuntimeLabel(machine: "machine-a")])
        #expect(sets.map { $0.rows.map(\.id) } == [["w1", "w2"], ["w3"]])
        let a = RecentWorkspaces.entry(WorkspaceRef(machineId: "m1", workspaceId: "w1"), model: m)
        let b = RecentWorkspaces.entry(WorkspaceRef(machineId: "m1", workspaceId: "w3"), model: m)
        #expect(a.label == RuntimeLabel(machine: "machine-a") && b.label == RuntimeLabel(machine: "machine-a"))
        #expect(a.workspace != b.workspace, "two entries, not one")
        // Back on: written again.
        m.preferences.showBackends = true
        #expect(HomeModel.machines(model: m).map(\.detail) == ["herdr · default", "herdr-core · main"])
    }

    @Test func theRule() {
        let p = AppModel(storage: MemoryStorage()).preferences
        #expect(p.shownRuntime("herdr-core · main") == "herdr-core · main")
        #expect(p.shownRuntime(nil) == nil)
        p.showBackends = false
        #expect(p.shownRuntime("herdr-core · main") == nil)
    }
}

/// A vault whose save fails, as the Keychain's can (no real Keychain is touched).
private final class RefusingVault: InviteVault {
    let error: any Error
    var kept: String?
    init(_ error: any Error, kept: String? = nil) { self.error = error; self.kept = kept }
    func load() -> String? { kept }
    func save(_ text: String) throws { throw error }
    func clear() { kept = nil }
}

/// Keeping a pairing: a save that fails is its own error with its own words, not a bad credential.
@MainActor @Suite struct PairingSaveTests {
    let credential = #"{"gateway_id":"gw_a","addresses":["192.0.2.10:7443"],"cert_sha256":"ab","device_id":"dev_a","device_key":"k"}"#

    @Test func aFailedSaveIsNotABadCredential() {
        let why = "The item could not be added."
        let vault = RefusingVault(NSError(domain: "test.keychain", code: -25299, userInfo: [NSLocalizedDescriptionKey: why]))
        #expect(throws: PairingError.notSaved(why)) { try Pairing.keep(credential, in: vault) }
        #expect(PairingError.notSaved(why).message == L10n.t("pairing.notSavedBecause", why))
        #expect(PairingError.notSaved(why).message != PairingError.notJSON.message)
        #expect(vault.kept == nil)
    }

    /// An error without words of its own: the short message alone (not a generic text made from its code).
    @Test func aFailedSaveWithoutTheSystemsWords() {
        struct Refused: Error {}
        #expect(throws: PairingError.notSaved(nil)) { try Pairing.keep(credential, in: RefusingVault(Refused())) }
        #expect(PairingError.notSaved(nil).message == L10n.t("pairing.notSaved"))
        #expect(throws: PairingError.notSaved(nil)) {
            try Pairing.keep(credential, in: RefusingVault(NSError(domain: "test.keychain", code: -25299)))
        }
    }

    @Test func aBadCredentialIsStillOne() {
        #expect(throws: PairingError.notJSON) { try Pairing.keep("hello", in: MemoryVault()) }
        let vault = MemoryVault()
        try? Pairing.keep(credential, in: vault)
        #expect(vault.text?.contains("gw_a") == true)
    }

    /// The pairing screen after a scanned code: the save's failure in the same words.
    @Test func thePairingScreenSaysTheSaveFailed() async {
        let why = "The item could not be added."
        let f = PhonePairingFlow(pairer: FakePairer(), deviceName: "Test Phone", kind: "iPhone",
                                 now: { Date(timeIntervalSince1970: 1_899_999_900) }) { _ in
            throw NSError(domain: "test.keychain", code: -25299, userInfo: [NSLocalizedDescriptionKey: why])
        }
        await f.submit(fixture)
        #expect(f.phase == .failed(.other(L10n.t("pairing.notSavedBecause", why))))
    }
}
