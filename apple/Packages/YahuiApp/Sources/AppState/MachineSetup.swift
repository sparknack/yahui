import Foundation
import Observation

// The Mac app's own machines: the app carries its hub, and the
// user adds this Mac (their Herdr's default session) and other machines
// over their own ssh. The work is done by the bundled gateway
// (`yahui-gateway machines …`, YahuiMac's GatewayMachines); these are the
// states the screens show, testable without it.

/// Something that went wrong, said plainly, and what to do about it.
public struct SetupProblem: Error, Equatable, Sendable {
    public var code: String
    public var message: String
    public var remedy: String

    public init(code: String, message: String, remedy: String = "") {
        self.code = code; self.message = message; self.remedy = remedy
    }
}

/// Whether this OS user's Herdr (its default session) is there.
public enum HerdrPresence: String, Equatable, Sendable {
    case running
    case notRunning = "not_running"
    case notInstalled = "not_installed"
}

/// A machine the user added.
public struct ManagedMachine: Equatable, Sendable, Identifiable {
    public var id: String
    public var label: String
    /// This Mac (the logged-in user's Herdr) rather than a machine over ssh.
    public var isThisMac: Bool
    /// `user@host` for a machine over ssh.
    public var target: String?
    /// Yahui's folder there (`~/.yahui`).
    public var installDir: String?

    public init(id: String, label: String, isThisMac: Bool, target: String? = nil, installDir: String? = nil) {
        self.id = id; self.label = label; self.isThisMac = isThisMac; self.target = target; self.installDir = installDir
    }

    /// The hub's key of the machine (`MachineInfo.hubKey`,
    /// `UnresolvedMachineInfo.hubKey`): the hub's list of the file the
    /// gateway keeps.
    public var hubKey: String { Self.hubKeyPrefix + id }

    static let hubKeyPrefix = "static:"

    /// Whether a hub key names an added machine (not another hub's own link).
    public static func isHubKey(_ key: String) -> Bool { key.hasPrefix(hubKeyPrefix) }
}

/// One step of adding a machine, as the gateway reports it.
public struct SetupProgress: Equatable, Sendable {
    public var step: String
    public var message: String
    public init(step: String, message: String) { self.step = step; self.message = message }
}

/// An ssh machine this Mac's Herdr has saved (`herdr machine list --json`,
/// read through the gateway's `machines herdr-profiles`): offered in Add
/// Machine with one click. A one-time import list, not a sync.
public struct HerdrProfile: Equatable, Sendable, Identifiable {
    public var id: String
    public var label: String
    public var target: String
    /// Herdr's session on the remote; Yahui supports `default` only.
    public var session: String
    /// Disabled in Herdr only means Herdr does not connect; still offered.
    public var enabledInHerdr: Bool

    public init(id: String, label: String, target: String, session: String, enabledInHerdr: Bool = true) {
        self.id = id; self.label = label; self.target = target; self.session = session; self.enabledInHerdr = enabledInHerdr
    }
}

/// What a Herdr profile's row offers.
public enum HerdrProfileState: Equatable, Sendable {
    case addable
    /// Being added now.
    case adding
    /// A machine with this ssh target is already in Yahui.
    case added
    /// Cannot be added, and why.
    case unsupported(String)
}

/// The app's machine management (the bundled gateway in the app, a fake in tests).
public protocol MachineManaging: AnyObject, Sendable {
    /// The ssh machines this Mac's Herdr has saved; empty without Herdr.
    func herdrProfiles() async -> [HerdrProfile]
    func herdrStatus() async -> Result<HerdrPresence, SetupProblem>
    func addThisMac() async -> Result<ManagedMachine, SetupProblem>
    func add(target: String, label: String?, progress: @escaping @Sendable (SetupProgress) -> Void) async -> Result<ManagedMachine, SetupProblem>
    func list() async -> Result<[ManagedMachine], SetupProblem>
    func rename(id: String, label: String) async -> Result<ManagedMachine, SetupProblem>
    /// The result is what to tell the user (where the remote files are).
    func remove(id: String, deleteRemoteFiles: Bool) async -> Result<String, SetupProblem>
}

/// How an added machine is doing, as the hub pushes it: from the machine
/// list when the machine is there, else from its link that has not reached
/// the machine yet (`unresolved`; a machine is listed only after its first
/// successful connection).
public enum MachineLinkStatus: Equatable, Sendable {
    case online
    case updating
    case connecting
    case down(String)

    public static func of(_ m: ManagedMachine, in machines: [MachineInfo], unresolved: [UnresolvedMachineInfo]) -> MachineLinkStatus {
        if let live = machines.first(where: { $0.hubKey == m.hubKey }) {
            if live.isUpdating { return .updating }
            if live.reachable { return .online }
            if let e = live.lastError, !e.isEmpty { return .down(e) }
            return .connecting
        }
        if let link = unresolved.first(where: { $0.hubKey == m.hubKey }) {
            if link.isUpdating { return .updating }
            if let e = link.lastError, !e.isEmpty { return .down(e) }
        }
        return .connecting
    }

    @MainActor public static func of(_ m: ManagedMachine, in c: ConnectionStore) -> MachineLinkStatus {
        of(m, in: c.machines, unresolved: c.unresolved)
    }

    public var text: String {
        switch self {
        case .online: L10n.t("addMachine.online")
        case .updating: L10n.t("machines.updating")
        case .connecting: L10n.t("addMachine.connecting")
        case .down(let e): L10n.t("machines.offlineReason", e)
        }
    }
}

/// What to tell the user about this Mac's Herdr.
public enum HerdrAdvice {
    public static func problem(_ p: HerdrPresence) -> SetupProblem? {
        switch p {
        case .running: nil
        case .notRunning: SetupProblem(code: "herdr_not_running", message: L10n.t("setup.herdr.notRunning"),
                                       remedy: L10n.t("setup.herdr.notRunningRemedy"))
        case .notInstalled: SetupProblem(code: "herdr_not_installed", message: L10n.t("setup.herdr.notInstalled"),
                                         remedy: L10n.t("setup.herdr.notInstalledRemedy"))
        }
    }
}

/// A machine's name as herdr-core gives it (`addr.rs` `clean_name` of the
/// host name before its first dot, `server.rs`): lowercase, every character
/// outside a-z 0-9 - _ . becomes `-`, leading non-alphanumerics dropped, at
/// most 32 characters; `local` when that is no valid name (empty, or shaped
/// like a terminal id such as `t7`).
public enum HerdrMachineName {
    /// The system's host name (`gethostname`), empty when unreadable.
    public static func hostName() -> String {
        var buf = [CChar](repeating: 0, count: 256)
        guard gethostname(&buf, buf.count) == 0 else { return "" }
        buf[buf.count - 1] = 0
        return String(cString: buf)
    }

    public static func clean(_ hostName: String) -> String {
        let short = hostName.split(separator: ".", maxSplits: 1, omittingEmptySubsequences: false).first ?? ""
        let mapped = short.unicodeScalars.map { u -> Character in
            switch u {
            case "A"..."Z": Character(Unicode.Scalar(u.value + 32)!)
            case "a"..."z", "0"..."9", "-", "_", ".": Character(u)
            default: "-"
            }
        }
        let name = String(mapped.drop(while: { !($0.isASCII && ($0.isLetter || $0.isNumber)) }).prefix(32))
        return isName(name) ? name : "local"
    }

    /// herdr-core's `check_name`: 1–32 of a-z 0-9 - _ . starting with a
    /// letter or digit, not shaped like a terminal id.
    static func isName(_ s: String) -> Bool {
        guard let first = s.first, first.isASCII, first.isLowercase || first.isNumber, s.count <= 32 else { return false }
        return !isTerminalId(s)
    }

    /// herdr-core's `id_shaped`: `t`, a digit 1–9, then only its id symbols.
    static func isTerminalId(_ s: String) -> Bool {
        let symbols = Set("0123456789bcdfghjkmnpqrstvwxyz")
        guard s.hasPrefix("t") else { return false }
        let rest = s.dropFirst()
        guard let d = rest.first, ("1"..."9").contains(d) else { return false }
        return rest.allSatisfy(symbols.contains)
    }
}

/// The machines the user added, and the actions on them.
@MainActor @Observable public final class MachineStore {
    @ObservationIgnored public let manager: any MachineManaging
    public private(set) var machines: [ManagedMachine] = []
    public private(set) var loaded = false
    /// The last list could not be read.
    public private(set) var problem: SetupProblem?
    /// What the last removal said (shown once).
    public var notice: String?
    /// A machine being removed or renamed (its row shows progress).
    public private(set) var busy: Set<String> = []
    /// The Add Machine sheet, while it is open.
    public var addFlow: AddMachineFlow?
    /// The first-launch flow, while it is shown.
    public var setup: SetupFlow?
    /// Asks before a machine is removed.
    public var removing: ManagedMachine?
    /// Set by the app model: for a hub key, what makes the client forget
    /// that live machine once it is removed (nil: not live).
    @ObservationIgnored public var forgetter: ((String) -> (() -> Void)?)?
    /// The added machines as the hub last listed them (hub key → label).
    @ObservationIgnored private var hubListed: [String: String]?

    /// This Mac's name in Herdr addresses: its host name as herdr-core
    /// names its machine (`HerdrMachineName.clean`).
    @ObservationIgnored public let thisMacHerdrName: String

    /// `hostName`: this Mac's host name (`gethostname`); tests pass one.
    public init(manager: any MachineManaging, hostName: String = HerdrMachineName.hostName()) {
        self.manager = manager
        thisMacHerdrName = HerdrMachineName.clean(hostName)
    }

    public var thisMac: ManagedMachine? { machines.first(where: \.isThisMac) }

    /// Labels of this Mac's Herdr's saved machines by ssh target (read with
    /// the machine list): a machine added from one keeps Herdr's name in its
    /// Herdr address, even when renamed in Yahui.
    public private(set) var herdrLabels: [String: String] = [:]

    /// Herdr's own name for the machine `m` (Copy Herdr Address): this Mac's
    /// host name as herdr-core names it (so an address sent to another
    /// machine still says where it points), the profile label for a machine
    /// Herdr has saved (what `herdr --machine` takes), nil otherwise.
    public func herdrName(_ m: ManagedMachine) -> String? {
        if m.isThisMac { return thisMacHerdrName }
        return m.target.flatMap { herdrLabels[$0] }
    }

    public func machine(hubKey: String?) -> ManagedMachine? {
        guard let hubKey else { return nil }
        return machines.first { $0.hubKey == hubKey }
    }

    /// Reads the list (and Herdr's saved machines) once: at launch, when
    /// Settings › Machines opens, after a change made here, and when the
    /// hub's list changed elsewhere (`hubListChanged`). Link states are not
    /// read here: the hub pushes them (`MachineLinkStatus`).
    public func refresh() async {
        switch await manager.list() {
        case .success(let m): machines = m; problem = nil
        case .failure(let p): problem = p
        }
        loaded = true
        var labels: [String: String] = [:]
        for p in await manager.herdrProfiles() { labels[p.target] = p.label }
        herdrLabels = labels
    }

    /// The hub's links changed (`machines.watch`, hub key → label of every
    /// link). When the added machines in it changed and no longer match the
    /// list read, the list was changed elsewhere (the gateway's `machines`
    /// commands in a terminal): it is read again, once per change of the
    /// hub's list, so an entry the hub does not list never makes it read in
    /// a loop. A change made here was read already and matches.
    public func hubListChanged(_ links: [String: String]) {
        let listed = links.filter { ManagedMachine.isHubKey($0.key) }
        guard listed != hubListed else { return }
        hubListed = listed
        let read = Dictionary(machines.map { ($0.hubKey, $0.label) }, uniquingKeysWith: { a, _ in a })
        guard loaded, listed != read else { return }
        Task { await refresh() }
    }

    public func openAddMachine() {
        addFlow = AddMachineFlow(store: self)
    }

    public func closeAddMachine() { addFlow = nil }

    /// Starts the first-launch flow.
    public func beginSetup() { setup = SetupFlow(store: self) }

    public func endSetup() { setup = nil }

    public func rename(_ m: ManagedMachine, to label: String) async -> SetupProblem? {
        busy.insert(m.id); defer { busy.remove(m.id) }
        switch await manager.rename(id: m.id, label: label) {
        case .success: await refresh(); return nil
        case .failure(let p): return p
        }
    }

    public func remove(_ m: ManagedMachine, deleteRemoteFiles: Bool) async -> SetupProblem? {
        busy.insert(m.id); defer { busy.remove(m.id) }
        removing = nil
        // The live machine is looked up before: once removed, the hub no longer names its key.
        let forget = forgetter?(m.hubKey)
        switch await manager.remove(id: m.id, deleteRemoteFiles: deleteRemoteFiles) {
        case .success(let message): forget?(); notice = message; await refresh(); return nil
        case .failure(let p): await refresh(); return p
        }
    }

    /// Adds this Mac; the problem when Herdr is not running or not there.
    public func addThisMac() async -> SetupProblem? {
        switch await manager.addThisMac() {
        case .success: await refresh(); return nil
        case .failure(let p): return p
        }
    }

    func added(_ m: ManagedMachine) {
        if !machines.contains(where: { $0.id == m.id }) { machines.append(m) }
    }
}

/// Add Machine: `user@host`, an optional name, then the gateway's steps.
@MainActor @Observable public final class AddMachineFlow: Identifiable {
    public enum Phase: Equatable, Sendable {
        case editing
        case working
        case added(ManagedMachine)
        case failed(SetupProblem)
    }

    public let id = UUID()
    public var target = ""
    /// Empty: the name defaults to the target.
    public var label = ""
    public private(set) var phase: Phase = .editing
    /// What the gateway reported so far (the latest last).
    public private(set) var steps: [SetupProgress] = []
    /// This Mac's Herdr's saved machines, read when the sheet opens and on
    /// Refresh (`loadProfiles`); empty: the section is not shown.
    public private(set) var profiles: [HerdrProfile] = []
    public private(set) var profilesLoaded = false
    /// The profile being added (its row shows progress).
    public private(set) var addingProfile: String?
    @ObservationIgnored private weak var store: MachineStore?

    public init(store: MachineStore) { self.store = store }

    /// Why Add is not possible yet, or nil.
    public var disabledReason: String? { Self.targetProblem(target) }

    static func targetProblem(_ target: String) -> String? {
        let t = target.trimmingCharacters(in: .whitespaces)
        if t.isEmpty { return L10n.t("addMachine.needTarget") }
        let rest = t.hasPrefix("ssh://") ? String(t.dropFirst(6)) : t
        if rest.isEmpty || rest.contains(" ") || rest.contains("/") || rest.hasPrefix("-") || rest.hasSuffix("@")
            || rest.filter({ $0 == "@" }).count > 1 {
            return L10n.t("addMachine.badTarget")
        }
        return nil
    }

    /// Reads Herdr's saved machines (once when the sheet opens; Refresh).
    public func loadProfiles() async {
        guard let store else { return }
        profiles = await store.manager.herdrProfiles()
        profilesLoaded = true
    }

    /// What a profile's row offers: added when Yahui already has a machine
    /// with its ssh target; only Herdr's default session can be added.
    public func state(of p: HerdrProfile) -> HerdrProfileState {
        if addingProfile == p.id { return .adding }
        let t = p.target.trimmingCharacters(in: .whitespaces)
        if store?.machines.contains(where: { !$0.isThisMac && $0.target == t }) == true { return .added }
        if p.session != "default" { return .unsupported(L10n.t("addMachine.herdr.otherSession", p.session)) }
        if Self.targetProblem(t) != nil { return .unsupported(L10n.t("addMachine.herdr.badTarget")) }
        return .addable
    }

    /// The profiles that can be added now.
    public var addableProfiles: [HerdrProfile] { profiles.filter { state(of: $0) == .addable } }

    /// Adds a Herdr profile: the same flow as a typed target (Herdr's ssh
    /// target, Herdr's label as the name). Also after an earlier add.
    public func add(profile p: HerdrProfile) async {
        guard state(of: p) == .addable, !isWorking else { return }
        if case .added = phase { phase = .editing }
        target = p.target.trimmingCharacters(in: .whitespaces)
        label = p.label.trimmingCharacters(in: .whitespaces)
        addingProfile = p.id
        defer { addingProfile = nil }
        await submit()
    }

    /// Adds every addable profile, one after another; stops at a failure
    /// (its problem is shown).
    public func addAll() async {
        for p in addableProfiles {
            await add(profile: p)
            if case .failed = phase { return }
        }
    }

    /// The name the machine gets.
    public var effectiveLabel: String {
        let l = label.trimmingCharacters(in: .whitespaces)
        return l.isEmpty ? target.trimmingCharacters(in: .whitespaces) : l
    }

    public var isWorking: Bool { phase == .working }

    public func submit() async {
        if case .added = phase { return }
        guard disabledReason == nil, !isWorking, let store else { return }
        phase = .working
        steps = []
        let t = target.trimmingCharacters(in: .whitespaces)
        let l = label.trimmingCharacters(in: .whitespaces)
        let r = await store.manager.add(target: t, label: l.isEmpty ? nil : l) { [weak self] p in
            Task { @MainActor in self?.steps.append(p) }
        }
        // Progress hops through the main actor; let what arrived land first.
        await Task.yield()
        switch r {
        case .success(let m):
            store.added(m)
            phase = .added(m)
            await store.refresh()
        case .failure(let p):
            phase = .failed(p)
        }
    }

    /// Back to the form after a failure (the entry is kept).
    public func edit() {
        if case .failed = phase { phase = .editing }
    }
}

/// The first launch: welcome → this Mac → another machine. Every step can
/// be skipped; afterwards the same actions are in the sidebar and Settings.
@MainActor @Observable public final class SetupFlow {
    public enum Page: Equatable, Sendable { case welcome, thisMac, another, finished }

    public enum ThisMac: Equatable, Sendable {
        /// Looking for Herdr.
        case checking
        /// Herdr runs; it can be added.
        case found
        /// Herdr is missing or stopped (what to do in the problem).
        case missing(SetupProblem)
        case adding
        case added
        case failed(SetupProblem)
    }

    public private(set) var page: Page = .welcome
    public private(set) var thisMac: ThisMac = .checking
    /// The Add Machine step (made when that page opens).
    public private(set) var add: AddMachineFlow?
    @ObservationIgnored private weak var store: MachineStore?

    public init(store: MachineStore) { self.store = store }

    /// Welcome → this Mac (Herdr is looked for at once).
    public func next() async {
        switch page {
        case .welcome:
            page = .thisMac
            await check()
        case .thisMac:
            openAnother()
        case .another, .finished:
            page = .finished
        }
    }

    /// Skips the current page without doing anything on it.
    public func skip() async {
        switch page {
        case .welcome, .another, .finished: page = .finished
        case .thisMac: openAnother()
        }
    }

    private func openAnother() {
        guard let store else { page = .finished; return }
        add = AddMachineFlow(store: store)
        page = .another
    }

    /// Looks for this Mac's Herdr (also "Check Again").
    public func check() async {
        guard let store else { return }
        if store.thisMac != nil { thisMac = .added; return }
        thisMac = .checking
        switch await store.manager.herdrStatus() {
        case .success(let p):
            if let problem = HerdrAdvice.problem(p) { thisMac = .missing(problem) } else { thisMac = .found }
        case .failure(let p):
            thisMac = .failed(p)
        }
    }

    public func addThisMac() async {
        guard let store, thisMac == .found || isFailed else { return }
        thisMac = .adding
        if let p = await store.addThisMac() {
            if p.code == "herdr_not_running" || p.code == "herdr_not_installed" {
                thisMac = .missing(p)
            } else {
                thisMac = .failed(p)
            }
        } else {
            thisMac = .added
        }
    }

    private var isFailed: Bool { if case .failed = thisMac { true } else { false } }

    public func finish() { page = .finished }
}
