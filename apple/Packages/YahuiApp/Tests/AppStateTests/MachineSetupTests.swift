import Foundation
import Testing
@testable import AppState

/// A machine manager whose answers the test sets.
final class FakeMachines: MachineManaging, @unchecked Sendable {
    private let lock = NSLock()
    var herdr: Result<HerdrPresence, SetupProblem> = .success(.running)
    var machines: [ManagedMachine] = []
    var addResult: Result<ManagedMachine, SetupProblem>?
    var steps: [SetupProgress] = []
    var removed: [(String, Bool)] = []
    var calls: [String] = []
    var profiles: [HerdrProfile] = []
    private var nextId = 1

    private func note(_ c: String) { lock.lock(); calls.append(c); lock.unlock() }

    func herdrStatus() async -> Result<HerdrPresence, SetupProblem> { note("herdr"); return herdr }

    func herdrProfiles() async -> [HerdrProfile] { note("profiles"); return profiles }

    func addThisMac() async -> Result<ManagedMachine, SetupProblem> {
        note("addThisMac")
        switch herdr {
        case .success(.running):
            let m = ManagedMachine(id: "this-mac", label: "This Mac", isThisMac: true)
            machines.insert(m, at: 0)
            return .success(m)
        case .success(let p): return .failure(HerdrAdvice.problem(p)!)
        case .failure(let e): return .failure(e)
        }
    }

    func add(target: String, label: String?, progress: @escaping @Sendable (SetupProgress) -> Void) async -> Result<ManagedMachine, SetupProblem> {
        note("add \(target) \(label ?? "-")")
        for s in steps { progress(s) }
        if let r = addResult {
            if case .success(let m) = r { machines.append(m) }
            return r
        }
        let m = ManagedMachine(id: "m-\(nextId)", label: label ?? target, isThisMac: false, target: target, installDir: "~/.yahui")
        nextId += 1
        machines.append(m)
        return .success(m)
    }

    func list() async -> Result<[ManagedMachine], SetupProblem> { note("list"); return .success(machines) }

    func rename(id: String, label: String) async -> Result<ManagedMachine, SetupProblem> {
        guard let i = machines.firstIndex(where: { $0.id == id }) else { return .failure(SetupProblem(code: "x", message: "No machine.")) }
        machines[i].label = label
        return .success(machines[i])
    }

    func remove(id: String, deleteRemoteFiles: Bool) async -> Result<MachineRemoval, SetupProblem> {
        removed.append((id, deleteRemoteFiles))
        let thisMac = machines.first { $0.id == id }?.isThisMac == true
        machines.removeAll { $0.id == id }
        return .success(MachineRemoval(remoteFiles: thisMac ? nil : deleteRemoteFiles ? "deleted" : "kept",
                                       message: "The gateway's own sentence."))
    }
}

@Suite("First launch and machines") @MainActor
struct MachineSetupTests {
    /// Settings › Machines names each added machine as every screen does (Herdr's name, else Yahui's
    /// label; the hub's own machine by its host name, never "This Mac"), also a link that has not
    /// reached its machine yet, and offers Rename… only where Herdr has no name for it. The removal
    /// notice names the machine the same way.
    @Test func renameIsOfferedOnlyWhereHerdrHasNoName() async {
        let f = FakeMachines()
        f.machines = [ManagedMachine(id: "this-mac", label: "This Mac", isThisMac: true),
                      ManagedMachine(id: "b-1", label: "Build", isThisMac: false, target: "me@build", installDir: "~/.yahui"),
                      ManagedMachine(id: "b-2", label: "me@lab", isThisMac: false, target: "me@lab"),
                      ManagedMachine(id: "b-3", label: "me@gpu", isThisMac: false, target: "me@gpu"),
                      ManagedMachine(id: "b-4", label: "spare", isThisMac: false, target: "me@spare")]
        let store = MachineStore(manager: f)
        await store.refresh()
        let c = FakeClient()
        c.machineList = [MachineInfo(id: "m-1", label: "This Mac", reachable: true, hubKey: "static:this-mac", herdrName: "machine-a"),
                         MachineInfo(id: "m-2", label: "Build", reachable: true, hubKey: "static:b-1", herdrName: "Build box"),
                         MachineInfo(id: "m-3", label: "me@lab", reachable: true, hubKey: "static:b-2")]
        c.unresolvedList = [UnresolvedMachineInfo(hubKey: "static:b-3", label: "me@gpu", herdrName: "gpu")]
        let model = await startedModel(c)
        await settle { model.connection.machines.count == 3 && model.connection.unresolved.count == 1 }
        model.machineStore = store
        let rows = store.machines
        #expect(rows.map { model.machineName($0) } == ["machine-a", "Build box", "me@lab", "gpu", "spare"],
                "the hub's names; the name it was added with while the hub lists neither machine nor link")
        #expect(rows.map { model.canRename($0) } == [false, false, true, false, true], "Herdr's name wins: no Rename… where it names the machine")

        #expect(await store.remove(rows[1], deleteRemoteFiles: false) == nil)
        #expect(store.notice == "Build box was removed from Yahui. Yahui's files stay on it in ~/.yahui; delete that folder there to remove them.")
        #expect(await store.remove(rows[0], deleteRemoteFiles: false) == nil)
        #expect(store.notice == "machine-a was removed from Yahui. Herdr and your agents keep running.", "never This Mac")
        #expect(MachineRemoval(remoteFiles: "unknown", message: "Not reached.").notice(name: "gpu", installDir: "~/.yahui") == "Not reached.",
                "no sentence of Yahui's own: the gateway's, which says why")
    }

    @Test func welcomeThisMacAnotherThenFinished() async {
        let f = FakeMachines()
        let store = MachineStore(manager: f)
        store.beginSetup()
        let s = store.setup!
        #expect(s.page == .welcome)
        await s.next()
        #expect(s.page == .thisMac)
        #expect(s.thisMac == .found, "Herdr runs: it can be added")
        await s.addThisMac()
        #expect(s.thisMac == .added)
        #expect(store.thisMac?.label == "This Mac")
        await s.next()
        #expect(s.page == .another)
        let add = s.add!
        add.target = "me@box"
        await add.submit()
        #expect(add.phase == .added(ManagedMachine(id: "m-1", label: "me@box", isThisMac: false, target: "me@box", installDir: "~/.yahui")))
        #expect(store.machines.map(\.id) == ["this-mac", "m-1"])
        await s.next()
        #expect(s.page == .finished)
    }

    @Test func everyStepCanBeSkipped() async {
        let f = FakeMachines()
        let store = MachineStore(manager: f)
        let s = SetupFlow(store: store)
        await s.skip()
        #expect(s.page == .finished, "skipping the welcome skips the whole flow")
        let t = SetupFlow(store: store)
        await t.next()
        await t.skip()
        #expect(t.page == .another)
        #expect(f.calls.filter { $0 == "addThisMac" }.isEmpty, "skipping adds nothing")
        await t.skip()
        #expect(t.page == .finished)
        #expect(store.machines.isEmpty)
    }

    @Test func herdrMissingOrStoppedSaysWhatToDoAndCheckAgainFindsIt() async {
        let f = FakeMachines()
        f.herdr = .success(.notInstalled)
        let store = MachineStore(manager: f)
        let s = SetupFlow(store: store)
        await s.next()
        guard case .missing(let p) = s.thisMac else { Issue.record("\(s.thisMac)"); return }
        #expect(p.message == "Herdr is not installed on this Mac.")
        #expect(p.remedy.contains("herdr.dev/install.sh"))
        await s.addThisMac()
        #expect(f.calls.filter { $0 == "addThisMac" }.isEmpty, "nothing to add while Herdr is missing")
        f.herdr = .success(.notRunning)
        await s.check()
        guard case .missing(let q) = s.thisMac else { Issue.record("\(s.thisMac)"); return }
        #expect(q.code == "herdr_not_running")
        #expect(q.remedy.contains("`herdr`"))
        f.herdr = .success(.running)
        await s.check()
        #expect(s.thisMac == .found)
    }

    @Test func thisMacAlreadyAddedIsShownAsAdded() async {
        let f = FakeMachines()
        f.machines = [ManagedMachine(id: "this-mac", label: "Mine", isThisMac: true)]
        let store = MachineStore(manager: f)
        await store.refresh()
        let s = SetupFlow(store: store)
        await s.next()
        #expect(s.thisMac == .added)
        #expect(!f.calls.contains("herdr"))
    }

    @Test func addMachineValidatesShowsStepsAndFailsWithTheRemedy() async {
        let f = FakeMachines()
        let store = MachineStore(manager: f)
        store.openAddMachine()
        let a = store.addFlow!
        #expect(a.disabledReason == "Enter the machine as user@host.")
        a.target = "me@ box"
        #expect(a.disabledReason == "Enter one user@host, without spaces.")
        a.target = "-oProxyCommand=x"
        #expect(a.disabledReason != nil)
        a.target = " me@box "
        #expect(a.disabledReason == nil)
        #expect(a.effectiveLabel == "me@box", "the name defaults to user@host")
        a.label = "Box"
        #expect(a.effectiveLabel == "Box")
        f.steps = [SetupProgress(step: "connect", message: "Connecting to me@box…")]
        f.addResult = .failure(SetupProblem(code: "auth", message: "ssh could not log in to me@box without a password or passphrase prompt.",
                                            remedy: "In Terminal, run `ssh-copy-id me@box`."))
        await a.submit()
        guard case .failed(let p) = a.phase else { Issue.record("\(a.phase)"); return }
        #expect(p.code == "auth")
        #expect(f.calls.last == "add me@box Box")
        for _ in 0..<5 { await Task.yield() }
        #expect(a.steps.first?.step == "connect")
        a.edit()
        #expect(a.phase == .editing)
        #expect(a.target == " me@box ", "the entry is kept for another try")
        f.addResult = nil
        await a.submit()
        if case .added(let m) = a.phase { #expect(m.label == "Box") } else { Issue.record("\(a.phase)") }
        #expect(store.machine(hubKey: "static:m-1")?.label == "Box")
    }

    @Test func removeAndRenameRefreshTheList() async {
        let f = FakeMachines()
        f.machines = [ManagedMachine(id: "this-mac", label: "This Mac", isThisMac: true),
                      ManagedMachine(id: "m-1", label: "me@box", isThisMac: false, target: "me@box", installDir: "~/.yahui")]
        let store = MachineStore(manager: f)
        await store.refresh()
        #expect(await store.rename(store.machines[1], to: "Box") == nil)
        #expect(store.machines[1].label == "Box")
        store.removing = store.machines[1]
        #expect(await store.remove(store.machines[1], deleteRemoteFiles: false) == nil)
        #expect(f.removed.first?.0 == "m-1")
        #expect(f.removed.first?.1 == false, "remote files stay unless asked")
        #expect(store.notice?.contains("~/.yahui") == true)
        #expect(store.removing == nil)
        #expect(store.machines.map(\.id) == ["this-mac"])
    }

    /// Link states come from the hub connection, never from reading the
    /// list: the machine the hub lists, else its link that has not reached
    /// it yet (`unresolved`).
    @Test func linkStatesComeFromTheHubConnection() {
        let m = ManagedMachine(id: "m-1", label: "box", isThisMac: false, target: "me@box")
        func link(_ error: String? = nil, _ activity: String? = nil, key: String = "static:m-1") -> UnresolvedMachineInfo {
            UnresolvedMachineInfo(hubKey: key, label: "box", lastError: error, activity: activity)
        }
        #expect(MachineLinkStatus.of(m, in: [], unresolved: []) == .connecting)
        #expect(MachineLinkStatus.of(m, in: [], unresolved: [link()]) == .connecting)
        #expect(MachineLinkStatus.of(m, in: [], unresolved: [link(nil, "installing")]) == .updating)
        #expect(MachineLinkStatus.of(m, in: [], unresolved: [link("ssh: no route to host")]) == .down("ssh: no route to host"))
        #expect(MachineLinkStatus.of(m, in: [], unresolved: [link("x", key: "static:m-2")]) == .connecting, "another machine's link")
        let live = MachineInfo(id: "mid-1", label: "box", reachable: true, hubKey: "static:m-1")
        #expect(MachineLinkStatus.of(m, in: [live], unresolved: [link("old")]) == .online, "the listed machine wins")
    }

    /// Settings › Machines does no periodic work (it polled `machines list`
    /// every 3 s): pushed link changes update the state without reading the
    /// list, and the list is read again only when the hub's list of links
    /// changes and no longer matches it (a machine added in a terminal).
    @Test func pushedChangesUpdateTheMachinesWithoutReadingTheList() async {
        let f = FakeMachines()
        f.machines = [ManagedMachine(id: "m-1", label: "box", isThisMac: false, target: "me@box")]
        let store = MachineStore(manager: f)
        await store.refresh()
        let c = FakeClient()
        c.unresolvedList = [UnresolvedMachineInfo(hubKey: "static:m-1", label: "box")]
        let model = await startedModel(c)
        model.machineStore = store
        let reads = { f.calls.filter { $0 == "list" }.count }
        func status(_ i: Int) -> MachineLinkStatus { MachineLinkStatus.of(store.machines[i], in: model.connection) }

        // The link fails, then the machine comes online: pushed, nothing read.
        c.unresolvedList = [UnresolvedMachineInfo(hubKey: "static:m-1", label: "box", lastError: "ssh: no route to host")]
        c.send(.machines)
        await settle { status(0) == .down("ssh: no route to host") }
        #expect(status(0) == .down("ssh: no route to host"))
        c.unresolvedList = []
        c.machineList = [MachineInfo(id: "mid-1", label: "box", reachable: true, hubKey: "static:m-1")]
        c.send(.machines)
        await settle { status(0) == .online }
        #expect(status(0) == .online)
        try? await Task.sleep(for: .milliseconds(50))
        #expect(reads() == 1, "link states are not read from the list")

        // Added in a terminal: the hub lists a new link, the list is read once.
        f.machines.append(ManagedMachine(id: "m-2", label: "spare", isThisMac: false, target: "me@spare"))
        c.unresolvedList = [UnresolvedMachineInfo(hubKey: "static:m-2", label: "spare")]
        c.send(.machines)
        await settle { store.machines.count == 2 }
        #expect(store.machines.map(\.id) == ["m-1", "m-2"])
        #expect(reads() == 2)
        c.unresolvedList = [UnresolvedMachineInfo(hubKey: "static:m-2", label: "spare", activity: "installing")]
        c.send(.machines)
        await settle { status(1) == .updating }
        #expect(status(1) == .updating)

        // Renamed here: read once when renamed, not again when the hub follows.
        #expect(await store.rename(store.machines[1], to: "Spare box") == nil)
        #expect(reads() == 3)
        c.unresolvedList = [UnresolvedMachineInfo(hubKey: "static:m-2", label: "Spare box", activity: "installing")]
        c.send(.machines)
        await settle { model.connection.unresolved.first?.label == "Spare box" }
        try? await Task.sleep(for: .milliseconds(50))
        #expect(reads() == 3)
    }

    @Test func machineInfoCarriesTheUpdateNote() {
        let m = MachineInfo(id: "x", label: "Box", reachable: false, hubKey: "static:m-1", activity: "updating")
        #expect(m.isUpdating)
        #expect(!MachineInfo(id: "y", label: "Y", reachable: true).isUpdating)
        for key in L10n.table.keys where key.hasPrefix("setup.") || key.hasPrefix("addMachine.") || key.hasPrefix("machines.") {
            #expect(!(L10n.table[key] ?? "").isEmpty, "\(key)")
        }
    }

    @Test func herdrsSavedMachinesAreOfferedOnceAndAddedLikeATypedTarget() async {
        let f = FakeMachines()
        f.profiles = [
            HerdrProfile(id: "p1", label: "Build box", target: "me@build", session: "default"),
            HerdrProfile(id: "p2", label: "work/agents", target: "ssh://me@work:2222", session: "agents"),
            HerdrProfile(id: "p3", label: "Spare", target: "ssh://me@spare:2200", session: "default", enabledInHerdr: false),
            HerdrProfile(id: "p4", label: "Old", target: "me@old", session: "default"),
        ]
        f.machines = [ManagedMachine(id: "m-0", label: "old one", isThisMac: false, target: "me@old")]
        let store = MachineStore(manager: f)
        await store.refresh()
        store.openAddMachine()
        let add = store.addFlow!
        #expect(add.profiles.isEmpty && !add.profilesLoaded, "read when the sheet opens, not before")
        await add.loadProfiles()
        #expect(add.profiles.count == 4)
        #expect(add.state(of: f.profiles[0]) == .addable)
        #expect(add.state(of: f.profiles[1]) == .unsupported("Uses Herdr session “agents”; Yahui supports the default session for now."))
        #expect(add.state(of: f.profiles[2]) == .addable, "disabled in Herdr is still offered")
        #expect(add.state(of: f.profiles[3]) == .added, "already in Yahui (same ssh target)")
        #expect(add.addableProfiles.map(\.id) == ["p1", "p3"])

        await add.add(profile: f.profiles[0])
        #expect(f.calls.contains("add me@build Build box"), "Herdr's target and label, the typed flow")
        #expect(add.state(of: f.profiles[0]) == .added)
        if case .added(let m) = add.phase { #expect(m.label == "Build box") } else { Issue.record("not added: \(add.phase)") }

        await add.addAll()
        #expect(f.calls.contains("add ssh://me@spare:2200 Spare"), "the rest, after an earlier add")
        #expect(add.addableProfiles.isEmpty)
        #expect(!f.calls.contains { $0.contains("me@work") }, "another session is never added")
        await add.add(profile: f.profiles[1])
        #expect(f.calls.filter { $0.hasPrefix("add ") }.count == 2)
    }

    @Test func aRemovedMachineIsForgottenByTheClient() async {
        let f = FakeMachines()
        f.machines = [ManagedMachine(id: "m-0", label: "box", isThisMac: false, target: "me@box")]
        let store = MachineStore(manager: f)
        await store.refresh()
        var asked: [String] = [], forgotten = 0
        store.forgetter = { key in asked.append(key); return { forgotten += 1 } }
        _ = await store.remove(store.machines[0], deleteRemoteFiles: false)
        #expect(asked == ["static:m-0"], "looked up before the removal")
        #expect(forgotten == 1)
        #expect(store.machines.isEmpty)
    }

    @Test func noHerdrMeansNoSection() async {
        let store = MachineStore(manager: FakeMachines())
        store.openAddMachine()
        await store.addFlow!.loadProfiles()
        #expect(store.addFlow!.profilesLoaded && store.addFlow!.profiles.isEmpty)
    }

    @Test func herdrsSshUriTargetsAreAccepted() {
        #expect(AddMachineFlow.targetProblem("ssh://me@box:2222") == nil)
        #expect(AddMachineFlow.targetProblem("ssh://") != nil)
        #expect(AddMachineFlow.targetProblem("ssh://a/b") != nil)
        #expect(AddMachineFlow.targetProblem("me@box") == nil)
    }
}
