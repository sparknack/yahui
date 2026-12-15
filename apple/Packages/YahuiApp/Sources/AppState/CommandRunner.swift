import Foundation
import Observation

public enum CommandRunnerError: Error, Equatable { case noClient }

/// The kind of catalog object a command targets.
public enum TargetKind: String, Equatable, Hashable, Sendable {
    case machine, workspace, tab, pane, terminal
}

/// Where a command's pending state shows: the object it acts
/// on, or for a create the source (the machine for New Workspace, the source
/// workspace for New Worktree, the pane for Split).
public struct CommandTarget: Equatable, Hashable, Sendable {
    public var machineId: String
    public var kind: TargetKind
    public var id: String

    public init(_ kind: TargetKind, _ id: String, machine: String) { self.kind = kind; self.id = id; machineId = machine }
}

/// What the catalog shows once the command took effect (命令是意图，结果看目录).
public enum ExpectedEffect: Equatable, Hashable, Sendable {
    /// Nothing to check (moves, ratios): an accepted command is done.
    case none
    /// The object is gone (close, remove).
    case gone(TargetKind, String)
    /// The object carries this label (rename; a pane's empty title is nil).
    case label(TargetKind, String, String)
    /// A new object whose id the command's result names under `resultKey`.
    case created(TargetKind, resultKey: String)
    /// The object exists (a create whose id is known).
    case exists(TargetKind, String)

    /// The effect shows in this catalog (a stale catalog shows nothing yet).
    public func observed(in c: CatalogSnapshot?) -> Bool {
        guard let c, !c.stale else { return false }
        switch self {
        case .none, .created: return false
        case .gone(let k, let id): return !Self.present(k, id, c)
        case .exists(let k, let id): return Self.present(k, id, c)
        case .label(let k, let id, let label):
            switch k {
            case .workspace: return c.workspace(id)?.label == label
            case .tab: return c.tab(id)?.label == label
            case .pane: return (c.pane(id)?.title ?? "") == label
            case .terminal: return c.terminal(id)?.title == label || c.terminal(id)?.label == label
            case .machine: return false
            }
        }
    }

    static func present(_ k: TargetKind, _ id: String, _ c: CatalogSnapshot) -> Bool {
        switch k {
        case .workspace: c.workspace(id) != nil
        case .tab: c.tab(id) != nil
        case .pane: c.pane(id) != nil
        case .terminal: c.terminal(id) != nil
        case .machine: true
        }
    }
}

/// What the user asked for, in the words messages use.
public enum CommandVerb: String, Sendable {
    case close, remove, rename, move, create, newTab, split, end, open, change

    var failedKey: String {
        switch self {
        case .close: "toast.closeFailed"
        case .remove: "toast.removeFailed"
        case .rename: "toast.renameFailed"
        case .move: "toast.moveFailed"
        case .create: "toast.createFailed"
        case .newTab: "toast.newTabFailed"
        case .split: "toast.splitFailed"
        case .end: "toast.endFailed"
        case .open: "toast.openFailed"
        case .change: "toast.actionFailed"
        }
    }

    var pastKey: String {
        switch self {
        case .close: "verb.closed"
        case .remove: "verb.removed"
        case .rename: "verb.renamed"
        case .move: "verb.moved"
        case .create, .newTab: "verb.created"
        case .split: "verb.split"
        case .end: "verb.ended"
        case .open: "verb.opened"
        case .change: "verb.changed"
        }
    }
}

/// One management command as the user meant it. Re-performing it (Try
/// Again) is a new intent with a new command id.
public struct CommandIntent: Equatable, Sendable {
    public var machineId: String
    public var runtimeId: String
    public var kind: String
    public var input: JSONValue
    public var target: CommandTarget
    public var effect: ExpectedEffect
    public var verb: CommandVerb
    /// The object's name for messages (“x”).
    public var name: String
    public var machineLabel: String
    /// A create whose result appears elsewhere: a background success offers Show.
    public var showOnSuccess: Bool

    public init(machineId: String, runtimeId: String, kind: String, input: JSONValue, target: CommandTarget,
                effect: ExpectedEffect = .none, verb: CommandVerb, name: String, machineLabel: String = "",
                showOnSuccess: Bool = false) {
        self.machineId = machineId; self.runtimeId = runtimeId; self.kind = kind; self.input = input
        self.target = target; self.effect = effect; self.verb = verb; self.name = name
        self.machineLabel = machineLabel; self.showOnSuccess = showOnSuccess
    }
}

/// How a command ended for its caller.
public enum CommandResolution: Equatable, Sendable {
    /// Carried out (or its effect is in the catalog); `resultJSON` names created ids.
    case done(resultJSON: String?)
    /// Definitely not carried out: `code` for the caller's own mapping, `reason` for people.
    case failed(code: String, reason: String)
    /// Still pending past the dialog timeout, or unknown: the tracker took over.
    case background

    /// A field of the result (`workspace_id`, `tab_id`, …).
    public func resultField(_ key: String) -> String? {
        guard case .done(let text?) = self,
              let obj = try? JSONSerialization.jsonObject(with: Data(text.utf8)) as? [String: Any] else { return nil }
        return obj[key] as? String
    }

    public var code: String? { if case .failed(let c, _) = self { return c }; return nil }
    public var failureReason: String? { if case .failed(_, let r) = self { return r }; return nil }
}

/// A command the tracker follows.
public struct TrackedCommand: Identifiable, Equatable, Sendable {
    public enum State: Equatable, Sendable {
        /// Sent, no answer yet (at most the dialog timeout).
        case submitting
        /// Carried out; the spinner stays until the catalog shows the effect.
        case awaitingCatalog
        /// No final state within the timeout: followed by `command.get` and the catalog.
        case pending
        /// The source could not say whether it was carried out.
        case unknown
    }

    /// The command id once known, else a local id.
    public var id: String
    public var commandId: String?
    public var intent: CommandIntent
    public var state: State
    public var started: Date
    public var effect: ExpectedEffect
    /// It went to the background (pending past the timeout): a landing create offers Show.
    public var background = false
    /// The library follows it (`tracked`): it ends with `commandResolved` or `commandUnconfirmed`.
    public var followedByLibrary = false
}

/// Submits management commands and follows each one per target.
/// There is no global lock: any number of commands may run on
/// different targets; a target with an unresolved command disables only its
/// own conflicting actions ("Waiting for Herdr…"). Results come from the
/// catalog: a command is done when its effect shows there; a pending one is
/// followed by the library (`tracked`: it always ends in `commandResolved`
/// or `commandUnconfirmed`) or else with `command.get`, and the catalog; an
/// unknown one is checked against the catalog first and only then reported.
/// `tracked` is the only record of what is pending: `busy` is derived from
/// it. Nothing here edits the catalog.
@MainActor @Observable public final class CommandRunner {
    public private(set) var tracked: [TrackedCommand] = []
    /// Targets whose last change is unconfirmed (a hollow badge) until the catalog changes.
    public private(set) var unconfirmed: Set<CommandTarget> = []
    /// The last direct-action failure per target (the object shakes once).
    public private(set) var shake: (target: CommandTarget, nonce: Int)?
    /// The last outcome per command kind (diagnostics, the state dump).
    public private(set) var lastOutcome: [String: String] = [:]
    /// Every intent performed (diagnostics, tests: kind and input).
    public private(set) var log: [CommandIntent] = []

    public let toasts: ToastCenter
    @ObservationIgnored weak var client: (any ClientAPI)?
    @ObservationIgnored private var nextLocal = 1
    @ObservationIgnored private var nonce = 0
    @ObservationIgnored private let now: () -> Date
    @ObservationIgnored private var revisions: [String: String] = [:]
    @ObservationIgnored private var badgeRevision: [CommandTarget: String] = [:]
    /// The catalog of a machine (set by AppModel).
    @ObservationIgnored var catalogOf: (@MainActor (String) -> CatalogSnapshot?)?
    /// Whether a created object is on screen now (set by AppModel).
    @ObservationIgnored var isShown: (@MainActor (String, TargetKind, String) -> Bool)?
    /// Selects a created object (the Show button; set by AppModel).
    @ObservationIgnored var showObject: (@MainActor (String, TargetKind, String) -> Void)?

    /// How long a dialog waits before handing over to the tracker.
    public var dialogTimeoutMs: UInt32 = 2000
    /// `command.get` follow-ups of a pending command, then it counts as unknown.
    @ObservationIgnored public var followUps: [Duration] = [.seconds(2), .seconds(4), .seconds(8), .seconds(16), .seconds(30)]
    /// A carried-out command whose effect never shows stops spinning after this long.
    @ObservationIgnored public var awaitLimit: TimeInterval = 10

    public init(toasts: ToastCenter = ToastCenter(), now: @escaping () -> Date = Date.init) {
        self.toasts = toasts
        self.now = now
    }

    // MARK: - Queries

    /// A command on this target is unresolved (submitting, awaiting the catalog or pending).
    public func busy(_ target: CommandTarget) -> Bool {
        tracked.contains { $0.intent.target == target && $0.state != .unknown }
    }

    /// The reason conflicting actions on this target are disabled, if any.
    public func blockedReason(_ target: CommandTarget) -> String? { busy(target) ? L10n.t("common.waiting") : nil }

    /// The hollow "Last change unconfirmed" badge.
    public func isUnconfirmed(_ target: CommandTarget) -> Bool {
        unconfirmed.contains(target) || tracked.contains { $0.intent.target == target && $0.state == .unknown }
    }

    /// By tracking id (`local-N`) or by command id.
    public func command(_ id: String) -> TrackedCommand? { tracked.first { $0.id == id || $0.commandId == id } }

    // MARK: - Performing

    /// Submits `intent` and waits at most `dialogTimeoutMs`. `reportFailure`:
    /// a definite failure is toasted (direct actions and alerts); dialogs
    /// pass false and show it inline. Pending and unknown outcomes always go
    /// to the tracker.
    @discardableResult
    public func perform(_ intent: CommandIntent, reportFailure: Bool = true) async -> CommandResolution {
        guard let client else { return .failed(code: "local", reason: L10n.t("reason.local")) }
        let local = "local-\(nextLocal)"
        nextLocal += 1
        log.append(intent)
        tracked.append(TrackedCommand(id: local, commandId: nil, intent: intent, state: .submitting, started: now(),
                                      effect: intent.effect))
        let outcome: SubmitOutcome
        do {
            outcome = try await client.submit(machineId: intent.machineId, kind: intent.kind, inputJSON: intent.input.jsonText,
                                              runtimeId: intent.runtimeId, timeoutMs: dialogTimeoutMs)
        } catch {
            remove(local)
            lastOutcome[intent.kind] = "local"
            let r = CommandResolution.failed(code: "local", reason: L10n.t("reason.local"))
            if reportFailure { reportFailed(intent, code: "local", reason: L10n.t("reason.local"), commandId: nil) }
            return r
        }
        lastOutcome[intent.kind] = "\(outcome.status.rawValue) \(outcome.errorCode ?? "")".trimmingCharacters(in: .whitespaces)
        let id = local
        if !outcome.commandId.isEmpty { update(local) { $0.commandId = outcome.commandId } }
        switch outcome.status {
        case .accepted:
            settleAccepted(id, resultJSON: outcome.resultJSON)
            return .done(resultJSON: outcome.resultJSON)
        case .rejected:
            remove(id)
            let code = Self.failureCode(outcome.errorCode ?? "rejected", conflict: outcome.errorConflict)
            let reason = Self.reason(code: code, message: outcome.errorMessage)
            if reportFailure { reportFailed(intent, code: code, reason: reason, commandId: id, placed: outcome.errorPlaced) }
            return .failed(code: code, reason: reason)
        case .outcomeUnknown:
            if intent.effect.observed(in: catalogOf?(intent.machineId)) {
                remove(id)
                return .done(resultJSON: outcome.resultJSON)
            }
            if outcome.errorCode == "timeout" {
                update(id) { $0.state = .pending; $0.background = true; $0.followedByLibrary = outcome.tracked }
                if intent.showOnSuccess {
                    let key = intent.verb == .create && intent.kind == "worktree.create" ? "toast.creatingWorktree" : "toast.creating"
                    toasts.show(.progress, L10n.t(key, intent.name, intent.machineLabel), key: toastKey(id))
                }
                // The library follows a tracked command and signals its resolution;
                // only an untracked one is followed here with `command.get`.
                if !outcome.tracked { followUp(id) }
            } else {
                becomeUnknown(id)
            }
            return .background
        }
    }

    /// The source carried it out: done once the catalog shows the effect.
    private func settleAccepted(_ id: String, resultJSON: String?) {
        guard let t = command(id) else { return }
        var effect = t.effect
        if case let .created(kind, key) = effect,
           let created = CommandResolution.done(resultJSON: resultJSON).resultField(key) {
            effect = .exists(kind, created)
        }
        if effect == .none || effect.observed(in: catalogOf?(t.intent.machineId)) {
            finishSuccess(id, effect: effect, background: t.background)
        } else if case .created = effect {
            finishSuccess(id, effect: effect, background: t.background)
        } else {
            update(id) { $0.state = .awaitingCatalog; $0.effect = effect; $0.started = now() }
            let limit = awaitLimit
            Task { [weak self] in
                try? await Task.sleep(for: .seconds(limit))
                self?.sweep()
            }
        }
    }

    private func finishSuccess(_ id: String, effect: ExpectedEffect, background: Bool) {
        guard let t = command(id) else { return }
        remove(id)
        toasts.dismiss(key: toastKey(id))
        guard background, t.intent.showOnSuccess, case let .exists(kind, objectId) = effect else { return }
        if isShown?(t.intent.machineId, kind, objectId) ?? false { return }
        let machine = t.intent.machineId
        let key = t.intent.kind == "worktree.create" ? "toast.createdWorktree" : "toast.created"
        toasts.show(.info, L10n.t(key, t.intent.name), key: toastKey(id),
                    actions: [Toast.Action(.show) { [weak self] in self?.showObject?(machine, kind, objectId) }])
    }

    private func becomeUnknown(_ id: String) {
        guard let t = command(id) else { return }
        update(id) { $0.state = .unknown }
        let target = t.intent.target
        toasts.show(.error, L10n.t("toast.unconfirmed", L10n.t(t.intent.verb.pastKey), t.intent.name), key: toastKey(id),
                    actions: [
                        Toast.Action(.checkAgain) { [weak self] in Task { await self?.checkAgain(id) } },
                        Toast.Action(.dismiss) { [weak self] in self?.dismissUnknown(id, target: target) }
                    ],
                    details: details(t.intent, commandId: t.commandId, code: "outcome_unknown"))
    }

    func reportFailed(_ intent: CommandIntent, code: String, reason: String, commandId: String?, placed: String? = nil) {
        nonce += 1
        shake = (intent.target, nonce)
        // The layout or the runtime changed under the command: the client
        // re-reads the catalog and never retries on its own.
        switch code {
        case "layout_conflict":
            // A move the runtime composes stopped part-way: where the pane is now.
            if let message = Self.partMove(placed, name: intent.name) {
                toasts.show(.error, message, details: details(intent, commandId: commandId, code: code))
                return
            }
            let key = intent.kind == "workspace.move" ? "toast.orderChanged" : "toast.layoutChanged"
            toasts.show(.error, L10n.t(key), details: details(intent, commandId: commandId, code: code))
            return
        case "target_stale":
            toasts.show(.error, L10n.t("toast.runtimeRestarted", intent.machineLabel), details: details(intent, commandId: commandId, code: code))
            return
        default:
            break
        }
        let message = intent.verb == .newTab ? L10n.t(intent.verb.failedKey, reason) : L10n.t(intent.verb.failedKey, intent.name, reason)
        toasts.show(.error, message, actions: [Toast.Action(.tryAgain) { [weak self] in
            Task { await self?.perform(intent) }
        }], details: details(intent, commandId: commandId, code: code))
    }

    /// Dismissing an unknown outcome keeps the badge until the catalog changes.
    public func dismissUnknown(_ id: String, target: CommandTarget) {
        guard let t = command(id) else { return }
        remove(id)
        toasts.dismiss(key: toastKey(id))
        unconfirmed.insert(target)
        badgeRevision[target] = catalogOf?(t.intent.machineId)?.revision ?? revisions[target.machineId] ?? ""
    }

    // MARK: - Resolution

    /// `command.get` with the same id (Check Again, follow-ups).
    public func checkAgain(_ id: String) async {
        guard let t = command(id), let cid = t.commandId, let client else { return }
        guard let record = try? await client.command(machineId: t.intent.machineId, commandId: cid) else { return }
        apply(record, to: t.id)
    }

    /// The library followed a `tracked` command to its final record (`ClientEvent.CommandResolved`).
    public func resolved(_ record: CommandRecordInfo) {
        guard let t = tracked.first(where: { $0.commandId == record.id }) else { return }
        apply(record, to: t.id)
    }

    /// The library could not confirm a tracked command and stopped following
    /// it (`commandUnconfirmed`): its target is free again, the library
    /// re-reads the catalog (which shows the real state), and a quiet notice
    /// says so. Nothing is retried.
    public func unconfirmed(commandId: String) {
        guard let t = tracked.first(where: { $0.commandId == commandId }) else { return }
        endUnconfirmed(t.id)
    }

    /// Events were lost: a tracked command the library no longer follows
    /// will never be reported. It is asked once; if still not final it ends
    /// unconfirmed. So a pending command never outlives the library's own.
    public func reconcileFollowed(_ following: Set<String>) {
        for t in tracked where t.state == .pending && t.followedByLibrary {
            guard let cid = t.commandId, !following.contains(cid) else { continue }
            let id = t.id
            Task { [weak self] in
                await self?.checkAgain(id)
                guard let self, let t = self.command(id), t.state == .pending else { return }
                self.endUnconfirmed(id)
            }
        }
    }

    /// The client was shut down or replaced: nothing reports on its commands
    /// any more. Pending ones end unconfirmed; carried-out ones stop spinning.
    public func clientEnded() {
        for t in tracked {
            switch t.state {
            case .pending: endUnconfirmed(t.id)
            case .awaitingCatalog: remove(t.id)
            case .submitting, .unknown: break
            }
        }
    }

    private func endUnconfirmed(_ id: String) {
        guard let t = command(id) else { return }
        remove(id)
        lastOutcome[t.intent.kind] = "unconfirmed"
        toasts.dismiss(key: toastKey(id))
        toasts.show(.info, L10n.t("toast.notConfirmed", L10n.t(t.intent.verb.pastKey), t.intent.name), key: toastKey(id))
    }

    func apply(_ record: CommandRecordInfo, to id: String) {
        guard let t = command(id) else { return }
        switch record.state {
        case .submitted:
            settleAccepted(id, resultJSON: record.resultJSON)
        case .failed:
            remove(id)
            toasts.dismiss(key: toastKey(id))
            let code = Self.failureCode(record.errorCode ?? "failed", conflict: record.errorConflict)
            reportFailed(t.intent, code: code, reason: Self.reason(code: code, message: record.errorMessage), commandId: t.commandId,
                         placed: record.errorPlaced)
        case .outcomeUnknown:
            if t.state != .unknown { becomeUnknown(id) }
        case .accepted, .dispatching, .other:
            if t.state == .unknown { becomeUnknown(id) }
        }
    }

    private func followUp(_ id: String) {
        let delays = followUps
        Task { [weak self] in
            for d in delays {
                try? await Task.sleep(for: d)
                guard let self, let t = self.command(id), t.state == .pending else { return }
                await self.checkAgain(id)
            }
            guard let self, let t = self.command(id), t.state == .pending else { return }
            self.becomeUnknown(id)
        }
    }

    /// A catalog changed: commands whose effect shows are done (an unknown
    /// one silently), and unconfirmed badges of changed machines go away.
    public func catalogChanged(_ catalogs: [String: CatalogSnapshot]) {
        for t in tracked where t.state != .submitting {
            guard let c = catalogs[t.intent.machineId], t.effect.observed(in: c) else { continue }
            finishSuccess(t.id, effect: t.effect, background: t.background)
        }
        for target in unconfirmed {
            if let c = catalogs[target.machineId], c.revision != badgeRevision[target] {
                unconfirmed.remove(target)
                badgeRevision[target] = nil
            }
        }
        for (m, c) in catalogs { revisions[m] = c.revision }
    }

    /// Drops spinners of carried-out commands whose effect never showed.
    public func sweep() {
        let t0 = now()
        tracked.removeAll { $0.state == .awaitingCatalog && t0.timeIntervalSince($0.started) >= awaitLimit }
    }

    // MARK: - Worktree read

    /// `worktree.list`: a read, no toast; errors are thrown to the caller.
    public func worktrees(machineId: String, runtimeId: String, workspaceId: String) async throws -> [WorktreeEntry] {
        guard let client else { throw CommandRunnerError.noClient }
        return try await client.worktrees(machineId: machineId, runtimeId: runtimeId, workspaceId: workspaceId)
    }

    /// A non-blocking notice (a one-shot terminal action that was not delivered).
    /// The same notice again replaces the shown one instead of stacking.
    public func notice(_ title: String, _ message: String) {
        toasts.show(.error, L10n.t("toast.inputFailed", title, message), key: "input:\(title):\(message)")
    }

    // MARK: - Helpers

    private func toastKey(_ id: String) -> String { "cmd:\(id)" }

    private func remove(_ id: String) { tracked.removeAll { $0.id == id } }

    private func rename(_ local: String, to id: String) {
        update(local) { $0.commandId = id }
    }

    private func update(_ id: String, _ change: (inout TrackedCommand) -> Void) {
        if let i = tracked.firstIndex(where: { $0.id == id }) { change(&tracked[i]) }
    }

    private func details(_ intent: CommandIntent, commandId: String?, code: String) -> String {
        "kind: \(intent.kind)\ntarget: \(intent.target.kind.rawValue) \(intent.target.id) on \(intent.machineId)\ncommand: \(commandId ?? "none")\nerror: \(code)"
    }

    /// A sentence for people: never a code, never a developer note.
    public static func reason(code: String, message: String?) -> String {
        switch code {
        case "name_taken": return L10n.t("reason.nameTaken")
        case "layout_conflict": return L10n.t("reason.layoutConflict")
        case "target_stale": return L10n.t("reason.targetStale")
        case "command_not_supported": return L10n.t("reason.notSupported")
        case "worktree_dirty": return L10n.t("reason.dirty")
        case "runtime_offline", "machine_offline", "unreachable", "no_route", "route_changed": return L10n.t("reason.offline")
        case "not_delivered": return L10n.t("reason.notDelivered")
        case "forbidden": return L10n.t("reason.forbidden")
        case "not_found", "target_gone": return L10n.t("reason.notFound")
        case "invalid_input", "invalid_message", "invalid": return L10n.t("reason.invalid")
        case "local": return L10n.t("reason.local")
        case "path_taken", "path_exists", "name_taken.path": return L10n.t("reason.pathTaken")
        case "group_close_required": return L10n.t("reason.groupClose")
        case "folder_not_found", "no_such_folder": return L10n.t("reason.folderMissing")
        case "permission_denied": return L10n.t("reason.permission")
        default:
            if let m = message?.trimmingCharacters(in: .whitespacesAndNewlines), !m.isEmpty, !looksTechnical(m) {
                return m.hasSuffix(".") ? m : m + "."
            }
            return L10n.t("reason.generic")
        }
    }

    /// Where a move the runtime composes left the pane when it stopped part-way (`layout_conflict` with
    /// `details.placed`), in a sentence; nil for no word or one not known.
    public static func partMove(_ placed: String?, name: String) -> String? {
        let key: String
        switch placed {
        case "right": key = "toast.partMove.right"
        case "down": key = "toast.partMove.down"
        case "own_tab": key = "toast.partMove.ownTab"
        case "new_tab": key = "toast.partMove.newTab"
        default: return nil
        }
        return L10n.t(key, name)
    }

    /// The code callers map: a `name_taken` whose `details.conflict` is `path`
    /// (`worktree.create`: the folder) is `name_taken.path`; `branch`, or no
    /// conflict named, stays `name_taken` (the branch).
    static func failureCode(_ code: String, conflict: String?) -> String {
        code == "name_taken" && conflict == "path" ? "name_taken.path" : code
    }

    /// Codes, ids and dotted kinds stay out of the UI.
    static func looksTechnical(_ s: String) -> Bool {
        let words = s.split(whereSeparator: { $0 == " " || $0 == ":" || $0 == "(" || $0 == ")" || $0 == "," })
        for w in words {
            let t = w.trimmingCharacters(in: .punctuationCharacters)
            if t.contains("_") && t.lowercased() == t && t.count > 2 { return true }
            if t.split(separator: "-").count == 5, t.count >= 32 { return true }
            let dots = t.split(separator: ".")
            if dots.count == 2, dots.allSatisfy({ $0.allSatisfy { $0.isLetter || $0 == "_" } && $0.lowercased() == $0 }) { return true }
        }
        return false
    }
}
