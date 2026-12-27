import AppState
import Foundation
import YahuiKit

/// The live `ClientAPI`: YahuiKit's `YahuiClient` with its records mapped
/// to AppState's values. No state of its own besides the sidebar model.
public final class LiveClient: ClientAPI, @unchecked Sendable {
    public let client: YahuiClient
    private let sidebarModel: SidebarModel
    /// The hubs (gateway ids) this device may only read.
    private let readOnlyGateways: Set<String>

    /// Starts a client from invite text (a JSON array or one object per line).
    /// `platform`: sent in the hub hello (`apple-mac`, `apple-ios`).
    /// `latencyTracing`: Settings › Latency debug at the start; `coldStartMsAgo`: the process's age, for
    /// the first client of the process (its `app.cold_start` trace; `ProcessStart.coldStartMsAgo`).
    /// `groupsCachePath`: the Workspace Groups cache file (the last snapshot of every store, shown
    /// at the next start until the stores answer); nil keeps nothing. `accountUsageCachePath`: the
    /// newest account usage settings, so the assignments show before any machine answers. `keptPath`:
    /// what a start shows before the hubs answer (each hub's machines and their catalogs, 01.01 §6.5);
    /// nil keeps nothing.
    public init(invites: String, platform: String = "apple-mac", latencyTracing: Bool = false,
                coldStartMsAgo: UInt64? = nil, groupsCachePath: String? = nil, accountUsageCachePath: String? = nil,
                keptPath: String? = nil) throws {
        var config = defaultClientConfig()
        config.platform = platform
        config.latencyTracing = latencyTracing
        config.coldStartMsAgo = latencyTracing ? coldStartMsAgo : nil
        config.groupsCachePath = groupsCachePath
        config.accountUsageCachePath = accountUsageCachePath
        config.keptPath = keptPath
        client = try YahuiClient(invitesJson: invites, config: config)
        sidebarModel = client.sidebarModel()
        readOnlyGateways = InvitePermissions.readOnlyGateways(invites)
    }

    public func machineResources(machineId: String) async throws -> MachineResourceSample? {
        guard let json = try await client.machineResources(machineId: machineId) else { return nil }
        return try JSONDecoder().decode(MachineResourceSample.self, from: Data(json.utf8))
    }

    public func followedCommands() -> [String]? { client.followedCommands() }

    public func signals() -> AsyncStream<ClientSignal> {
        let client = self.client
        return AsyncStream { continuation in
            let events = Task.detached {
                for await e in client.eventSequence() {
                    switch e {
                    case .hubConnected, .hubDisconnected: continuation.yield(.hubs)
                    case .hubAddresses, .hubAdded, .hubRetired: continuation.yield(.hubCredentials)
                    case .machinesChanged: continuation.yield(.machines)
                    case .routeChanged(let m, _): continuation.yield(.route(machineId: m))
                    case .discoverySettled: continuation.yield(.discoverySettled)
                    case .lagged: continuation.yield(.lagged)
                    case let .commandResolved(m, c): continuation.yield(.commandResolved(machineId: m, record: LiveClient.record(c)))
                    case let .commandUnconfirmed(m, id, reason):
                        continuation.yield(.commandUnconfirmed(machineId: m, commandId: id, reason: reason))
                    case .usageChanged, .accountUsageChanged: continuation.yield(.usage)
                    case .groupsChanged: continuation.yield(.groups)
                    }
                }
                continuation.finish()
            }
            let catalogs = Task.detached {
                for await batch in client.catalogChangeSequence() {
                    continuation.yield(.catalogs(batch.map(\.machineId)))
                }
                continuation.finish()
            }
            continuation.onTermination = { _ in
                events.cancel()
                catalogs.cancel()
            }
        }
    }

    public func hubs() -> [HubInfo] {
        client.hubs().map { h in
            let name = client.hubInvite(index: h.index).map(\.hubName).flatMap { $0.isEmpty ? nil : $0 }
            return HubInfo(index: Int(h.index), gatewayId: h.gatewayId, connected: h.connected, lastError: h.lastError,
                           address: h.address, refusal: h.refusal, name: name, route: h.route.isEmpty ? nil : h.route)
        }
    }

    public func hubCredentials() -> String? {
        let all = client.hubInvites().map(Self.credentialObject)
        guard !all.isEmpty,
              let d = try? JSONSerialization.data(withJSONObject: all, options: [.sortedKeys, .withoutEscapingSlashes]) else { return nil }
        return String(decoding: d, as: UTF8.self)
    }

    public func renameThisDevice(hubIndex: Int, name: String) async throws {
        try await client.renameThisDevice(hub: UInt32(hubIndex), name: name)
    }

    public func recheckConnections() { client.networkChanged() }

    // Latency traces (protocol/latency-traces.md).
    public func setLatencyTracing(_ on: Bool) { client.setLatencyTracing(on: on) }
    public func setTraceDevice(platform: String, build: String, network: String?) {
        client.setTraceDevice(platform: platform, build: build, network: network)
    }
    public func traceBegin(_ action: String, startedMsAgo: UInt64) -> String? {
        client.traceBegin(action: action, startedMsAgo: startedMsAgo)
    }
    public func traceEvent(_ trace: String, _ what: String) { client.traceEvent(trace: trace, what: what) }
    public func traceEnd(_ trace: String, outcome: String, end: String?) { client.traceEnd(trace: trace, outcome: outcome, end: end) }
    public func traceConnect(_ trace: String) { client.traceConnect(trace: trace) }
    public func coldStartTrace() -> String? { client.coldStartTrace() }

    /// The credential as the vault keeps it (the library's JSON shape).
    public static func credentialJSON(_ i: Invite) -> String {
        let d = (try? JSONSerialization.data(withJSONObject: credentialObject(i), options: [.sortedKeys, .withoutEscapingSlashes])) ?? Data()
        return String(decoding: d, as: UTF8.self)
    }

    /// The library's own record shape, the relay included (`relay {u, t, i}`): a start with no
    /// direct route reaches the hub through it. Without it a relay set up after pairing was known
    /// only for the run that learned it (a cold start without Tailscale then had no route).
    public static func credentialObject(_ i: Invite) -> [String: Any] {
        var o: [String: Any] = ["gateway_id": i.gatewayId, "addresses": i.addresses, "cert_sha256": i.certSha256,
                                "device_id": i.deviceId, "device_key": i.deviceKey, "permission": i.permission,
                                "hub_name": i.hubName, "manager": i.manager]
        if !i.relayUrl.isEmpty { o["relay"] = ["u": i.relayUrl, "t": i.relayToken, "i": i.relayId] }
        return o
    }

    public func machines() -> [MachineInfo] {
        // Machine hubs added from a directory carry their manager's permission.
        let readOnly = readOnlyGateways.union(client.hubInvites().filter { $0.permission == "read" }.map(\.gatewayId))
        return client.machines().map { Self.machine($0, readOnlyGateways: readOnly) }
    }

    public func unresolvedMachines() -> [UnresolvedMachineInfo] {
        client.unresolvedMachines().map {
            UnresolvedMachineInfo(hubKey: $0.hubKey, label: $0.label, lastError: $0.lastError, activity: $0.activity,
                                  herdrName: $0.herdrName)
        }
    }

    public func discoverySettled() -> Bool { client.discoverySettled() }

    public func usage() -> [ProviderUsageInfo] {
        client.usage().map { p in
            ProviderUsageInfo(machineId: p.machineId, agentKind: p.agentKind, account: p.account,
                              windows: p.windows.map(Self.window), observedAt: UsageMeters.date(p.observedAt))
        }
    }

    /// A rate-limit window with its dates, its quota group and its period.
    static func window(_ w: RateLimitWindowRecord) -> RateLimitWindowInfo {
        RateLimitWindowInfo(window: w.window, usedPercent: w.usedPercent,
                            resetsAt: UsageMeters.date(w.resetsAt), observedAt: UsageMeters.date(w.observedAt),
                            group: w.group, groupName: w.groupName, period: w.periodS.map { TimeInterval($0) })
    }

    // MARK: - Account usage (protocol/account-usage.md)

    public func watchAccountUsage() { client.watchAccountUsage() }

    public func accountUsage() -> AccountUsageInfo {
        let r = client.accountUsage()
        return AccountUsageInfo(
            toolVersion: r.toolVersion,
            agents: r.agents.map { a in
                AgentAccountUsageInfo(
                    kind: a.kind, name: a.name,
                    assignment: a.assignment.map { UsageAssignmentInfo(agent: $0.agent, machineId: $0.machineId, intervalS: Int($0.intervalS)) },
                    reading: a.reading.map { g in
                        AgentUsageReadingInfo(status: g.status, attemptedAt: UsageMeters.date(g.attemptedAt),
                                              readAt: UsageMeters.date(g.readAt), message: g.message,
                                              accounts: g.accounts.map { UsageAccountInfo(label: $0.label, plan: $0.plan, windows: $0.windows.map(Self.window)) })
                    })
            },
            machines: r.machines.map { m in
                MachineUsageInfo(machineId: m.machineId, reachable: m.reachable,
                                 tool: UsageToolInfo(state: m.tool.state, version: m.tool.version, latest: m.tool.latest,
                                                     checkedAt: UsageMeters.date(m.tool.checkedAt),
                                                     errorCode: m.tool.errorCode, errorMessage: m.tool.errorMessage))
            },
            latestToolVersion: r.latestToolVersion,
            writable: r.writable)
    }

    public func accountUsageAssign(agent: String, machineId: String?, intervalS: Int?) throws {
        do {
            try client.accountUsageAssign(agent: agent, machineId: machineId, intervalS: intervalS.map { UInt32(clamping: $0) })
        } catch let e as AccountUsageWriteError { throw Self.accountUsageError(e) }
    }

    public func accountUsageSetToolVersion(_ version: String) throws {
        do { try client.accountUsageSetToolVersion(version: version) } catch let e as AccountUsageWriteError { throw Self.accountUsageError(e) }
    }

    public func accountUsageCheck() async throws -> Int {
        do { return Int(try await client.accountUsageCheck()) } catch let e as AccountUsageWriteError { throw Self.accountUsageError(e) }
    }

    static func accountUsageError(_ e: AccountUsageWriteError) -> AccountUsageError {
        switch e {
        case let .Failed(code, message, _): AccountUsageError(code: code, message: message)
        }
    }

    public func forgetMachine(_ machineId: String) { client.forgetMachine(machineId: machineId) }

    public func makeCatalogReader(machineId: String) -> AppState.CatalogReader? {
        let reader = client.catalogReader(machineId: machineId)
        return {
            switch reader.read() {
            case .unchanged: return .unchanged
            case .snapshot(let snapshot): return .snapshot(snapshot.map(Self.catalog))
            }
        }
    }

    public func catalog(machineId: String) -> CatalogSnapshot? { client.catalog(machineId: machineId).map(Self.catalog) }

    public func watchCatalog(machineId: String) { try? client.watchCatalog(machineId: machineId) }

    public func recentWorkspaces(own: [WorkspaceRef: Date], now: Date) -> Set<WorkspaceRef> {
        let ms = { (d: Date) in Int64((d.timeIntervalSince1970 * 1000).rounded()) }
        let visits = own.map { WorkspaceVisit(machineId: $0.key.machineId, workspaceId: $0.key.workspaceId, atMs: ms($0.value)) }
        return Set(client.recentWorkspaces(own: visits, nowMs: ms(now)).map { WorkspaceRef(machineId: $0.machineId, workspaceId: $0.workspaceId) })
    }

    public func search(_ query: String, preferences: SidebarPreferences, own: [WorkspaceRef: Date],
                       limit: Int?) -> [AppState.SearchHit] {
        client.search(query: query, prefs: Self.prefs(preferences), own: Self.visits(own),
                      limit: limit.map { UInt32(clamping: $0) }).map(Self.hit)
    }

    public func places(_ list: SearchList, preferences: SidebarPreferences, own: [WorkspaceRef: Date], now: Date,
                       current: WorkspaceRef?) -> SearchPlaces {
        let p = client.places(list: list == .recent ? .recent : .nearby, prefs: Self.prefs(preferences), own: Self.visits(own),
                              nowMs: Self.ms(now),
                              current: current.map { PlaceRef(machineId: $0.machineId, workspaceId: $0.workspaceId) })
        return SearchPlaces(lines: p.lines.map { SearchPlaceLine(hit: Self.hit($0.hit), depth: Int($0.depth)) },
                            current: p.current.map(Int.init))
    }

    static func ms(_ d: Date) -> Int64 { Int64((d.timeIntervalSince1970 * 1000).rounded()) }

    static func visits(_ own: [WorkspaceRef: Date]) -> [WorkspaceVisit] {
        own.map { WorkspaceVisit(machineId: $0.key.machineId, workspaceId: $0.key.workspaceId, atMs: ms($0.value)) }
    }

    static func hit(_ h: YahuiKit.SearchHit) -> AppState.SearchHit {
        let ranges = { (r: [YahuiKit.SearchRange]) in r.map { AppState.SearchRange(start: Int($0.start), length: Int($0.len)) } }
        let t = h.target
        return AppState.SearchHit(
            kind: kind(h.kind),
            segments: h.segments.map {
                SearchSegment(role: kind($0.role), text: $0.text, matched: ranges($0.matched),
                              extra: $0.extra.map { SearchExtra(text: $0.text, matched: ranges($0.matched)) })
            },
            markKind: h.mark?.kind, markState: h.mark?.state,
            target: SearchTarget(machineId: t.machineId, workspaceId: t.workspaceId, tabId: t.tabId, paneId: t.paneId,
                                 terminalId: t.terminalId, rowId: t.rowId),
            rows: h.rows)
    }

    static func kind(_ k: YahuiKit.SearchKind) -> AppState.SearchKind {
        switch k {
        case .project: .project
        case .machine: .machine
        case .group: .group
        case .workspace: .workspace
        case .tab: .tab
        case .pane: .pane
        case .terminal: .terminal
        case .agent: .agent
        }
    }

    public func workspaceShown(_ workspace: WorkspaceRef) {
        client.workspaceShown(machineId: workspace.machineId, workspaceId: workspace.workspaceId)
    }

    public func unwatchCatalog(machineId: String) { client.unwatchCatalog(machineId: machineId) }

    private static func prefs(_ preferences: SidebarPreferences) -> SidebarPrefs {
        SidebarPrefs(machineOrder: preferences.machineOrder, collapsed: preferences.collapsed,
                     homeFirst: preferences.homeFirst, groupHome: preferences.groupHome,
                     groupProjects: preferences.groupProjects)
    }

    public func sidebar(preferences: SidebarPreferences) -> SidebarTree {
        Self.tree(sidebarModel.update(prefs: Self.prefs(preferences)).sidebar)
    }

    public func makeSidebarReader() -> SidebarReader? {
        let cursor = client.sidebarModel()
        var first = true
        return { preferences in
            defer { first = false }
            switch cursor.refresh(prefs: Self.prefs(preferences), force: first) {
            case .snapshot(let tree): return .snapshot(Self.tree(tree))
            case .marks(let rows):
                return .marks(rows.map {
                    SidebarRead.Mark(index: Int($0.index), status: $0.status.map(Self.rowStatus),
                                     ownStatus: $0.ownStatus.map(Self.rowStatus),
                                     attention: Int($0.attention), ownAttention: Int($0.ownAttention),
                                     marks: $0.marks.map(Self.rowAgent), ownMarks: $0.ownMarks.map(Self.rowAgent))
                })
            }
        }
    }

    private static func tree(_ sidebar: Sidebar) -> SidebarTree {
        // (AppState has a `SidebarGroup` of its own: the record's type is left unnamed here.)
        let groups = sidebar.groups.map { g in
            SidebarGroupRow(id: g.id, groupId: g.groupId, storeMachineId: g.storeMachineId, name: g.name, editable: g.editable,
                            offline: g.offline, members: g.members.map(Self.row), closed: g.closed.map(Self.memberRef),
                            unavailable: Int(g.unavailable))
        }
        return SidebarTree(sharedProjects: sidebar.sharedProjects.map(Self.row),
                           machines: sidebar.machines.map(Self.row),
                           agents: sidebar.agents.map(Self.row),
                           agentGroups: sidebar.agentGroups.map(Self.agentGroup),
                           groups: groups, groupHome: sidebar.groupHome)
    }

    // MARK: - Workspace Groups (docs/01-overview/01.08-workspace-groups.md)

    // Each write goes to the group's store; none changes what is shown (the store's next
    // snapshot does, as `ClientSignal.groups`). Failures throw `GroupsError` with the reason code.

    public func groupsCreate(store: String, name: String, members: [GroupMemberRef]) async throws -> String {
        try await Self.groupsWrite { try await client.groupsCreate(store: store, name: name, members: members.map(Self.memberRecord)) }
    }

    public func groupsRename(store: String, groupId: String, name: String) async throws {
        try await Self.groupsWrite { try await client.groupsRename(store: store, groupId: groupId, name: name) }
    }

    public func groupsDelete(store: String, groupId: String) async throws {
        try await Self.groupsWrite { try await client.groupsDelete(store: store, groupId: groupId) }
    }

    public func groupsAddMember(store: String, groupId: String, member: GroupMemberRef) async throws {
        try await Self.groupsWrite { try await client.groupsAddMember(store: store, groupId: groupId, member: Self.memberRecord(member)) }
    }

    public func groupsRemoveMembers(store: String, groupId: String, members: [GroupMemberRef]) async throws {
        try await Self.groupsWrite {
            try await client.groupsRemoveMembers(store: store, groupId: groupId, members: members.map(Self.memberRecord))
        }
    }

    static func groupsWrite<T>(_ body: () async throws -> T) async throws -> T {
        do {
            return try await body()
        } catch let e as GroupsWriteError {
            throw groupsError(e)
        }
    }

    static func groupsError(_ e: GroupsWriteError) -> GroupsError {
        switch e {
        case let .Failed(code, message, _, limit, maximum):
            GroupsError(code: code, message: message, limit: limit, max: maximum.map { Int($0) })
        }
    }

    static func memberRecord(_ m: GroupMemberRef) -> GroupMemberRecord {
        GroupMemberRecord(machineId: m.machineId, workspaceId: m.workspaceId)
    }

    static func memberRef(_ m: GroupMemberRecord) -> GroupMemberRef {
        GroupMemberRef(machineId: m.machineId, workspaceId: m.workspaceId)
    }

    public func submit(machineId: String, kind: String, inputJSON: String, runtimeId: String?,
                       timeoutMs: UInt32) async throws -> SubmitOutcome {
        let r = try await client.submit(machineId: machineId, kind: kind, inputJson: inputJSON,
                                        runtime: runtimeId.map { RuntimeSelection.spec($0) } ?? .automatic, timeoutMs: timeoutMs,
                                        trace: TraceScope.id)
        let status: AppState.SubmitStatus = switch r.status {
        case .accepted: .accepted
        case .rejected: .rejected
        case .outcomeUnknown: .outcomeUnknown
        }
        var outcome = SubmitOutcome(commandId: r.commandId, status: status, errorCode: r.errorCode,
                                    errorMessage: r.errorMessage, resultJSON: r.command?.resultJson, tracked: r.tracked)
        outcome.errorReason = r.errorReason
        outcome.errorOverridable = r.errorOverridable
        outcome.errorDiagnosis = r.errorDiagnosis.map(LiveConversation.diagnosis)
        outcome.errorPlaced = r.errorPlaced
        outcome.errorConflict = r.errorConflict
        return outcome
    }

    public func worktrees(machineId: String, runtimeId: String, workspaceId: String) async throws -> [WorktreeEntry] {
        try await client.worktrees(machineId: machineId, runtimeId: runtimeId, workspaceId: workspaceId)
            .map { w in
                WorktreeEntry(path: w.path, branch: w.branch, workspaceId: w.workspaceId, isMain: w.isMain, detached: w.detached,
                              bare: w.bare, prunable: w.prunable, dirty: w.dirty, changes: w.changes.map(Int.init),
                              lastCommitAt: w.lastCommitAt.flatMap { ISO8601DateFormatter().date(from: $0)?.timeIntervalSince1970 })
            }
    }

    public func command(machineId: String, commandId: String) async throws -> CommandRecordInfo {
        Self.record(try await client.commandGet(machineId: machineId, commandId: commandId))
    }

    public func resolveCommand(machineId: String, commandId: String) async throws {
        _ = try await client.commandResolve(machineId: machineId, commandId: commandId, trace: TraceScope.id)
    }

    static func record(_ r: CommandRecord) -> CommandRecordInfo {
        let state: CommandRecordInfo.State = switch r.state {
        case .accepted: .accepted
        case .dispatching: .dispatching
        case .submitted: .submitted
        case .failed: .failed
        case .outcomeUnknown: .outcomeUnknown
        case .unknown(let w): .other(w)
        }
        var info = CommandRecordInfo(id: r.id, kind: r.kind, state: state, resultJSON: r.resultJson, errorCode: r.errorCode,
                                     errorMessage: r.errorMessage)
        info.workspaceId = r.workspaceId
        info.tabId = r.tabId
        info.paneId = r.paneId
        info.terminalId = r.terminalId
        info.errorReason = r.errorReason
        info.errorOverridable = r.errorOverridable
        info.errorDiagnosis = r.errorDiagnosis.map(LiveConversation.diagnosis)
        info.errorPlaced = r.errorPlaced
        info.errorConflict = r.errorConflict
        return info
    }

    public func openView(machineId: String, tabId: String, cols: UInt16, rows: UInt16, theme: TerminalThemeValue,
                         terminals: [String: TerminalCells]) async throws -> any TerminalViewHandle {
        try await openView(machineId: machineId, target: .tab(tabId: tabId), cols: cols, rows: rows, theme: theme, terminals: terminals)
    }

    public func openTerminalView(machineId: String, terminalId: String, cols: UInt16, rows: UInt16,
                                 theme: TerminalThemeValue) async throws -> any TerminalViewHandle {
        try await openView(machineId: machineId, target: .terminal(terminalId: terminalId), cols: cols, rows: rows, theme: theme, terminals: [:])
    }

    private func openView(machineId: String, target: ViewTarget, cols: UInt16, rows: UInt16, theme: TerminalThemeValue,
                          terminals: [String: TerminalCells]) async throws -> any TerminalViewHandle {
        do {
            let v = try await client.openView(machineId: machineId, target: target, cols: cols, rows: rows, theme: LiveView.theme(theme),
                                             timeoutMs: 20000, terminals: LiveView.sizes(terminals), trace: TraceScope.id)
            return LiveView(v)
        } catch let e as FfiError {
            // The code only: the plate words it (TabTerminalSession.openFailure).
            switch e {
            case let .Refused(code, _, _): throw ViewInputError.closed(code: code)
            case let .ViewClosed(code, _): throw ViewInputError.closed(code: code)
            case .NoRoute: throw ViewInputError.closed(code: "no_route")
            case .Disconnected: throw ViewInputError.closed(code: "unreachable")
            default: throw ViewInputError.other("\(e)")
            }
        }
    }

    public func shutdown() { client.shutdown() }

    // MARK: - Mapping

    static func word(_ l: LinkState) -> String {
        switch l {
        case .connecting: "connecting"
        case .online: "online"
        case .reconnecting: "reconnecting"
        case .attention: "attention"
        case .disabled: "disabled"
        case .unknown(let s): s
        }
    }

    static func machine(_ m: Machine) -> MachineInfo {
        machine(m, readOnlyGateways: [])
    }

    /// `readOnlyGateways`: the hubs whose invite has read permission only.
    static func machine(_ m: Machine, readOnlyGateways: Set<String>) -> MachineInfo {
        let routes = m.routes.filter { m.selectedHub == nil || $0.hub == m.selectedHub }.map(\.gatewayId)
        let readOnly = InvitePermissions.isReadOnly(routes: routes, readOnly: readOnlyGateways)
        return MachineInfo(id: m.id, label: m.label, reachable: m.reachable, link: m.link.map(word), needsUpgrade: m.needsUpgrade,
                           upgradeNotices: m.upgradeRequired.map { "\($0.protocol): \($0.tooOld.joined(separator: ", "))" },
                           readOnly: readOnly, hubKey: m.hubKey, activity: m.activity, lastError: m.lastError,
                           route: m.route.flatMap(MachineRouteKind.init(rawValue:)), routeAddress: m.routeAddress,
                           speaksGroups: m.protocols.contains { $0.name == "groups" }, hubIndex: m.selectedHub.map { Int($0) },
                           herdrName: m.herdrName, name: m.name, gatewayVersion: m.gatewayVersion,
                           tooOld: m.upgradeRequired.flatMap(\.tooOld).reduce(into: [String]()) { if !$0.contains($1) { $0.append($1) } })
    }

    static func backend(_ b: Backend) -> String {
        switch b {
        case .herdr: "herdr"
        case .herdrCore: "herdr-core"
        case .unknown(let s): s
        }
    }

    static func layout(_ n: LayoutNode) -> LayoutTree {
        switch n {
        case .leaf(let p): .pane(p)
        case let .split(axis, ratio, first, second, _):
            .split(axis == .vertical ? .vertical : .horizontal, ratio: ratio, first: layout(first), second: layout(second))
        }
    }

    /// The paths of the splits marked `continues` (`TabInfo.continuing`).
    static func continuing(_ n: LayoutNode, _ path: [SplitStep] = []) -> Set<[SplitStep]> {
        guard case let .split(_, _, first, second, continues) = n else { return [] }
        let own: Set<[SplitStep]> = continues ? [path] : []
        return own.union(continuing(first, path + [.first])).union(continuing(second, path + [.second]))
    }

    static func status(_ s: TerminalState) -> String {
        switch s {
        case .idle: "idle"
        case .working: "working"
        case .blocked: "blocked"
        case .done: "done"
        case .error: "error"
        case .unknown(let w): w
        }
    }

    static func reason(_ r: BlockReason) -> String {
        switch r {
        case .permission: "permission"
        case .question: "question"
        case .auth: "auth"
        case .unknown(let w): w
        }
    }

    static func catalog(_ c: Catalog) -> CatalogSnapshot {
        CatalogSnapshot(
            machineId: c.machineId, revision: c.revision, stale: c.stale,
            runtimes: c.runtimes.map { rt in
                var r = RuntimeInfo(id: rt.id, backend: backend(rt.backend), sessionName: rt.sessionName, epoch: rt.epoch,
                                    live: rt.freshness == .live, capabilities: rt.capabilities, backendVersion: rt.backendVersion)
                r.launchers = rt.launchers.map { LauncherInfo(agent: $0.agent, name: $0.name, yoloArgs: $0.yoloArgs) }
                r.ratioRange = rt.ratioRange.flatMap { $0.min <= $0.max ? $0.min...$0.max : nil }
                return r
            },
            workspaces: c.workspaces.map { w in
                var info = WorkspaceInfo(id: w.id, runtimeId: w.runtimeId, label: w.label, order: Int(w.order), tabIds: w.tabIds,
                                         activeTabId: w.activeTabId, branch: w.branch, checkoutPath: w.worktree?.checkoutPath,
                                         isLinkedWorktree: w.worktree?.isLinkedWorktree ?? false, repoKey: w.worktree?.repoKey)
                if let r = w.remoteUrl, !r.isEmpty { info.remoteURL = r }
                info.herdrAddress = w.herdrAddress
                info.shownAt = w.shownAt
                if let g = w.worktreeGroup {
                    info.parentWorkspaceId = g.parentWorkspaceId
                    info.groupMemberIds = g.memberWorkspaceIds
                    info.closesGroup = g.parentWorkspaceId == w.id && g.closeClosesGroup
                }
                return info
            },
            tabs: c.tabs.map { t in
                var info = TabInfo(id: t.id, workspaceId: t.workspaceId, runtimeId: t.runtimeId, label: t.label, order: Int(t.order),
                                   paneIds: t.paneIds, layout: t.layout.map(layout), zoomedPaneId: t.zoomedPaneId)
                info.continuing = t.layout.map { continuing($0) } ?? []
                info.herdrAddress = t.herdrAddress
                info.muted = t.muted
                return info
            },
            panes: c.panes.map { p in
                let content: PaneContentKind = switch p.content {
                case .terminal(let t): .terminal(t)
                case .other(let k): .other(k)
                case .unknown: .other("unknown")
                }
                var info = PaneInfo(id: p.id, runtimeId: p.runtimeId, workspaceId: p.workspaceId, tabId: p.tabId, title: p.title, content: content)
                info.herdrAddress = p.herdrAddress
                return info
            },
            terminals: c.terminals.map { t in
                var info = TerminalInfo(id: t.id, runtimeId: t.runtimeId, label: t.label, title: t.title, cwd: t.cwd, live: t.lifecycle == .live,
                                        agentKind: t.agent?.kind, agentName: t.agent?.name, status: t.status.map { status($0.state) },
                                        statusReason: t.status?.reason.map(reason), paneIds: t.placement.map(\.paneId))
                info.busy = t.busy
                info.labelSource = switch t.labelSource {
                case .title: .title
                case .name: .name
                case .agent: .agent
                case .folder: .folder
                case .empty: .empty
                }
                info.muted = t.muted
                info.alertsMuted = t.alertsMuted
                info.chatBinding = switch t.chatBinding {
                case let .bound(_, token, conversationId, agentKind, agentName, _, _, _):
                    .bound(conversationId: conversationId, token: token, agentKind: agentKind, agentName: agentName)
                case let .unavailable(_, reason, remedies):
                    .unavailable(reason: reason, remedies: remedies.map { ChatRemedy(kind: $0.kind, command: $0.command) })
                }
                if case let .bound(_, _, _, _, _, _, _, sessionId) = t.chatBinding { info.agentSessionId = sessionId }
                if let l = t.launch {
                    // The launcher's display name, from the terminal's runtime.
                    let name = c.runtimes.first { $0.id == t.runtimeId }?.launchers.first { $0.agent == l.agent }?.name
                    info.launch = TerminalLaunchInfo(id: l.id, agent: l.agent, name: name ?? L10n.agentName(l.agent),
                                                     state: .init(word: l.state), reason: l.reason, detail: l.detail,
                                                     isFinal: l.isFinal, json: l.json)
                }
                return info
            },
            home: c.home)

    }

    static func row(_ n: SidebarNode) -> SidebarRow {
        let kind: SidebarRowKind = switch n.kind {
        case .project: .project
        case .machine: .machine
        case .home: .home
        case .workspace: .workspace
        case .agent: .agent
        }
        return SidebarRow(
            id: n.id, kind: kind, title: n.title, subtitle: n.subtitle, machineId: n.machineId, runtimeId: n.runtimeId,
            workspaceId: n.workspaceId, terminalId: n.terminalId, backend: n.backend, reachable: n.reachable, stale: n.stale,
            upgradeRequired: n.upgradeRequired, linkedWorktree: n.linkedWorktree, attentionCount: Int(n.counts.attention),
            status: n.status.map(rowStatus), ownStatus: n.ownStatus.map(rowStatus), ownAttentionCount: Int(n.ownAttention),
            marks: n.marks.map(rowAgent), ownMarks: n.ownMarks.map(rowAgent), muted: n.muted,
            actions: n.actions.map { SidebarRowAction(kind: $0.kind, runtimeId: $0.runtimeId) },
            collapsed: n.collapsed, children: n.children.map(row), runtimes: n.runtimes.map(row), hue: n.hue.map(Int.init),
            remoteURL: n.kind == .project ? n.remoteUrl : nil, home: n.home, conversationTitle: n.conversationTitle)
    }

    static func agentGroup(_ g: SidebarAgentGroup) -> SidebarAgentGroupRow {
        // (AppState and the FFI both name a `SidebarAgentGroupKind`.)
        let kind: AppState.SidebarAgentGroupKind = switch g.group {
        case .active: .active
        case .done: .done
        case .idle: .idle
        }
        return SidebarAgentGroupRow(kind: kind, agents: g.agents)
    }

    static func rowStatus(_ s: SidebarStatus) -> SidebarRowStatus {
        SidebarRowStatus(state: s.state, reason: s.reason, attention: s.attention, terminalId: s.terminalId)
    }

    static func rowAgent(_ m: SidebarAgentMark) -> SidebarRowAgent {
        SidebarRowAgent(terminalId: m.terminalId, kind: m.kind, state: m.state, title: m.title)
    }
}

/// One open view behind `TerminalViewHandle`.
final class LiveView: TerminalViewHandle, @unchecked Sendable {
    let view: TerminalView

    init(_ view: TerminalView) { self.view = view }

    func describe() -> ViewDescription {
        let i = view.info()
        return ViewDescription(viewId: i.viewId, mode: i.mode == .rendered ? .rendered : .stream,
                               members: i.members.map(Self.member), recoveries: Int(i.recoveries),
                               visibility: i.visibility, readSelection: i.readSelection, terminalSizes: i.terminalSizes)
    }

    /// A view's theme for the library (its open's and its theme input's).
    static func theme(_ t: TerminalThemeValue) -> Theme {
        Theme(appearance: t.appearance, foreground: t.foreground, background: t.background, palette: t.palette)
    }

    /// Each terminal's own size for the library (in a stable order).
    static func sizes(_ t: [String: TerminalCells]) -> [TerminalSize] {
        t.sorted { $0.key < $1.key }.map { TerminalSize(terminalId: $0.key, cols: UInt16($0.value.cols), rows: UInt16($0.value.rows)) }
    }

    static func member(_ m: ViewMember) -> ViewMemberSize {
        ViewMemberSize(terminalId: m.terminalId, cols: m.cols.map(Int.init), rows: m.rows.map(Int.init))
    }

    func nextEvents() async -> [ViewEventValue]? {
        await view.nextEvents()?.map(Self.event)
    }

    func close() async { try? await view.close() }

    static func word(_ r: NotReadyReason) -> String {
        switch r {
        case .recovering: "recovering"
        case .reconnecting: "reconnecting"
        case .noFrame: "no_frame"
        case .backlog: "backlog"
        case .afterFailure: "after_failure"
        }
    }

    static func event(_ e: ViewEvent) -> ViewEventValue {
        switch e {
        case let .output(t, kind, cols, rows, _, data, topRow, contentRevision):
            return .output(terminalId: t, full: kind == .full, cols: cols.map(Int.init), rows: rows.map(Int.init), data: data,
                           topRow: topRow, contentRevision: contentRevision)
        case let .members(tab, ms):
            return .members(tabId: tab, members: ms.map(member))
        case let .reset(_, reopened):
            return .reset(reopened: reopened)
        case let .inputFailed(item, failure, message):
            let reason: InputFailureReason = switch failure {
            case .notReady(let r): .notReady(word(r))
            case .outcomeUnknown: .outcomeUnknown
            case .refused(let code, _): .refused(code: code)
            case .invalidInput: .invalid
            case .viewClosed(let code): .viewClosed(code: code)
            case .other: .other
            }
            return .inputFailed(item: item, reason: reason, message: message)
        case let .connection(connected, _):
            return .connection(connected: connected)
        case let .inputMode(terminalId, mouse, reportAll, sgrPixels):
            return .inputMode(terminalId: terminalId, mouse: mouse, reportAll: reportAll, sgrPixels: sgrPixels)
        case let .closed(code, message):
            return .closed(code: code, message: message)
        case let .clipboard(_, text):
            return .clipboard(text: text)
        default:
            return .other
        }
    }

    /// A refused input as this handle reports it.
    static func inputError(_ error: any Error) -> ViewInputError {
        guard let e = error as? FfiError else { return .other("\(error)") }
        switch e {
        case let .NotReady(reason, _): return .notReady(word(reason))
        case let .ViewClosed(code, _): return .closed(code: code)
        case let .InvalidInput(message): return .invalid(message)
        default: return .other("\(e)")
        }
    }

    private func run(_ body: () throws -> UInt64) throws(ViewInputError) -> UInt64 {
        do {
            return try body()
        } catch {
            throw Self.inputError(error)
        }
    }

    func enqueueKey(terminalId: String, key: SemanticKey) throws(ViewInputError) -> UInt64 {
        let phase: KeyPhase? = key.phase.map { $0 == .release ? .release : .press }
        let input = KeyInput(key: key.key, modifiers: key.modifiers, phase: phase, repeat: key.isRepeat, repeatCount: nil,
                             shiftedCodepoint: key.shiftedCodepoint, generatedText: key.generatedText,
                             tracksRelease: key.tracksRelease, physicalKeyId: key.physicalKeyId)
        return try run { try view.enqueueKey(terminalId: terminalId, key: input) }
    }

    func enqueueMouse(terminalId: String, mouse: SemanticMouse) throws(ViewInputError) -> UInt64 {
        let action: MouseAction = switch mouse.action {
        case .down: .down
        case .up: .up
        case .drag: .drag
        case .move: .move
        case .wheelUp: .wheelUp
        case .wheelDown: .wheelDown
        case .wheelLeft: .wheelLeft
        case .wheelRight: .wheelRight
        }
        let input = MouseInput(action: action, button: mouse.button, column: mouse.column, row: mouse.row,
                               modifiers: mouse.modifiers, lines: mouse.lines)
        return try run { try view.enqueueMouse(terminalId: terminalId, mouse: input) }
    }

    func enqueueText(terminalId: String, text: String) throws(ViewInputError) -> UInt64 {
        try run { try view.enqueueText(terminalId: terminalId, text: text) }
    }

    func enqueuePaste(terminalId: String, text: String) throws(ViewInputError) -> UInt64 {
        try run { try view.enqueuePaste(terminalId: terminalId, text: text) }
    }

    func enqueueBytes(terminalId: String, data: Data) throws(ViewInputError) -> UInt64 {
        try run { try view.enqueueBytes(terminalId: terminalId, data: data) }
    }

    func enqueueAutomatic(terminalId: String, data: Data) throws(ViewInputError) -> UInt64 {
        try run { try view.enqueueAutomatic(terminalId: terminalId, data: data) }
    }

    func enqueueFocus(_ focused: Bool, terminalId: String?) throws(ViewInputError) -> UInt64 {
        if let terminalId { return try run { try view.enqueueFocusTerminal(focused: focused, terminalId: terminalId) } }
        return try run { try view.enqueueFocus(focused: focused) }
    }

    func enqueueResize(cols: UInt16, rows: UInt16, terminals: [String: TerminalCells]) throws(ViewInputError) -> UInt64 {
        try run { try view.enqueueResize(cols: cols, rows: rows, terminals: Self.sizes(terminals)) }
    }

    func enqueueVisibility(_ visible: Bool) throws(ViewInputError) -> UInt64 {
        try run { try view.enqueueVisibility(visible: visible) }
    }

    func readSelection(terminalId: String, _ request: TerminalSelectionRequest) async -> String? {
        try? await view.readSelection(terminalId: terminalId,
                                      anchor: TerminalCell(row: request.anchor.row, col: request.anchor.col),
                                      cursor: TerminalCell(row: request.cursor.row, col: request.cursor.col),
                                      contentRevision: request.contentRevision)
    }

    func setTheme(_ theme: TerminalThemeValue) async throws(ViewInputError) {
        do {
            try await view.theme(theme: Self.theme(theme))
        } catch {
            throw Self.inputError(error)
        }
    }
}
