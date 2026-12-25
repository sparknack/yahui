import Foundation
import Observation

// "Looked at" for `terminal.seen` (protocol/catalog.md, terminal status):
// `done` means an agent finished and nobody has looked yet. A pane on screen
// whose terminal is `done`, showing its chat or its terminal alike, is looked
// at while the user is at the window: the Mac's window is key, the iPhone's
// and iPad's app is active (`WindowState.windowActive`) and the window is on
// screen (`windowVisible`). The app sends `terminal.seen` once per `done`; the
// source then publishes the terminal `idle`.
//
// What is looked at is pure (`SeenMarks.toSend`, over the panes of
// `AppModel.windowSeenScope` on the Mac and the iPad, the iPhone's
// `PhoneOnScreen.seenScope`); `AppModel.followSeen` reads it, follows every
// state it read and sends. Not looked at: the panes of another tab, a pane
// behind one shown alone, a status mark in a list, a window that is not key.

/// The panes of the one tab a window or screen shows.
public struct SeenScope: Equatable, Sendable {
    public var machineId: String
    public var runtimeId: String
    /// The tab's panes in order, each with its terminal's status.
    public var panes: [SeenMarks.Pane]
    /// The pane shown alone (maximized, zoomed in Herdr, the iPhone's one pane); nil: every pane is on screen.
    public var alone: String?

    public init(machineId: String, runtimeId: String, panes: [SeenMarks.Pane], alone: String?) {
        self.machineId = machineId; self.runtimeId = runtimeId; self.panes = panes; self.alone = alone
    }
}

public enum SeenMarks {
    /// The command and the capability that offers it.
    public static let kind = "terminal.seen"

    public struct Pane: Equatable, Sendable {
        public var id: String
        public var terminalId: String?
        /// The terminal's status word (`TerminalInfo.status`).
        public var status: String?

        public init(id: String, terminalId: String?, status: String?) { self.id = id; self.terminalId = terminalId; self.status = status }
    }

    /// The terminals to send `terminal.seen` for now, in pane order, each once: those of the panes on screen
    /// (only `alone` when a pane is shown alone) whose status is `done`. None unless the user is at the window
    /// (`looking`) and the runtime has the command (`capable`); none already sent for this `done` (`sent`, until
    /// the terminal's status is something else).
    public static func toSend(panes: [Pane], alone: String?, looking: Bool, capable: Bool, sent: Set<String>) -> [String] {
        guard looking, capable else { return [] }
        var out: [String] = []
        for p in panes where alone == nil || p.id == alone {
            guard p.status == "done", let t = p.terminalId, !sent.contains(t), !out.contains(t) else { continue }
            out.append(t)
        }
        return out
    }
}

extension AppModel {
    /// The Mac's and the iPad's window: the selected workspace's displayed tab (`displayedTab(of:)`) and the
    /// pane it shows alone (`shownAlone`); nil without one.
    public func windowSeenScope() -> SeenScope? {
        guard let ref = window.selectedWorkspace, let tab = displayedTab(of: ref) else { return nil }
        return seenScope(ref.machineId, tab, alone: shownAlone(in: tab))
    }

    /// `tab`'s panes with their terminals' statuses from the catalog (a pane being created has none).
    public func seenScope(_ machineId: String, _ tab: TabInfo, alone: String?) -> SeenScope {
        let c = catalog.catalog(machineId)
        let panes = tab.paneIds.map { id in
            let t = c?.pane(id)?.terminalId
            return SeenMarks.Pane(id: id, terminalId: t, status: t.flatMap { c?.terminal($0)?.status })
        }
        return SeenScope(machineId: machineId, runtimeId: tab.runtimeId, panes: panes, alone: alone)
    }

    /// What is looked at now: the platform's reader (`seenScopeReader`), else this window.
    func seenScopeNow() -> SeenScope? { seenScopeReader?() ?? windowSeenScope() }

    /// Reads what is looked at, sends `terminal.seen` for what `SeenMarks.toSend` names, and reads again whenever
    /// anything it read changes: a tab shown, a `done` arriving for a pane on screen, the window becoming key or
    /// the app active, a pane shown alone. A terminal sent for stays in `seenSent` until its status is anything
    /// but `done` (the source publishes `idle` once it has the mark), so one `done` is sent for once. Run when a
    /// client is attached and when the reader is replaced.
    func followSeen() {
        seenFollow += 1
        let follow = seenFollow
        let now = withObservationTracking { () -> (SeenScope, [String])? in
            seenSent = seenSent.filter { k in catalog.catalog(k.machineId)?.terminal(k.terminalId)?.status == "done" }
            // Before any seen mark is sent: the row the user arrives at keeps the group it is in now.
            followAgentPin()
            guard let s = seenScopeNow() else { return nil }
            let capable = availability(SeenMarks.kind, machineId: s.machineId, runtimeId: s.runtimeId).isEnabled
            let sent = Set(seenSent.filter { $0.machineId == s.machineId }.map(\.terminalId))
            return (s, SeenMarks.toSend(panes: s.panes, alone: s.alone, looking: window.windowActive && window.windowVisible,
                                        capable: capable, sent: sent))
        } onChange: { [weak self] in
            // Called before the change is made: read again after it, in the main actor's next turn.
            MainActor.assumeIsolated {
                guard let self, self.seenFollow == follow else { return }
                Task { @MainActor [weak self] in
                    guard let self, self.seenFollow == follow else { return }
                    self.followSeen()
                }
            }
        }
        guard let (scope, terminals) = now else { return }
        for t in terminals {
            seenSent.insert(SeenKey(machineId: scope.machineId, terminalId: t))
            Task { await markSeen(scope.machineId, runtimeId: scope.runtimeId, terminalId: t) }
        }
    }
}

extension AppModel {
    /// The Agents row of the pane the user is on in this window: the displayed tab's pane shown alone, else its
    /// focused pane; nil when that pane runs no agent.
    func shownAgentRow() -> String? {
        guard let ref = window.selectedWorkspace, let tab = displayedTab(of: ref),
              let pane = shownAlone(in: tab) ?? window.focusedPane(in: tab),
              let t = catalog.catalog(ref.machineId)?.pane(pane)?.terminalId else { return nil }
        return sidebar.shape.agents.first { $0.machineId == ref.machineId && $0.terminalId == t }?.id
    }

    /// Pins the agent row of the pane the user is on (`SidebarAgentGroups.pin`), and lets the last one go when the
    /// user is on another pane. The Mac's window only: the touch app reads its own seen scope (`seenScopeReader`) and keeps no pin.
    func followAgentPin() {
        #if os(macOS)
        guard seenScopeReader == nil else { return }
        let shown = shownAgentRow()
        // A new pin takes its row's place as drawn (`waitingFirst`); who waits is read only then.
        let new = shown != nil && sidebar.agentPin?.rowId != shown
        let groups = new ? SidebarAgentGroups.waitingFirst(sidebar.shape.agentGroups, NeedsYou.waitingRows(model: self)) : sidebar.shape.agentGroups
        let pin = SidebarAgentGroups.pin(sidebar.agentPin, shownRow: shown, groups: groups)
        if pin != sidebar.agentPin { sidebar.agentPin = pin }
        #endif
    }
}

/// A terminal `terminal.seen` was sent for (`AppModel.seenSent`).
struct SeenKey: Hashable, Sendable {
    var machineId: String
    var terminalId: String
}
