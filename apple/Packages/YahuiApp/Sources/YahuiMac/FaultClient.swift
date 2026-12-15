#if DEBUG
import AppState
import Foundation

/// The GUI walkthrough's fault injection (debug builds
/// with `--control` only): wraps the live client and, for the next `count`
/// submits of a command kind, answers as the server might —
/// - `pending`: the real submit runs in the background; the answer is
///   "no final state in time" at once, and `command.get` reports
///   `dispatching` until the real submit finished, then its real outcome;
/// - `unknown`: the real submit runs, the answer is `outcome_unknown`;
/// - `unknown_noop`: nothing is sent, the answer is `outcome_unknown`;
/// - `reject:CODE`: nothing is sent, the answer is a refusal with CODE.
final class FaultClient: ClientAPI, @unchecked Sendable {
    let base: any ClientAPI
    private let lock = NSLock()
    private var faults: [String: (mode: String, count: Int)] = [:]
    private var background: [String: SubmitOutcome?] = [:]
    private var next = 1
    /// The media streams opened through it (`viewer_media`).
    let streams = StreamTally()

    init(_ base: any ClientAPI) { self.base = base }

    func inject(kind: String, mode: String, count: Int) {
        lock.withLock { faults[kind] = count > 0 ? (mode, count) : nil }
    }

    private func take(_ kind: String) -> String? {
        lock.withLock {
            guard let f = faults[kind] else { return nil }
            faults[kind] = f.count > 1 ? (f.mode, f.count - 1) : nil
            return f.mode
        }
    }

    func submit(machineId: String, kind: String, inputJSON: String, runtimeId: String?, timeoutMs: UInt32) async throws -> SubmitOutcome {
        guard let mode = take(kind) else {
            return try await base.submit(machineId: machineId, kind: kind, inputJSON: inputJSON, runtimeId: runtimeId, timeoutMs: timeoutMs)
        }
        switch mode {
        case "pending":
            let id: String = lock.withLock { defer { next += 1 }; return "fault-\(next)" }
            lock.withLock { background[id] = .some(nil) }
            let base = self.base
            Task.detached { [weak self] in
                // Past the dialog's timeout, then the real command.
                try? await Task.sleep(for: .seconds(3))
                let r = try? await base.submit(machineId: machineId, kind: kind, inputJSON: inputJSON, runtimeId: runtimeId, timeoutMs: 30000)
                self?.lock.withLock { self?.background[id] = .some(r ?? SubmitOutcome(commandId: id, status: .rejected, errorCode: "local")) }
            }
            try await Task.sleep(for: .milliseconds(Int(timeoutMs)))
            return SubmitOutcome(commandId: id, status: .outcomeUnknown, errorCode: "timeout", errorMessage: "no final state in time")
        case "unknown":
            let r = try await base.submit(machineId: machineId, kind: kind, inputJSON: inputJSON, runtimeId: runtimeId, timeoutMs: timeoutMs)
            return SubmitOutcome(commandId: r.commandId, status: .outcomeUnknown, errorCode: "outcome_unknown", resultJSON: r.resultJSON)
        case "unknown_noop":
            return SubmitOutcome(commandId: "fault-noop", status: .outcomeUnknown, errorCode: "outcome_unknown")
        default:
            let code = mode.hasPrefix("reject:") ? String(mode.dropFirst(7)) : "rejected"
            return SubmitOutcome(commandId: "fault-reject", status: .rejected, errorCode: code, errorMessage: nil)
        }
    }

    func command(machineId: String, commandId: String) async throws -> CommandRecordInfo {
        let held: SubmitOutcome?? = lock.withLock { background[commandId] }
        switch held {
        case .none:
            return try await base.command(machineId: machineId, commandId: commandId)
        case .some(.none):
            return CommandRecordInfo(id: commandId, kind: "", state: .dispatching)
        case .some(.some(let r)):
            let state: CommandRecordInfo.State = switch r.status {
            case .accepted: .submitted
            case .rejected: .failed
            case .outcomeUnknown: .outcomeUnknown
            }
            return CommandRecordInfo(id: commandId, kind: "", state: state, resultJSON: r.resultJSON, errorCode: r.errorCode,
                                     errorMessage: r.errorMessage)
        }
    }

    func signals() -> AsyncStream<ClientSignal> { base.signals() }
    func hubs() -> [HubInfo] { base.hubs() }
    func machines() -> [MachineInfo] { base.machines() }
    func unresolvedMachines() -> [UnresolvedMachineInfo] { base.unresolvedMachines() }
    func discoverySettled() -> Bool { base.discoverySettled() }
    func usage() -> [ProviderUsageInfo] { lock.withLock { fakeUsage } ?? base.usage() }
    private var fakeUsage: [ProviderUsageInfo]?

    /// The readings are `usage` (nil: its own again), standing in for the agents' rate limits in the
    /// sidebar footer's meters.
    func fake(usage: [ProviderUsageInfo]?) {
        lock.withLock { fakeUsage = usage }
    }
    func watchAccountUsage() { base.watchAccountUsage() }
    func accountUsage() -> AccountUsageInfo { base.accountUsage() }
    func accountUsageAssign(agent: String, machineId: String?, intervalS: Int?) throws {
        try base.accountUsageAssign(agent: agent, machineId: machineId, intervalS: intervalS)
    }
    func accountUsageSetToolVersion(_ version: String) throws { try base.accountUsageSetToolVersion(version) }
    func accountUsageCheck() async throws -> Int { try await base.accountUsageCheck() }
    func forgetMachine(_ machineId: String) { base.forgetMachine(machineId) }
    func resolveCommand(machineId: String, commandId: String) async throws {
        try await base.resolveCommand(machineId: machineId, commandId: commandId)
    }
    private var hiddenCapabilities: Set<String> = []

    /// Removes a capability from every runtime, until shown again.
    func hide(capability: String, hidden: Bool) {
        lock.withLock { if hidden { hiddenCapabilities.insert(capability) } else { hiddenCapabilities.remove(capability) } }
    }

    private var fakeLaunchers: [LauncherInfo]?

    /// Every runtime lists `launchers` as the agents it can start (nil: its own again), standing in for
    /// installed agents in the agent choice. A launch of one is still sent, and the source refuses an
    /// agent it does not have.
    func fake(launchers: [LauncherInfo]?) {
        lock.withLock { fakeLaunchers = launchers }
    }

    func catalog(machineId: String) -> CatalogSnapshot? {
        guard var c = base.catalog(machineId: machineId) else { return nil }
        let (hidden, launchers) = lock.withLock { (hiddenCapabilities, fakeLaunchers) }
        if !hidden.isEmpty {
            for i in c.runtimes.indices { c.runtimes[i].capabilities.removeAll { hidden.contains($0) } }
            // A different revision, so the stores see the change.
            c.revision += "-h\(hidden.count)"
        }
        if let launchers {
            for i in c.runtimes.indices { c.runtimes[i].launchers = launchers }
            c.revision += "-l" + launchers.map(\.agent).joined(separator: ",")
        }
        return c
    }
    func watchCatalog(machineId: String) { base.watchCatalog(machineId: machineId) }
    func unwatchCatalog(machineId: String) { base.unwatchCatalog(machineId: machineId) }
    func sidebar(preferences: SidebarPreferences) -> SidebarTree { base.sidebar(preferences: preferences) }
    func groupsCreate(store: String, name: String, members: [GroupMemberRef]) async throws -> String {
        try await base.groupsCreate(store: store, name: name, members: members)
    }
    func groupsRename(store: String, groupId: String, name: String) async throws {
        try await base.groupsRename(store: store, groupId: groupId, name: name)
    }
    func groupsDelete(store: String, groupId: String) async throws { try await base.groupsDelete(store: store, groupId: groupId) }
    func groupsAddMember(store: String, groupId: String, member: GroupMemberRef) async throws {
        try await base.groupsAddMember(store: store, groupId: groupId, member: member)
    }
    func groupsRemoveMembers(store: String, groupId: String, members: [GroupMemberRef]) async throws {
        try await base.groupsRemoveMembers(store: store, groupId: groupId, members: members)
    }
    func worktrees(machineId: String, runtimeId: String, workspaceId: String) async throws -> [WorktreeEntry] {
        try await base.worktrees(machineId: machineId, runtimeId: runtimeId, workspaceId: workspaceId)
    }
    func openView(machineId: String, tabId: String, cols: UInt16, rows: UInt16) async throws -> any TerminalViewHandle {
        try await base.openView(machineId: machineId, tabId: tabId, cols: cols, rows: rows)
    }
    func watchConversation(machineId: String, conversationId: String) throws -> any ConversationHandle {
        try base.watchConversation(machineId: machineId, conversationId: conversationId)
    }
    func preloadConversation(machineId: String, conversationId: String, limit: UInt32) throws -> any ConversationHandle {
        try base.preloadConversation(machineId: machineId, conversationId: conversationId, limit: limit)
    }
    func setVisibleConversations(focused: PreloadTarget?, visible: [PreloadTarget]) {
        base.setVisibleConversations(focused: focused, visible: visible)
    }
    func shutdown() { base.shutdown() }
    func setLatencyTracing(_ on: Bool) { base.setLatencyTracing(on) }
    func setTraceDevice(platform: String, build: String, network: String?) {
        base.setTraceDevice(platform: platform, build: build, network: network)
    }
    func traceBegin(_ action: String, startedMsAgo: UInt64) -> String? { base.traceBegin(action, startedMsAgo: startedMsAgo) }
    func traceEvent(_ trace: String, _ what: String) { base.traceEvent(trace, what) }
    func traceEnd(_ trace: String, outcome: String, end: String?) { base.traceEnd(trace, outcome: outcome, end: end) }
    func traceConnect(_ trace: String) { base.traceConnect(trace) }
    func coldStartTrace() -> String? { base.coldStartTrace() }
}

/// The files API of the wrapped client, unchanged (no faults for files).
extension FaultClient: FilesAPI {
    private var files: (any FilesAPI)? { base as? any FilesAPI }
    func fileTree(machineId: String, scope: FileScope) -> (any FileTreeHandle)? { files?.fileTree(machineId: machineId, scope: scope) }
    func filesResolve(machineId: String, link: String, workspaceId: String?, terminalId: String?,
                      conversationId: String?) async throws -> ResolvedFile {
        guard let files else { throw FilesError(code: "protocol_unavailable") }
        return try await files.filesResolve(machineId: machineId, link: link, workspaceId: workspaceId, terminalId: terminalId,
                                            conversationId: conversationId)
    }
    func filesStat(machineId: String, scope: FileScope, path: String) async throws -> FileStat {
        guard let files else { throw FilesError(code: "protocol_unavailable") }
        return try await files.filesStat(machineId: machineId, scope: scope, path: path)
    }
    func filesRead(machineId: String, scope: FileScope, path: String, offset: UInt64, maxBytes: UInt64?,
                   revision: String?) async throws -> FileChunk {
        guard let files else { throw FilesError(code: "protocol_unavailable") }
        return try await files.filesRead(machineId: machineId, scope: scope, path: path, offset: offset, maxBytes: maxBytes,
                                         revision: revision)
    }
    func watchFile(machineId: String, scope: FileScope, path: String) -> (any FileWatchHandle)? {
        files?.watchFile(machineId: machineId, scope: scope, path: path)
    }
}

extension FaultClient: ForwardAPI {
    private var fwd: (any ForwardAPI)? { base as? any ForwardAPI }
    func linkPlan(url: String, machineIsLocal: Bool) -> LinkPlan { fwd?.linkPlan(url: url, machineIsLocal: machineIsLocal) ?? LinkPlan(forward: false, remotePort: nil, url: url) }
    func linkRewrite(url: String, localPort: UInt16) -> String? { fwd?.linkRewrite(url: url, localPort: localPort) }
    func openLink(machineId: String, url: String, machineIsLocal: Bool) async throws -> LinkOpen {
        guard let fwd else { return .asIs(url) }
        return try await fwd.openLink(machineId: machineId, url: url, machineIsLocal: machineIsLocal)
    }
    func forwardOpen(machineId: String, remotePort: UInt16) async throws -> ForwardInfo {
        guard let fwd else { throw FilesError(code: "protocol_unavailable") }
        return try await fwd.forwardOpen(machineId: machineId, remotePort: remotePort)
    }
    func forwardList() -> [ForwardInfo] { fwd?.forwardList() ?? [] }
    func forwardStop(id: String) -> Bool { fwd?.forwardStop(id: id) ?? false }
    func forwardEvents() -> (any ForwardFeedHandle)? { fwd?.forwardEvents() }
}

extension FaultClient: GitAPI {
    private var git: (any GitAPI)? { base as? any GitAPI }
    func changes(machineId: String, workspaceId: String) -> (any ChangesHandle)? { git?.changes(machineId: machineId, workspaceId: workspaceId) }
    func readSide(machineId: String, workspaceId: String, side: GitSide) async throws -> SideContent {
        guard let git else { throw FilesError(code: "protocol_unavailable") }
        return try await git.readSide(machineId: machineId, workspaceId: workspaceId, side: side)
    }
    func gitDiff(machineId: String, workspaceId: String, file: ChangedFile, mergeBase: String?) async throws -> GitPatch {
        guard let git else { throw FilesError(code: "protocol_unavailable") }
        return try await git.gitDiff(machineId: machineId, workspaceId: workspaceId, file: file, mergeBase: mergeBase)
    }
}
#endif
