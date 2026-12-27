import Foundation
@testable import AppState

/// A scripted ClientAPI: state the test sets, signals the test sends, and a
/// log of every call the stores make.
final class FakeClient: ClientAPI, @unchecked Sendable {
    let lock = NSLock()
    var hubList: [HubInfo] = [HubInfo(index: 0, gatewayId: "g1", connected: true)]
    var machineList: [MachineInfo] = []
    var unresolvedList: [UnresolvedMachineInfo] = []
    var settled = false
    var catalogs: [String: CatalogSnapshot] = [:]
    var tree = SidebarTree()
    var watched: Set<String> = []
    var calls: [String] = []
    var submits: [(machine: String, kind: String, input: String, runtime: String?)] = []
    var submitResult: (String) -> SubmitOutcome = { SubmitOutcome(commandId: "c-\($0)", status: .accepted) }
    var submitDelay: Duration = .zero
    var sidebarPrefs: [SidebarPreferences] = []
    private var continuation: AsyncStream<ClientSignal>.Continuation?
    private(set) var isShutdown = false

    func send(_ s: ClientSignal) { continuation?.yield(s) }

    func signals() -> AsyncStream<ClientSignal> {
        AsyncStream { c in lock.withLock { continuation = c } }
    }

    func hubs() -> [HubInfo] { lock.withLock { hubList } }
    func machines() -> [MachineInfo] { lock.withLock { machineList } }
    func unresolvedMachines() -> [UnresolvedMachineInfo] { lock.withLock { unresolvedList } }
    /// `usage()`, and how often it was read.
    var usageList: [ProviderUsageInfo] = []
    var usageReads = 0
    func usage() -> [ProviderUsageInfo] { lock.withLock { usageReads += 1; return usageList } }
    /// `accountUsage()`, the writes made (`assign agent machine interval`, `tool version`, `check`),
    /// and the error the next write throws.
    var accountUsageInfo = AccountUsageInfo.empty
    var accountUsageWrites: [String] = []
    var accountUsageFailure: AccountUsageError?
    var accountUsageWatched = false
    func watchAccountUsage() { lock.withLock { accountUsageWatched = true } }
    func accountUsage() -> AccountUsageInfo { lock.withLock { accountUsageInfo } }
    func accountUsageAssign(agent: String, machineId: String?, intervalS: Int?) throws {
        try lock.withLock {
            if let e = accountUsageFailure { throw e }
            accountUsageWrites.append("assign \(agent) \(machineId ?? "off") \(intervalS.map(String.init) ?? "-")")
        }
    }
    func accountUsageSetToolVersion(_ version: String) throws {
        try lock.withLock {
            if let e = accountUsageFailure { throw e }
            accountUsageWrites.append("tool \(version)")
        }
    }
    func accountUsageCheck() async throws -> Int {
        try lock.withLock {
            if let e = accountUsageFailure { throw e }
            accountUsageWrites.append("check")
            return 1
        }
    }
    func discoverySettled() -> Bool { lock.withLock { settled } }

    var catalogReads = 0
    func catalog(machineId: String) -> CatalogSnapshot? {
        lock.withLock { catalogReads += 1; return watched.contains(machineId) ? catalogs[machineId] : nil }
    }

    func watchCatalog(machineId: String) { lock.withLock { watched.insert(machineId); calls.append("watch \(machineId)") } }

    /// The machines' part of the Recent projection (the workspaces other devices showed), and each
    /// `workspaceShown` in order.
    var shownElsewhere: Set<WorkspaceRef> = []
    var shownCalls: [WorkspaceRef] = []
    func recentWorkspaces(own: [WorkspaceRef: Date], now: Date) -> Set<WorkspaceRef> {
        lock.withLock { shownElsewhere.union(own.filter { WorkspaceVisits.fresh($0.value, at: now) }.keys) }
    }
    func workspaceShown(_ workspace: WorkspaceRef) { lock.withLock { shownCalls.append(workspace) } }
    /// What `search` answers, and each query asked with its limit.
    var searchHits: [SearchHit] = []
    var searches: [(query: String, limit: Int?)] = []
    func search(_ query: String, preferences: SidebarPreferences, own: [WorkspaceRef: Date], limit: Int?) -> [SearchHit] {
        lock.withLock { searches.append((query, limit)); return searchHits }
    }
    /// What `places` answers per list, and each list asked with the current place.
    var placeLists: [SearchList: SearchPlaces] = [:]
    var placeCalls: [(list: SearchList, current: WorkspaceRef?)] = []
    func places(_ list: SearchList, preferences: SidebarPreferences, own: [WorkspaceRef: Date], now: Date,
                current: WorkspaceRef?) -> SearchPlaces {
        lock.withLock { placeCalls.append((list, current)); return placeLists[list] ?? SearchPlaces() }
    }
    func unwatchCatalog(machineId: String) { lock.withLock { watched.remove(machineId); calls.append("unwatch \(machineId)") } }

    func sidebar(preferences: SidebarPreferences) -> SidebarTree {
        lock.withLock {
            sidebarPrefs.append(preferences)
            var t = tree
            func mark(_ r: inout SidebarRow) {
                r.collapsed = preferences.collapsed.contains(r.id)
                for i in r.children.indices { mark(&r.children[i]) }
            }
            for i in t.machines.indices { mark(&t.machines[i]) }
            // machine order preference
            let order = preferences.machineOrder
            t.machines.sort { (order.firstIndex(of: $0.machineId ?? "") ?? Int.max) < (order.firstIndex(of: $1.machineId ?? "") ?? Int.max) }
            return t
        }
    }

    func submit(machineId: String, kind: String, inputJSON: String, runtimeId: String?, timeoutMs: UInt32) async throws -> SubmitOutcome {
        lock.withLock { submits.append((machineId, kind, inputJSON, runtimeId)); carried.append("\(kind) \(TraceScope.id ?? "-")") }
        if submitDelay != .zero { try await Task.sleep(for: submitDelay) }
        await withCheckedContinuation { (w: CheckedContinuation<Void, Never>) in
            let held: Bool = lock.withLock {
                guard holds.contains(kind) else { return false }
                waiters[kind, default: []].append(w)
                return true
            }
            if !held { w.resume() }
        }
        return submitResult(kind)
    }

    /// Kinds whose submit is not answered until `release` (what the app shows while the source has not answered).
    var holds: Set<String> = []
    private var waiters: [String: [CheckedContinuation<Void, Never>]] = [:]

    func release(_ kind: String) {
        let w = lock.withLock { holds.remove(kind); return waiters.removeValue(forKey: kind) ?? [] }
        for c in w { c.resume() }
    }

    var worktreeList: [WorktreeEntry] = []
    var worktreeReads: [String] = []
    func worktrees(machineId: String, runtimeId: String, workspaceId: String) async throws -> [WorktreeEntry] {
        lock.withLock { worktreeReads.append("\(machineId) \(runtimeId) \(workspaceId)") }
        return worktreeList
    }

    /// `followedCommands()`; nil: not known.
    var followed: [String]?
    func followedCommands() -> [String]? { lock.withLock { followed } }

    var records: [String: CommandRecordInfo] = [:]
    var recordReads: [String] = []
    func command(machineId: String, commandId: String) async throws -> CommandRecordInfo {
        lock.withLock {
            recordReads.append(commandId)
            return records[commandId] ?? CommandRecordInfo(id: commandId, kind: "", state: .dispatching)
        }
    }

    /// `command.resolve` calls, machine/command.
    var resolves: [String] = []
    func resolveCommand(machineId: String, commandId: String) async throws {
        lock.withLock { resolves.append("\(machineId)/\(commandId)"); carried.append("command.resolve \(TraceScope.id ?? "-")") }
    }

    func openView(machineId: String, tabId: String, cols: UInt16, rows: UInt16, theme: TerminalThemeValue, terminals: [String: TerminalCells]) async throws -> any TerminalViewHandle {
        lock.withLock { carried.append("view \(tabId) \(TraceScope.id ?? "-")") }
        throw ViewInputError.other("no views in this fake")
    }
    func openTerminalView(machineId: String, terminalId: String, cols: UInt16, rows: UInt16, theme: TerminalThemeValue) async throws -> any TerminalViewHandle {
        lock.withLock { carried.append("terminal view \(terminalId) \(TraceScope.id ?? "-")") }
        throw ViewInputError.other("no views in this fake")
    }

    /// The conversation `watchConversation` hands out (chat tests).
    var conversation: (any ConversationHandle)?
    func watchConversation(machineId: String, conversationId: String) throws -> any ConversationHandle {
        lock.withLock {
            carried.append("watch \(conversationId) \(TraceScope.id ?? "-")")
            onScreenLog.append("watch \(conversationId)")
        }
        guard let conversation else { throw ChatSendError(code: "not_supported", message: "no conversation in this fake") }
        return conversation
    }

    /// Each `setVisibleConversations` ("visible m1/conv-1 [m1/conv-2]", `-`: none focused) and each
    /// watch opened ("watch conv-1"), in order.
    var onScreenLog: [String] = []
    var visibleCalls: [String] { lock.withLock { onScreenLog.filter { $0.hasPrefix("visible ") } } }
    func setVisibleConversations(focused: PreloadTarget?, visible: [PreloadTarget]) {
        lock.withLock { onScreenLog.append("visible \(focused?.key ?? "-") [\(visible.map(\.key).joined(separator: ","))]") }
    }

    /// Reading places told (machine/conversation → place, anchor), as the client library keeps them.
    var places: [String: (place: String, anchor: String?)] = [:]
    func setReadingPlace(_ place: String, machineId: String, conversationId: String, anchor: String?) {
        lock.withLock { places["\(machineId)/\(conversationId)"] = (place, anchor) }
    }
    func readingPlace(machineId: String, conversationId: String) -> String? {
        lock.withLock { places["\(machineId)/\(conversationId)"]?.place }
    }

    func recheckConnections() { lock.withLock { calls.append("recheck") } }

    // Latency traces: the library's side played here. With `tracing` on, `traceBegin` hands out
    // `tr1`, `tr2`, …; `traceLog` holds every call in order ("begin tab.create tr1", "event tr1 shown",
    // "end tr1 done painted", "connect tr1", "tracing on"); `carried` the trace each request carried
    // ("tab.create tr1", "view t9 -", …: `-` none).
    var tracing = false
    var traceLog: [String] = []
    var carried: [String] = []
    var coldStart: String?
    var device: (String, String, String?)?
    private var traceCount = 0
    func setLatencyTracing(_ on: Bool) { lock.withLock { tracing = on; traceLog.append("tracing \(on ? "on" : "off")") } }
    func setTraceDevice(platform: String, build: String, network: String?) { lock.withLock { device = (platform, build, network) } }
    func traceBegin(_ action: String, startedMsAgo: UInt64) -> String? {
        lock.withLock {
            guard tracing else { return nil }
            traceCount += 1
            traceLog.append("begin \(action) tr\(traceCount)")
            return "tr\(traceCount)"
        }
    }
    func traceEvent(_ trace: String, _ what: String) { lock.withLock { traceLog.append("event \(trace) \(what)") } }
    func traceEnd(_ trace: String, outcome: String, end: String?) {
        lock.withLock { traceLog.append("end \(trace) \(outcome)" + (end.map { " " + $0 } ?? "")) }
    }
    func traceConnect(_ trace: String) { lock.withLock { traceLog.append("connect \(trace)") } }
    func coldStartTrace() -> String? { lock.withLock { coldStart } }
    /// The trace log without the switch's lines.
    var traces: [String] { lock.withLock { traceLog.filter { !$0.hasPrefix("tracing ") } } }

    // Workspace Groups: every write as "op store group args" in `groupCalls`; `groupError` refuses
    // the next ones. A write never changes `tree` (the store's snapshot does: the test sets it).
    var groupCalls: [String] = []
    var groupError: GroupsError?
    var newGroupId = "grp_new"
    private func groupWrite(_ call: String) throws {
        try lock.withLock {
            groupCalls.append(call)
            if let groupError { throw groupError }
        }
    }
    private static func refs(_ members: [GroupMemberRef]) -> String {
        members.map { "\($0.machineId)/\($0.workspaceId)" }.joined(separator: ",")
    }
    func groupsCreate(store: String, name: String, members: [GroupMemberRef]) async throws -> String {
        try groupWrite("create \(store) \(name) [\(Self.refs(members))]")
        return lock.withLock { newGroupId }
    }
    func groupsRename(store: String, groupId: String, name: String) async throws { try groupWrite("rename \(store) \(groupId) \(name)") }
    func groupsDelete(store: String, groupId: String) async throws { try groupWrite("delete \(store) \(groupId)") }
    func groupsAddMember(store: String, groupId: String, member: GroupMemberRef) async throws {
        try groupWrite("add \(store) \(groupId) [\(Self.refs([member]))]")
    }
    func groupsRemoveMembers(store: String, groupId: String, members: [GroupMemberRef]) async throws {
        try groupWrite("remove \(store) \(groupId) [\(Self.refs(members))]")
    }

    func shutdown() {
        lock.withLock { isShutdown = true }
        continuation?.finish()
    }
}

/// A two-workspace machine with one runtime.
enum Fixture {
    static let machine = MachineInfo(id: "m1", label: "mac", reachable: true, link: "online")
    static let runtime = RuntimeInfo(id: "r1", backend: "herdr", sessionName: "default", epoch: "e1", live: true,
                                     capabilities: ["tab.create", "tab.rename", "tab.move", "tab.close", "pane.split",
                                                    "pane.close", "layout.set_ratio", "worktree.create", "worktree.open",
                                                    "worktree.remove"])
    static let layout: LayoutTree = .split(.horizontal, ratio: 0.5, first: .pane("p1"), second: .pane("p2"))

    static func catalog(revision: String = "1", tabs extra: [TabInfo] = []) -> CatalogSnapshot {
        CatalogSnapshot(
            machineId: "m1", revision: revision, runtimes: [runtime],
            workspaces: [WorkspaceInfo(id: "w1", runtimeId: "r1", label: "alpha", order: 0, tabIds: ["t1", "t2"], activeTabId: "t2"),
                         WorkspaceInfo(id: "w2", runtimeId: "r1", label: "beta", order: 1, tabIds: ["t3"])],
            tabs: [TabInfo(id: "t1", workspaceId: "w1", runtimeId: "r1", label: "one", order: 0, paneIds: ["p1", "p2"], layout: layout),
                   TabInfo(id: "t2", workspaceId: "w1", runtimeId: "r1", label: "two", order: 1, paneIds: ["p3"], layout: .pane("p3")),
                   TabInfo(id: "t3", workspaceId: "w2", runtimeId: "r1", label: "three", order: 0, paneIds: ["p4"], layout: .pane("p4"))] + extra,
            panes: [PaneInfo(id: "p1", runtimeId: "r1", workspaceId: "w1", tabId: "t1", content: .terminal("x1")),
                    PaneInfo(id: "p2", runtimeId: "r1", workspaceId: "w1", tabId: "t1", content: .terminal("x2")),
                    PaneInfo(id: "p3", runtimeId: "r1", workspaceId: "w1", tabId: "t2", content: .terminal("x3")),
                    PaneInfo(id: "p4", runtimeId: "r1", workspaceId: "w2", tabId: "t3", content: .other("browser"))],
            terminals: [TerminalInfo(id: "x1", runtimeId: "r1", label: "shell", paneIds: ["p1"]),
                        TerminalInfo(id: "x2", runtimeId: "r1", label: "claude", agentKind: "claude", status: "blocked", paneIds: ["p2"]),
                        TerminalInfo(id: "x3", runtimeId: "r1", label: "shell", paneIds: ["p3"])])
    }

    static let tree = SidebarTree(
        machines: [SidebarRow(id: "n-m1", kind: .machine, title: "mac", machineId: "m1", children: [
            SidebarRow(id: "n-w1", kind: .workspace, title: "alpha", machineId: "m1", runtimeId: "r1", workspaceId: "w1", attentionCount: 1,
                       status: SidebarRowStatus(state: "blocked", attention: true, terminalId: "x2")),
            SidebarRow(id: "n-w2", kind: .workspace, title: "beta", machineId: "m1", runtimeId: "r1", workspaceId: "w2")
        ])],
        agents: [SidebarRow(id: "n-a2", kind: .agent, title: "claude", machineId: "m1", runtimeId: "r1", terminalId: "x2")])

    static func client() -> FakeClient {
        let c = FakeClient()
        c.machineList = [machine]
        c.settled = true
        c.catalogs = ["m1": catalog()]
        c.tree = tree
        return c
    }
}
