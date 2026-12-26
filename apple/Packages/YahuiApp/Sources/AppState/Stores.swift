import Foundation
import Observation

/// Hubs, machines and where the client stands overall.
@MainActor @Observable public final class ConnectionStore {
    public enum Phase: Equatable, Sendable {
        /// No invite to start from (pairing UI is out of scope: pass one on launch).
        case noInvite
        /// The invite could not be read or parsed.
        case failed(String)
        /// Connecting; discovery has not settled yet.
        case connecting
        /// Discovery settled: machines and routes exist from now on.
        case ready
    }

    public internal(set) var phase: Phase = .noInvite
    public internal(set) var hubs: [HubInfo] = []
    public internal(set) var machines: [MachineInfo] = []
    /// The links that never reached their source (not in `machines` yet).
    public internal(set) var unresolved: [UnresolvedMachineInfo] = []
    public internal(set) var discoverySettled = false
    /// The name this device last showed for each machine (machine id → name), kept on the device:
    /// a machine the hubs do not list now (after a relaunch with no hub reachable, or removed) is still
    /// named (`AppModel.machineName`). Written when a listed machine's name changes.
    @ObservationIgnored private var shownNames: [String: String]
    @ObservationIgnored private let storage: PreferenceStorage?

    /// `storage`: where the names shown last are kept (nil: not kept).
    public init(storage: PreferenceStorage? = nil) {
        self.storage = storage
        shownNames = storage?.load([String: String].self, forKey: PreferenceKey.machineNames) ?? [:]
    }

    public func machine(_ id: String) -> MachineInfo? { machines.first { $0.id == id } }

    /// The name this device showed last for a machine, also when no hub lists it now.
    public func lastShownName(_ id: String) -> String? { shownNames[id] }

    private func keepNames(_ machines: [MachineInfo]) {
        var names = shownNames
        for m in machines where !m.name.isEmpty { names[m.id] = m.name }
        guard names != shownNames else { return }
        shownNames = names
        storage?.save(names, forKey: PreferenceKey.machineNames)
    }

    /// Machines that need a newer hub, source or client.
    public var upgradeRequired: [MachineInfo] { machines.filter(\.needsUpgrade) }

    /// Every link the hubs list, by the hub's key, with its label: the
    /// listed machines and the links without a machine yet.
    public var hubLinks: [String: String] {
        var out: [String: String] = [:]
        for m in machines { if let k = m.hubKey { out[k] = m.label } }
        for u in unresolved { if let k = u.hubKey { out[k] = u.label } }
        return out
    }

    /// No hub is connected after discovery.
    public var allHubsDown: Bool { discoverySettled && !hubs.isEmpty && !hubs.contains(where: \.connected) }

    func refresh(from client: any ClientAPI) {
        let hubs = client.hubs(), machines = client.machines(), settled = client.discoverySettled()
        let unresolved = client.unresolvedMachines()
        if hubs != self.hubs { self.hubs = hubs }
        if machines != self.machines { self.machines = machines; keepNames(machines) }
        if unresolved != self.unresolved { self.unresolved = unresolved }
        if settled != discoverySettled { discoverySettled = settled }
        if case .connecting = phase, settled { phase = .ready }
    }
}

/// A live unplaced terminal's line the keyboard is on (`SidebarStore.terminalCursor`).
public struct SidebarTerminalCursor: Equatable, Sendable {
    public var line: String
    public var terminal: TerminalPeek

    public init(line: String, terminal: TerminalPeek) { self.line = line; self.terminal = terminal }
}

public typealias SidebarReader = @MainActor (SidebarPreferences) -> SidebarRead

public enum SidebarRead {
    case snapshot(SidebarTree)
    case marks([Mark])

    public struct Mark {
        public let index: Int
        public let status, ownStatus: SidebarRowStatus?
        public let attention, ownAttention: Int
        public let marks, ownMarks: [SidebarRowAgent]

        public init(index: Int, status: SidebarRowStatus?, ownStatus: SidebarRowStatus?, attention: Int, ownAttention: Int,
                    marks: [SidebarRowAgent] = [], ownMarks: [SidebarRowAgent] = []) {
            self.index = index
            self.status = status
            self.ownStatus = ownStatus
            self.attention = attention
            self.ownAttention = ownAttention
            self.marks = marks
            self.ownMarks = ownMarks
        }
    }
}

/// The sidebar projection of the client library, under the client's own
/// preferences (machine order, collapsed rows), which persist.
@MainActor @Observable public final class SidebarStore {
    public internal(set) var tree = SidebarTree()
    /// The tree with every row's status and attention cleared: it changes when rows come, go,
    /// move or are renamed, not when an agent's status does. The sidebar's list is drawn from it
    /// (each status change re-diffed the whole list in a performance run), its rows' marks from
    /// `status(_:)`.
    public private(set) var shape = SidebarTree()
    /// One row's status, attention and agent marks.
    @MainActor @Observable public final class RowStatus {
        public fileprivate(set) var status: SidebarRowStatus?
        public fileprivate(set) var attentionCount = 0
        public fileprivate(set) var ownStatus: SidebarRowStatus?
        public fileprivate(set) var ownAttentionCount = 0
        public fileprivate(set) var marks: [SidebarRowAgent] = []
        public fileprivate(set) var ownMarks: [SidebarRowAgent] = []
        init() {}
    }
    /// Made on first read or write, never removed (a view keeps observing the one it read).
    @ObservationIgnored private var statuses: [String: RowStatus] = [:]
    public private(set) var preferences: SidebarPreferences
    @ObservationIgnored private let storage: PreferenceStorage
    @ObservationIgnored weak var client: (any ClientAPI)? {
        didSet { reader = client?.makeSidebarReader() }
    }
    @ObservationIgnored private var reader: SidebarReader?
    /// Whether the projection's Workspace Groups are kept (`GroupEditing.offered`; tests of the
    /// group behaviour turn it on before the first refresh). Off: `tree` and `shape` have no group and
    /// no group home, and every entry point of the feature reads it.
    @ObservationIgnored public var groupsOffered = GroupEditing.offered

    public init(storage: PreferenceStorage) {
        self.storage = storage
        preferences = storage.load(SidebarPreferences.self, forKey: PreferenceKey.sidebar) ?? SidebarPreferences()
    }

    func refresh(from client: any ClientAPI) {
        let tree: SidebarTree
        switch reader?(preferences) ?? .snapshot(client.sidebar(preferences: preferences)) {
        case .snapshot(let snapshot):
            tree = groupsOffered ? snapshot : SidebarTree(sharedProjects: snapshot.sharedProjects, machines: snapshot.machines,
                                                          agents: snapshot.agents, agentGroups: snapshot.agentGroups)
        case .marks(let marks):
            apply(marks)
            return
        }
        guard tree != self.tree else { return }
        self.tree = tree
        let groups = tree.groups.map { g in
            var g = g
            g.members = g.members.map(Self.shape)
            return g
        }
        let shape = SidebarTree(sharedProjects: tree.sharedProjects.map(Self.shape), machines: tree.machines.map(Self.shape),
                                agents: tree.agents.map(Self.shape), agentGroups: tree.agentGroups, groups: groups,
                                groupHome: tree.groupHome)
        if shape != self.shape {
            self.shape = shape
            navigationRows = Set(shape.allRows.map(\.id))
            groupIDs = shape.groups.map(\.id)
        }
        // A machine's rows of its runtimes too (`SidebarRow.runtimes`).
        for row in tree.allRows.flatMap({ [$0] + $0.runtimes }) {
            publish(row)
        }
    }

    private func publish(_ row: SidebarRow) {
        let s = status(row.id)
        if s.status != row.status { s.status = row.status }
        if s.attentionCount != row.attentionCount { s.attentionCount = row.attentionCount }
        if s.ownStatus != row.ownStatus { s.ownStatus = row.ownStatus }
        if s.ownAttentionCount != row.ownAttentionCount { s.ownAttentionCount = row.ownAttentionCount }
        if s.marks != row.marks { s.marks = row.marks }
        if s.ownMarks != row.ownMarks { s.ownMarks = row.ownMarks }
    }

    /// Same order as SidebarModel.refresh. A group member can have the
    /// same id as a parent with rolled-up counts. Only the tree publishes
    /// marks by id, exactly as on a full snapshot.
    func apply(_ changes: [SidebarRead.Mark]) {
        guard !changes.isEmpty else { return }
        var remaining = changes[...]
        var index = 0
        func visit(_ rows: inout [SidebarRow], group: Bool = false) {
            for i in rows.indices {
                guard let next = remaining.first else { return }
                if next.index == index {
                    rows[i].status = next.status
                    rows[i].ownStatus = next.ownStatus
                    rows[i].attentionCount = next.attention
                    rows[i].ownAttentionCount = next.ownAttention
                    rows[i].marks = next.marks
                    rows[i].ownMarks = next.ownMarks
                    if !group { publish(rows[i]) }
                    remaining.removeFirst()
                }
                index += 1
                if !rows[i].runtimes.isEmpty { visit(&rows[i].runtimes, group: group) }
                if !rows[i].children.isEmpty { visit(&rows[i].children, group: group) }
            }
        }
        var updated = tree
        visit(&updated.sharedProjects)
        visit(&updated.machines)
        visit(&updated.agents)
        for i in updated.groups.indices where !remaining.isEmpty { visit(&updated.groups[i].members, group: true) }
        // Groups not kept: the marks left are their members' (they come last).
        assert(remaining.isEmpty || !groupsOffered)
        tree = updated
    }

    public private(set) var navigationRows: Set<String> = []
    public private(set) var groupIDs: [String] = []

    private static func shape(_ row: SidebarRow) -> SidebarRow {
        var r = row
        r.status = nil
        r.attentionCount = 0
        r.ownStatus = nil
        r.ownAttentionCount = 0
        r.marks = []
        r.ownMarks = []
        r.children = row.children.map(shape)
        r.runtimes = row.runtimes.map(shape)
        return r
    }

    /// A row's status and attention (observes that row's only).
    public func status(_ id: String) -> RowStatus {
        if let s = statuses[id] { return s }
        let s = RowStatus()
        statuses[id] = s
        return s
    }

    /// A row of `shape` with its status and attention.
    public func live(_ row: SidebarRow) -> SidebarRow {
        let s = status(row.id)
        var r = row
        r.status = s.status
        r.attentionCount = s.attentionCount
        r.ownStatus = s.ownStatus
        r.ownAttentionCount = s.ownAttentionCount
        r.marks = s.marks
        r.ownMarks = s.ownMarks
        return r
    }

    public func isCollapsed(_ id: String) -> Bool { preferences.collapsed.contains(id) }

    /// The Agents row of the pane the user is on, pinned to the group and place it had when the user arrived
    /// (`SidebarAgentGroups`); this window's only, never kept.
    public internal(set) var agentPin: SidebarAgentPin?

    /// Whether an Agents group is open: Idle starts folded, the others open; the fold store holds the groups the
    /// user flipped (`SidebarAgentGroups.isOpen`).
    public func isAgentGroupOpen(_ kind: SidebarAgentGroupKind) -> Bool {
        SidebarAgentGroups.isOpen(kind, flipped: Set(preferences.collapsed))
    }

    public func setAgentGroupOpen(_ kind: SidebarAgentGroupKind, _ open: Bool) {
        let id = SidebarAgentGroups.id(kind)
        guard open != isAgentGroupOpen(kind) else { return }
        if preferences.collapsed.contains(id) { preferences.collapsed.removeAll { $0 == id } } else { preferences.collapsed.append(id) }
        preferencesChanged()
    }

    /// "Unplaced" groups start collapsed; expanded ones live for the session.
    public private(set) var expandedUnplaced: Set<String> = []
    public func isExpandedUnplaced(_ id: String) -> Bool { expandedUnplaced.contains(id) }
    public func setExpandedUnplaced(_ id: String, _ expanded: Bool) {
        if expanded { expandedUnplaced.insert(id) } else { expandedUnplaced.remove(id) }
    }

    /// The keyboard's place on a live unplaced terminal's line (the arrow keys reach it), kept apart
    /// from the selection: selecting a line that is not a tree row would clear the workspace. Return
    /// shows its terminal (`AppModel.showPeekAtCursor`); a selected row clears it.
    public var terminalCursor: SidebarTerminalCursor?
    /// A row the window's list scrolls to once (a search hit shown in the sidebar, `AppModel.reveal`); the list
    /// clears it.
    public var reveal: String?

    public func setCollapsed(_ id: String, _ collapsed: Bool) {
        guard collapsed != isCollapsed(id) else { return }
        if collapsed { preferences.collapsed.append(id) } else { preferences.collapsed.removeAll { $0 == id } }
        preferencesChanged()
    }

    /// Moves a machine before another (nil: to the end) in the client's own order.
    public func moveMachine(_ id: String, before other: String?) {
        var order = preferences.machineOrder
        for row in tree.machines { if let m = row.machineId, !order.contains(m) { order.append(m) } }
        order.removeAll { $0 == id }
        if let other, let i = order.firstIndex(of: other) { order.insert(id, at: i) } else { order.append(id) }
        preferences.machineOrder = order
        preferencesChanged()
    }

    /// "Show Home first" (AppPreferences.showHomeFirst, which persists it): the
    /// projection puts each machine's Home group first, or in its normal place.
    public func setHomeFirst(_ on: Bool) {
        guard on != preferences.homeFirst else { return }
        preferences.homeFirst = on
        if let client { refresh(from: client) }
    }

    /// "Group matching projects across machines" (AppPreferences.groupProjects, which
    /// persists it): the projection lifts projects on several machines to Projects, or
    /// leaves every workspace under its machine.
    public func setGroupProjects(_ on: Bool) {
        guard on != preferences.groupProjects else { return }
        preferences.groupProjects = on
        if let client { refresh(from: client) }
    }

    /// Forgets collapsed ids whose rows no longer exist.
    public func pruneCollapsed() {
        let ids = Set(tree.allRows.map(\.id))
        // An Agents group's fold stays while the group is empty.
        let kept = preferences.collapsed.filter { ids.contains($0) || SidebarAgentGroups.isGroupId($0) }
        if kept != preferences.collapsed { preferences.collapsed = kept; preferencesChanged() }
    }

    /// Settings › Sidebar › Keep New Groups On: a machine, or nil for Automatic.
    public func setGroupHome(_ machineId: String?) {
        guard machineId != preferences.groupHome else { return }
        preferences.groupHome = machineId
        preferencesChanged()
    }

    private func preferencesChanged() {
        storage.save(preferences, forKey: PreferenceKey.sidebar)
        if let client { refresh(from: client) }
    }

    // MARK: Workspace Groups

    /// Where a failed group write says so (the model's toasts).
    @ObservationIgnored var toasts: ToastCenter?

    /// Makes a group on `tree.groupHome`; returns its id, or nil when it failed (a toast says why).
    /// The group shows when the store's snapshot arrives, not before.
    @discardableResult
    public func createGroup(name: String, members: [GroupMemberRef] = []) async -> String? {
        guard let client, let store = tree.groupHome else {
            toasts?.show(.error, L10n.t("toast.group.createFailed", name, L10n.t("group.reason.noStore")))
            return nil
        }
        do {
            return try await client.groupsCreate(store: store, name: name, members: members)
        } catch {
            failed("toast.group.createFailed", name, error)
            return nil
        }
    }

    @discardableResult
    public func renameGroup(_ group: SidebarGroupRow, to name: String) async -> Bool {
        await write("toast.group.renameFailed", group) { try await $0.groupsRename(store: group.storeMachineId, groupId: group.groupId, name: name) }
    }

    @discardableResult
    public func deleteGroup(_ group: SidebarGroupRow) async -> Bool {
        await write("toast.group.deleteFailed", group) { try await $0.groupsDelete(store: group.storeMachineId, groupId: group.groupId) }
    }

    @discardableResult
    public func addToGroup(_ group: SidebarGroupRow, _ member: GroupMemberRef) async -> Bool {
        await write("toast.group.addFailed", group) {
            try await $0.groupsAddMember(store: group.storeMachineId, groupId: group.groupId, member: member)
        }
    }

    @discardableResult
    public func removeFromGroup(_ group: SidebarGroupRow, _ members: [GroupMemberRef]) async -> Bool {
        guard !members.isEmpty else { return true }
        return await write("toast.group.removeFailed", group) {
            try await $0.groupsRemoveMembers(store: group.storeMachineId, groupId: group.groupId, members: members)
        }
    }

    /// Remove Closed Workspaces: every closed member in one change.
    @discardableResult
    public func removeClosed(from group: SidebarGroupRow) async -> Bool { await removeFromGroup(group, group.closed) }

    private func write(_ key: String, _ group: SidebarGroupRow, _ body: (any ClientAPI) async throws -> Void) async -> Bool {
        guard let client else { return false }
        do {
            try await body(client)
            return true
        } catch {
            failed(key, group.name, error)
            return false
        }
    }

    private func failed(_ key: String, _ name: String, _ error: any Error) {
        let e = error as? GroupsError ?? GroupsError(code: "failed", message: "\(error)")
        toasts?.show(.error, L10n.t(key, name, Self.reasonText(e)), details: "\(key) \(e.code)")
    }

    /// The sentence part that says why a group write failed.
    public nonisolated static func reasonText(_ e: GroupsError) -> String {
        switch e.code {
        case "group_not_found": L10n.t("group.reason.notFound")
        case "group_exists": L10n.t("group.reason.exists")
        case "invalid_name": L10n.t("group.reason.invalidName")
        case "resource_limit":
            e.limit == "members" ? L10n.t("group.reason.tooManyMembers", e.max ?? 1000) : L10n.t("group.reason.tooManyGroups", e.max ?? 64)
        case "forbidden": L10n.t("group.reason.readOnly")
        case "no_route", "runtime_offline": L10n.t("group.reason.offline")
        case "protocol_unavailable": L10n.t("group.reason.needsUpgrade")
        default: e.message.isEmpty ? e.code : e.message
        }
    }
}

public enum CatalogUpdate { case unchanged, snapshot(CatalogSnapshot?) }
public typealias CatalogReader = @MainActor () -> CatalogUpdate

/// Catalog values of the machines the window shows; watches only those.
///
/// Each machine's catalog is observed on its own: a view that reads one
/// machine (`catalog(_:)` and the lookups below) is invalidated only when that
/// machine's catalog changes, not when another machine's agent changes status.
/// `catalogs` (all of them) is observed as a whole.
@MainActor @Observable public final class CatalogStore {
    /// Build only for machines whose Home rows are read. A terminal may
    /// appear in several panes. Keep their catalog order for agent priority.
    private struct HomeIndex {
        var panes: [String: [(Int, TerminalInfo)]] = [:]
        var counts: [String: Int] = [:]
        init(_ catalog: CatalogSnapshot) {
            let terminals = Dictionary(catalog.terminals.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
            for (i, p) in catalog.panes.enumerated() {
                if let t = p.terminalId.flatMap({ terminals[$0] }) {
                    panes[p.workspaceId, default: []].append((i, t))
                }
            }
            for tab in catalog.tabs { counts[tab.workspaceId, default: 0] += 1 }
        }
    }

    @ObservationIgnored private var indexes: [String: HomeIndex] = [:]
    private func index(_ machine: String) -> HomeIndex? {
        guard let c = catalog(machine) else { return nil }
        if let index = indexes[machine] { return index }
        let index = HomeIndex(c)
        indexes[machine] = index
        return index
    }

    public func placedTerminals(_ machine: String, workspaces: Set<String>) -> [TerminalInfo] {
        guard !workspaces.isEmpty, let index = index(machine) else { return [] }
        if workspaces.count == 1, let id = workspaces.first { return index.panes[id]?.map(\.1) ?? [] }
        return workspaces.flatMap { index.panes[$0] ?? [] }.sorted { $0.0 < $1.0 }.map(\.1)
    }

    public func tabCount(_ ref: WorkspaceRef) -> Int { index(ref.machineId)?.counts[ref.workspaceId] ?? 0 }

    public private(set) var navigationRevision = 0
    @ObservationIgnored private var readers: [String: CatalogReader] = [:]
    /// One machine's catalog (nil: none yet, or no longer watched).
    @MainActor @Observable final class Entry {
        var value: CatalogSnapshot?
        // What the sidebar reads, each set only when it changes (not with every status change).
        var unplaced: [String?: [TerminalInfo]] = [:]
        var runtimes: [RuntimeInfo] = []
        var agentKinds: [String: String] = [:]
        var conversations: [String: String] = [:]
        var attention: [String: TerminalInfo.Attention] = [:]
        var remoteURLs: [String: String] = [:]
        /// Workspaces whose Move Up / Move Down are not hidden (they can be dragged).
        var movable: Set<String> = []
        /// When each workspace was last shown on any device (`shown_at`), by workspace.
        var shown: [String: String] = [:]
        init() {}

        func derive() {
            let c = value
            // Live terminals only: a terminal that has finished is listed nowhere, as a pane whose terminal
            // exits is closed. Each by label as Finder compares names, then by id.
            let list = (c.map { c in
                c.terminals.filter { $0.live && $0.unplaced && (c.runtime($0.runtimeId)?.supports("terminal.unplace") ?? false) }
            } ?? []).sorted { a, b in
                let order = a.label.localizedStandardCompare(b.label)
                return order == .orderedSame ? a.id < b.id : order == .orderedAscending
            }
            let unplaced = Dictionary(grouping: list, by: \.workspaceId)
            if unplaced != self.unplaced { self.unplaced = unplaced }
            let runtimes = c?.runtimes ?? []
            if runtimes != self.runtimes { self.runtimes = runtimes }
            var kinds: [String: String] = [:]
            // An agent being started has its launcher's mark from the start.
            for t in c?.terminals ?? [] { if let k = t.agentKind ?? t.launch?.agent { kinds[t.id] = k } }
            if kinds != agentKinds { agentKinds = kinds }
            var convs: [String: String] = [:]
            let panes = Set(c?.panes.map(\.id) ?? [])
            var eligible: [String: TerminalInfo.Attention] = [:]
            for t in c?.terminals ?? [] {
                if let conv = t.chatBinding?.conversationId { convs[t.id] = conv }
                // Match the list's first-pane rule even while a catalog is incomplete.
                if !t.alertsMuted, let first = t.paneIds.first, panes.contains(first) {
                    eligible[t.id] = TerminalInfo.Attention(t)
                }
            }
            if eligible != attention { attention = eligible }
            if convs != conversations { conversations = convs }
            var remotes: [String: String] = [:]
            for w in c?.workspaces ?? [] { if let r = w.remoteURL { remotes[w.id] = r } }
            if remotes != remoteURLs { remoteURLs = remotes }
            var shown: [String: String] = [:]
            for w in c?.workspaces ?? [] { if let t = w.shownAt { shown[w.id] = t } }
            if shown != self.shown { self.shown = shown }
            let movable = Set((c?.workspaces ?? []).filter { w in
                // `AppModel.canMoveWorkspace(_:up:) != .hidden`: not a linked worktree, and its
                // runtime moves workspaces (groups with `workspace.move:group`).
                let inGroup = w.groupMemberIds.map { w.parentWorkspaceId != w.id || !$0.isEmpty } ?? false
                return !w.isLinkedWorktree && c?.runtime(w.runtimeId)?.supports(inGroup ? "workspace.move:group" : "workspace.move") == true
            }.map(\.id))
            if movable != self.movable { self.movable = movable }
        }
    }

    /// Entries are made on first read or write and never removed (a machine's
    /// entry stays observable while it has no catalog).
    @ObservationIgnored private var entries: [String: Entry] = [:]
    /// The machines that have a catalog: observed only when it changes.
    private var present: Set<String> = []
    public private(set) var watched: Set<String> = []
    @ObservationIgnored weak var client: (any ClientAPI)? {
        didSet { readers.removeAll() }
    }

    public init() {}

    private func entry(_ machineId: String) -> Entry {
        if let e = entries[machineId] { return e }
        let e = Entry()
        entries[machineId] = e
        return e
    }

    /// Every catalog, by machine (observes all of them).
    public var catalogs: [String: CatalogSnapshot] {
        var out: [String: CatalogSnapshot] = [:]
        for m in present { out[m] = entry(m).value }
        return out
    }

    private func set(_ machineId: String, _ value: CatalogSnapshot?) {
        let e = entry(machineId)
        guard e.value != value else { return }
        if e.value?.stale != value?.stale || e.value?.workspaces.map(\.id) != value?.workspaces.map(\.id)
            || e.value?.tabs.map(\.workspaceId) != value?.tabs.map(\.workspaceId) {
            navigationRevision &+= 1
        }
        indexes[machineId] = nil
        e.value = value
        e.derive()
        updateHerdrAddresses { $0.setCatalog(machineId, value) }
        if (value != nil) != present.contains(machineId) {
            if value != nil { present.insert(machineId) } else { present.remove(machineId) }
        }
    }

    /// Every pane address of these catalogs, kept with them (not observed: read it when needed).
    @ObservationIgnored public private(set) var herdrAddresses = HerdrAddressIndex()
    /// `herdrAddresses.generation`, observed: it changes only when the set of addresses does.
    public private(set) var herdrAddressGeneration = 0

    private func updateHerdrAddresses(_ change: (inout HerdrAddressIndex) -> Void) {
        change(&herdrAddresses)
        if herdrAddresses.generation != herdrAddressGeneration { herdrAddressGeneration = herdrAddresses.generation }
    }

    /// The machines as Herdr addresses name them.
    func setHerdrMachines(_ machines: [MachineInfo]) {
        updateHerdrAddresses { $0.setMachines(machines.map { HerdrAddressMachine(id: $0.id, label: $0.label, herdrName: $0.herdrName) }) }
    }

    /// Watch exactly these machines (those the sidebar displays).
    func setDisplayed(_ machineIds: Set<String>) -> Bool {
        guard let client, machineIds != watched else { return false }
        for m in machineIds.subtracting(watched) { client.watchCatalog(machineId: m) }
        for m in watched.subtracting(machineIds) {
            readers[m] = nil
            client.unwatchCatalog(machineId: m)
            set(m, nil)
        }
        watched = machineIds
        navigationRevision &+= 1
        return true
    }

    func refresh(_ machineIds: some Sequence<String>, from client: any ClientAPI) {
        for m in machineIds where watched.contains(m) {
            if readers[m] == nil { readers[m] = client.makeCatalogReader(machineId: m) }
            switch readers[m]?() ?? .snapshot(client.catalog(machineId: m)) {
            case .unchanged: continue
            case .snapshot(let value): set(m, value)
            }
        }
    }

    public func catalog(_ machineId: String) -> CatalogSnapshot? { entry(machineId).value }

    /// A machine's live unplaced terminals whose runtime can unplace, by workspace (nil: none).
    /// Worked out once per catalog, not once per sidebar row, and observed apart from the
    /// catalog: a status change elsewhere on the machine does not invalidate its readers.
    public func unplacedTerminals(_ machineId: String) -> [String?: [TerminalInfo]] { entry(machineId).unplaced }

    /// Whether a workspace's Move Up / Move Down are offered at all, i.e. it can be dragged
    /// (observed apart from the rest of its catalog: not invalidated by a status change).
    public func isMovable(_ ref: WorkspaceRef) -> Bool { entry(ref.machineId).movable.contains(ref.workspaceId) }

    /// A machine's runtimes (observed apart from the rest of its catalog).
    public func runtimes(_ machineId: String) -> [RuntimeInfo] { entry(machineId).runtimes }

    /// When each of a machine's workspaces was last shown on any device, by workspace (observed apart
    /// from the rest of its catalog: only a new time invalidates its readers, such as Recent).
    public func shownTimes(_ machineId: String) -> [String: String] { entry(machineId).shown }

    /// A terminal's agent (observed apart from the rest of its catalog).
    public func agentKind(_ machineId: String, _ terminalId: String) -> String? { entry(machineId).agentKinds[terminalId] }

    /// The conversation a terminal's agent is bound to (observed apart from the rest of its catalog).
    public func conversationId(_ machineId: String, _ terminalId: String) -> String? { entry(machineId).conversations[terminalId] }

    func attention(_ machineId: String, _ terminalId: String) -> TerminalInfo.Attention? {
        entry(machineId).attention[terminalId]
    }

    /// A workspace's repository remote (observed apart from the rest of its catalog).
    public func remoteURL(_ ref: WorkspaceRef) -> String? { entry(ref.machineId).remoteURLs[ref.workspaceId] }

    public func workspace(_ ref: WorkspaceRef) -> WorkspaceInfo? { catalog(ref.machineId)?.workspace(ref.workspaceId) }

    public func tabs(_ ref: WorkspaceRef) -> [TabInfo] { catalog(ref.machineId)?.tabs(of: ref.workspaceId) ?? [] }

    public func tab(machineId: String, tabId: String) -> TabInfo? { catalog(machineId)?.tab(tabId) }

    public func runtime(machineId: String, runtimeId: String) -> RuntimeInfo? {
        catalog(machineId)?.runtime(runtimeId)
    }
}
