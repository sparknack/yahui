import Foundation
import Observation
#if canImport(Darwin)
import Darwin
#endif

// Latency traces (protocol/latency-traces.md, docs/02-gateway/02.04 "Latency
// traces"): with Settings' Latency debug on, each user action of the table
// there is one trace. The app begins it at the tap (`TraceBook`), its client
// calls carry the trace id (`TraceScope`), the app notes the moments only it
// sees (a state reached, a frame drawn) and ends it; the client library
// records the rest and sends the record to the hub. Off (the default), the
// library begins nothing and every call here does nothing.
//
// The switch is hidden: five taps on the version number in Settings reveal
// Network debug and Latency debug (`DebugSwitches`), per device.

// MARK: - The trace of the running task

/// The trace the running task works for. Client calls made inside
/// `TraceScope.$id.withValue(id) { … }` carry it (the live client passes it
/// as the library's `trace`); tasks started inside keep it.
public enum TraceScope {
    @TaskLocal public static var id: String?
}

// MARK: - The hidden switches

/// Five taps on the version number in a row, each within `gap` of the one before.
public struct VersionTaps: Equatable, Sendable {
    public static let needed = 5
    public static let gap: TimeInterval = 1
    private var count = 0
    private var last: Date?

    public init() {}

    /// A tap at `t`; true on the fifth in a row (the count then starts again).
    public mutating func tap(at t: Date) -> Bool {
        if let last, t >= last, t.timeIntervalSince(last) <= Self.gap { count += 1 } else { count = 1 }
        last = t
        guard count >= Self.needed else { return false }
        count = 0
        last = nil
        return true
    }
}

/// Settings' hidden switches: Network debug and Latency debug stay hidden
/// until the version number is tapped five times (`VersionTaps`); on the Mac
/// the Network Debug window's menu item, shortcut and status-popover entry
/// too. Unlocked once, they stay shown. Per device, kept with the other
/// preferences; Latency debug is off by default.
@MainActor @Observable public final class DebugSwitches {
    public static let unlockedKey = "yahui.debugSwitches"
    public static let latencyKey = "yahui.latencyDebug"
    /// Posted with the new value (`object`: a Bool) when Latency debug changes (the chat pages follow).
    public static let latencyChanged = Notification.Name("yahui.latencyDebugChanged")

    public private(set) var unlocked: Bool
    /// Latency debug: the client traces the user's actions (`setLatencyTracing`).
    public var latencyTracing: Bool {
        didSet {
            guard latencyTracing != oldValue else { return }
            storage.save(latencyTracing, forKey: Self.latencyKey)
            onLatencyTracing?(latencyTracing)
            NotificationCenter.default.post(name: Self.latencyChanged, object: latencyTracing)
        }
    }
    @ObservationIgnored var onLatencyTracing: ((Bool) -> Void)?
    @ObservationIgnored private var taps = VersionTaps()
    @ObservationIgnored private let storage: PreferenceStorage

    public init(storage: PreferenceStorage) {
        self.storage = storage
        unlocked = storage.load(Bool.self, forKey: Self.unlockedKey) ?? false
        latencyTracing = storage.load(Bool.self, forKey: Self.latencyKey) ?? false
    }

    /// A tap on the version number; the fifth in a row shows the switches.
    public func versionTapped(at t: Date = Date()) {
        guard !unlocked, taps.tap(at: t) else { return }
        unlocked = true
        storage.save(true, forKey: Self.unlockedKey)
    }
}

// MARK: - The process's start

public enum ProcessStart {
    /// How long ago this process started (the kernel's start time), in ms; nil when unknown.
    public static func msAgo(now: Date = Date()) -> UInt64? {
        #if canImport(Darwin)
        var info = kinfo_proc()
        var size = MemoryLayout<kinfo_proc>.stride
        var mib: [Int32] = [CTL_KERN, KERN_PROC, KERN_PROC_PID, getpid()]
        guard sysctl(&mib, 4, &info, &size, nil, 0) == 0 else { return nil }
        let tv = info.kp_proc.p_un.__p_starttime
        let started = Double(tv.tv_sec) + Double(tv.tv_usec) / 1e6
        let ago = now.timeIntervalSince1970 - started
        guard tv.tv_sec > 0, ago >= 0 else { return nil }
        return UInt64(ago * 1000)
        #else
        return nil
        #endif
    }

    @MainActor private static var taken = false

    /// The age of the process for its first client only (`ClientConfig.cold_start_ms_ago`: the
    /// `app.cold_start` trace); nil for a client started later (a re-pair, a restart).
    @MainActor public static func coldStartMsAgo() -> UInt64? {
        guard !taken else { return nil }
        taken = true
        return msAgo()
    }
}

// MARK: - The app's side of the traces

/// The user actions being traced and what each waits for (the "Actions"
/// table of protocol/latency-traces.md). The model and the views tell it what
/// happened (a create answered, a catalog applied, a pane drawn, a chat
/// page's paint notice); it notes the events and ends the traces. Every
/// method does nothing while tracing is off (the library begins no trace).
@MainActor public final class TraceBook {
    /// One open trace.
    public struct Open: Equatable, Sendable {
        public let id: String
        public let action: String
        public var machineId = ""
        /// The pane whose first content ends it; `local`: its id before the create answered.
        public var paneId: String?
        public var local: String?
        public var tabId: String?
        public var terminalId: String?
        /// What it waits on: the tab or pane to leave, the command, the request.
        public var subject: String?
        public var conversationId: String?
        /// The chat page it waits on (`ChatWebController.traceKey`).
        public var page: String?
        /// The events noted, in order.
        public var noted: [String] = []
        /// A create's paint seen before the catalog listed the pane.
        var paintedEarly = false
        /// An Unblock's resolve answered (it waits for the gate to free).
        var answered = false

        func shows(_ machine: String, _ pane: String) -> Bool {
            machineId == machine && (paneId == pane || local == pane)
        }
    }

    weak var model: AppModel?
    public private(set) var open: [Open] = []
    /// How the records describe this device (`setTraceDevice`): the app's platform word
    /// (`mac`, `iphone`, `ipad`), version-build, network (`wifi`, `cellular`, `wired`, `other`).
    public var device: (platform: String, build: String, network: String?)? {
        didSet { applyDevice() }
    }
    /// Whether a pane's content is on screen already, nothing to wait for (`pane.open` ends `cached`).
    /// The platform's views know; nil: never.
    public var isDrawn: (@MainActor (String, String) -> Bool)?
    /// Runs `f` after the next frame is drawn (the platform's; the default: the next main-queue turn,
    /// after this turn's changes were committed to the screen).
    public var afterFrame: @MainActor (@escaping @MainActor @Sendable () -> Void) -> Void = { f in
        DispatchQueue.main.async { MainActor.assumeIsolated { f() } }
    }
    /// The pane focused last (`focusChanged`).
    private var lastFocus: String?

    init() {}

    private var client: (any ClientAPI)? { model?.client }

    /// The client started: the switch and the device, and its `app.cold_start` trace.
    func attached(_ client: any ClientAPI) {
        client.setLatencyTracing(model?.debug.latencyTracing ?? false)
        applyDevice()
        if let id = client.coldStartTrace() { open.append(Open(id: id, action: "app.cold_start")) }
    }

    func clientEnded() { open = [] }

    func setEnabled(_ on: Bool) {
        client?.setLatencyTracing(on)
        if !on { open = [] }
    }

    private func applyDevice() {
        guard let device else { return }
        client?.setTraceDevice(platform: device.platform, build: Self.word(device.build), network: device.network)
    }

    // MARK: Begin, note, end

    /// Begins a trace of `action` now; nil when tracing is off.
    @discardableResult
    public func begin(_ action: String, _ fill: (inout Open) -> Void = { _ in }) -> String? {
        guard let client, let id = client.traceBegin(action, startedMsAgo: 0) else { return nil }
        var o = Open(id: id, action: action)
        fill(&o)
        open.append(o)
        return id
    }

    /// An event of the trace, once per word.
    public func note(_ id: String?, _ what: String) {
        guard let id, let i = open.firstIndex(where: { $0.id == id }), !open[i].noted.contains(what) else { return }
        open[i].noted.append(what)
        client?.traceEvent(id, Self.word(what))
    }

    /// Ends the trace: `done` with its end word, `failed` with the reason or error code, `cancelled`.
    public func end(_ id: String?, _ outcome: String = "done", _ end: String?) {
        guard let id, let i = open.firstIndex(where: { $0.id == id }) else { return }
        open.remove(at: i)
        client?.traceEnd(id, outcome: outcome, end: end.map(Self.word))
    }

    public func fail(_ id: String?, _ reason: String?) { end(id, "failed", reason ?? "failed") }

    public func cancel(_ id: String?) { end(id, "cancelled", nil) }

    func update(_ id: String?, _ change: (inout Open) -> Void) {
        guard let id, let i = open.firstIndex(where: { $0.id == id }) else { return }
        change(&open[i])
    }

    public func trace(_ id: String?) -> Open? { open.first { $0.id == id } }

    /// The app's version and build as one word (`1.4.0-212`), from its Info.plist.
    public nonisolated static func buildWord(_ info: [String: Any]?) -> String {
        let v = info?["CFBundleShortVersionString"] as? String ?? "0"
        let b = info?["CFBundleVersion"] as? String
        return word(b.map { v + "-" + $0 } ?? v)
    }

    /// A word of the record (lowercase letters, digits and `. _ : -`, at most 64 bytes).
    nonisolated static func word(_ s: String) -> String {
        let allowed = Set("abcdefghijklmnopqrstuvwxyz0123456789._:-")
        var w = String(s.lowercased().map { allowed.contains($0) ? $0 : "_" }.prefix(64))
        if let f = w.first, f == "." || f == "_" || f == ":" || f == "-" { w = "x" + w.dropFirst() }
        return w.isEmpty ? "error" : w
    }

    // MARK: What a pane's views ask

    /// The trace a pane's first content waits for (its terminal view and its conversation's watch carry it).
    public func paneTrace(_ machineId: String, _ paneId: String) -> String? {
        open.first { $0.shows(machineId, paneId) && Self.drawsPane.contains($0.action) }?.id
    }

    /// The trace a tab's terminal view waits for.
    public func viewTrace(machineId: String, tabId: String) -> String? {
        open.first { $0.machineId == machineId && $0.tabId == tabId && Self.drawsPane.contains($0.action) }?.id
    }

    static let drawsPane: Set<String> = ["pane.open", "tab.create", "pane.split", "agent.start"]

    // MARK: Paints

    /// A pane's content was drawn (its chat page's first frame of the conversation or launch; its
    /// terminal's first screen).
    public func panePainted(machineId: String, paneId: String) {
        for o in open where o.shows(machineId, paneId) {
            switch o.action {
            case "pane.open": end(o.id, "done", "painted")
            case "tab.create", "pane.split":
                if o.noted.contains("shown") {
                    note(o.id, "painted")
                    end(o.id, "done", "painted")
                } else {
                    update(o.id) { $0.paintedEarly = true }
                }
            case "agent.start": note(o.id, "painted")
            default: break
            }
        }
    }

    /// A terminal's first screen was drawn (after its view opened or was shown again).
    public func terminalPainted(machineId: String, terminalId: String) {
        let c = model?.catalog.catalog(machineId)
        var panes = Set(open.filter { $0.machineId == machineId && $0.terminalId == terminalId }.compactMap(\.paneId))
        for p in c?.panes ?? [] where p.terminalId == terminalId { panes.insert(p.id) }
        // A pane in chat mode shows its page, not the terminal: the page's paint counts there.
        for p in panes where model?.paneMode(machineId, p) != .chat { panePainted(machineId: machineId, paneId: p) }
    }

    // MARK: pane.open

    /// The focused pane changed (a tab switch, a focus change, a tap in a list): a pane opened.
    func focusChanged() {
        let loc = model?.currentLocation
        let key = loc.map { "\($0.machineId)/\($0.paneId)" }
        guard key != lastFocus else { return }
        lastFocus = key
        guard let loc else { return }
        paneOpened(machineId: loc.machineId, paneId: loc.paneId, tabId: loc.tabId)
    }

    /// A pane opened or switched to: an open `pane.open` of another pane is cancelled (the user
    /// left it); a pane being created is the create's (`tab.create`, `pane.split`).
    public func paneOpened(machineId: String, paneId: String, tabId: String? = nil) {
        for o in open where o.action == "pane.open" && !o.shows(machineId, paneId) { cancel(o.id) }
        guard !open.contains(where: { $0.shows(machineId, paneId) && Self.drawsPane.contains($0.action) }),
              model?.pendingPane(machineId, paneId) == nil else { return }
        let tab = tabId ?? model?.catalog.catalog(machineId)?.pane(paneId)?.tabId
        let drawn = isDrawn?(machineId, paneId) == true
        let id = begin("pane.open") {
            $0.machineId = machineId; $0.paneId = paneId; $0.tabId = tab
            $0.terminalId = model?.catalog.catalog(machineId)?.pane(paneId)?.terminalId
        }
        if drawn {
            note(id, "cache_shown")
            end(id, "done", "cached")
        }
    }

    // MARK: Creates and closes

    /// `tab.create` / `pane.split` (and `agent.start` with it) answered: the pane it made is waited
    /// for (listed: `shown`; drawn: `painted`), or the trace failed.
    func createAnswered(_ ids: [String?], _ r: CommandResolution) {
        for id in ids {
            switch r {
            case .done:
                guard let pane = r.resultField("pane_id") else { fail(id, "no_pane"); continue }
                update(id) {
                    $0.paneId = pane
                    $0.tabId = r.resultField("tab_id") ?? $0.tabId
                    $0.terminalId = r.resultField("terminal_id")
                }
            case .failed(let code, _): fail(id, code)
            case .background: fail(id, "outcome_unknown")
            }
        }
        catalogChanged()
    }

    /// A close answered: refused, the trace failed; else the catalog decides (`removed`).
    func closeAnswered(_ id: String?, _ r: CommandResolution) {
        switch r {
        case .done: catalogChanged()
        case .failed(let code, _): fail(id, code)
        case .background: break
        }
    }

    // MARK: Launches

    /// The `agent.launch` answered: refused, the trace failed; accepted, the launch is followed.
    func launchSubmitted(_ id: String?, machineId: String, terminalId: String, paneId: String?, _ outcome: SubmitOutcome?) {
        guard let o = outcome else { fail(id, "not_sent"); return }
        switch o.status {
        case .accepted:
            update(id) { $0.machineId = machineId; $0.terminalId = terminalId; if let paneId { $0.paneId = paneId } }
            catalogChanged()
        case .rejected: fail(id, o.errorReason ?? o.errorCode ?? "rejected")
        case .outcomeUnknown: fail(id, "outcome_unknown")
        }
    }

    // MARK: The model's state

    /// A flush applied the client's state: creates listed, closes gone, launches moved on,
    /// the foreground's and the cold start's steps.
    func catalogChanged() {
        guard let model, !open.isEmpty else { return }
        for o in open {
            let c = model.catalog.catalog(o.machineId)
            switch o.action {
            case "tab.create", "pane.split":
                guard let p = o.paneId, c?.pane(p) != nil else { continue }
                note(o.id, "shown")
                if o.paintedEarly {
                    note(o.id, "painted")
                    end(o.id, "done", "painted")
                }
            case "tab.close", "pane.close":
                guard let c, !c.stale, let s = o.subject else { continue }
                if (o.action == "tab.close" ? c.tab(s) == nil : c.pane(s) == nil) { end(o.id, "done", "removed") }
            case "agent.start", "launch.answer":
                guard let tid = o.terminalId, let c, let t = c.terminal(tid) else { continue }
                if t.chatBinding?.conversationId != nil {
                    end(o.id, "done", "bound")
                    continue
                }
                guard let l = t.launch else {
                    if o.action == "launch.answer" && !c.stale { fail(o.id, "launch_ended") }
                    continue
                }
                let w = Self.launchWord(l.state)
                if o.action == "agent.start" {
                    note(o.id, "shown")
                    note(o.id, w)
                    if l.state != .starting { end(o.id, "done", w) }
                } else if l.state != .asking {
                    end(o.id, "done", w)
                }
            case "app.foreground":
                if model.connection.hubs.contains(where: \.connected) { note(o.id, "connected") }
                // `o` is the trace as it was before this pass: read what was noted since.
                guard let now = trace(o.id), now.noted.contains("connected"), !now.noted.contains("catalog"),
                      Self.catalogsCurrent(model) else { continue }
                note(o.id, "catalog")
                let id = o.id
                afterFrame { [weak self] in
                    self?.note(id, "painted")
                    self?.end(id, "done", "fresh")
                }
            case "app.cold_start":
                if model.connection.hubs.contains(where: \.connected) { note(o.id, "connected") }
                guard let now = trace(o.id), !now.noted.contains("listed"), model.connection.discoverySettled, !model.connection.machines.isEmpty else { continue }
                update(o.id) { $0.noted.append("listed") }
                let id = o.id
                afterFrame { [weak self] in self?.end(id, "done", "painted") }
            default: break
            }
        }
    }

    static func launchWord(_ s: TerminalLaunchInfo.State) -> String {
        switch s {
        case .starting: "launch.starting"
        case .asking: "launch.asking"
        case .ready: "launch.ready"
        case .needsTerminal: "launch.needs_terminal"
        case .other(let w): "launch." + word(w)
        }
    }

    /// Every watched machine's catalog is there and current.
    static func catalogsCurrent(_ model: AppModel) -> Bool {
        model.catalog.watched.allSatisfy { model.catalog.catalogs[$0].map { !$0.stale } ?? false }
    }

    // MARK: The app's life

    /// Back from the background: `app.foreground`; the reconnect's requests carry it
    /// (`traceConnect`, before the connections are checked).
    public func foregrounded() {
        guard let id = begin("app.foreground") else { return }
        client?.traceConnect(id)
    }

    /// Into the background: every action under way is left (`cancelled`).
    public func backgrounded() {
        for o in open { cancel(o.id) }
    }

    // MARK: The chat page

    /// A tap on a chat page (send, answer, stop, older messages, Unblock, a launch's answer, a file
    /// picked): its trace.
    public func pageBegin(_ action: String, page: String, machineId: String, paneId: String, subject: String? = nil,
                          conversationId: String? = nil) -> String? {
        begin(action) {
            $0.page = page; $0.machineId = machineId; $0.paneId = paneId; $0.subject = subject
            $0.conversationId = conversationId
            $0.terminalId = model?.catalog.catalog(machineId)?.pane(paneId)?.terminalId
        }
    }

    /// The call answered: `refused` with its reason ends the trace (`failed`); else what it waits
    /// for is named (`subject`: the send's command).
    public func pageAnswered(_ id: String?, refused reason: String?, subject: String? = nil) {
        if let reason {
            fail(id, reason)
            return
        }
        if let subject { update(id) { $0.subject = subject } }
        catalogChanged()
    }

    /// The page's `painted` notice: `message.send` {commandId}, `request.answer` {requestId},
    /// `agent.stop`, `history.older` {items}.
    public func pagePainted(page: String, what: String, subject: String? = nil, items: Int? = nil) {
        guard let o = open.first(where: { $0.page == page && $0.action == what && (subject == nil || $0.subject == subject) }) else { return }
        switch what {
        case "message.send":
            note(o.id, "painted")
            end(o.id, "done", "shown")
        case "request.answer": end(o.id, "done", "gone")
        case "agent.stop": end(o.id, "done", "stopped")
        case "history.older": end(o.id, "done", (items ?? 0) > 0 ? "painted" : "none")
        default: break
        }
    }

    /// The page closed: what it waited for is left.
    public func pageClosed(page: String) {
        for o in open where o.page == page { cancel(o.id) }
    }

    /// Unblock answered (`command.resolve`): refused, failed; else `freed` once the command no
    /// longer holds the terminal's write gate (`capabilities.gate_command` of the conversation;
    /// a launch's command, which has none yet: at once).
    public func unblockAnswered(_ id: String?, error: String?, capabilitiesJSON: String?) {
        if let error {
            fail(id, error)
            return
        }
        guard let o = trace(id) else { return }
        if o.conversationId == nil || Self.gateCommand(capabilitiesJSON) != o.subject {
            end(id, "done", "freed")
        } else {
            update(id) { $0.answered = true }
        }
    }

    /// A watched conversation's header changed: an answered Unblock waiting for the gate to free.
    func chatRefreshed(machineId: String, conversationId: String, capabilitiesJSON: String) {
        for o in open where o.action == "command.unblock" && o.answered && o.machineId == machineId
            && o.conversationId == conversationId && Self.gateCommand(capabilitiesJSON) != o.subject {
            end(o.id, "done", "freed")
        }
    }

    /// `capabilities.gate_command`: the command holding the terminal's write gate.
    nonisolated static func gateCommand(_ capabilitiesJSON: String?) -> String? {
        guard let s = capabilitiesJSON,
              let o = try? JSONSerialization.jsonObject(with: Data(s.utf8)) as? [String: Any] else { return nil }
        return o["gate_command"] as? String
    }
}
