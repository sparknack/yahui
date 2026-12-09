import Foundation

/// A focused pane: the unit of Back / Forward.
public struct PaneLocation: Hashable, Sendable {
    public var machineId: String
    public var workspaceId: String
    public var tabId: String
    public var paneId: String

    public init(machineId: String, workspaceId: String, tabId: String, paneId: String) {
        self.machineId = machineId; self.workspaceId = workspaceId; self.tabId = tabId; self.paneId = paneId
    }
}

/// Back / Forward over focused panes, browser rules: every new focus is
/// pushed (consecutive duplicates collapse) and drops the forward list;
/// Back and Forward skip entries whose pane is gone. At most `limit` entries.
public struct NavigationHistory<Location: Equatable & Sendable>: Equatable, Sendable {
    public private(set) var entries: [Location] = []
    /// The current entry (-1: empty).
    public private(set) var index = -1
    public let limit: Int

    public init(limit: Int = 50) { self.limit = max(1, limit) }

    public var current: Location? { entries.indices.contains(index) ? entries[index] : nil }

    /// A newly focused location (no-op when it is the current one, e.g. the
    /// focus a Back or Forward itself made).
    public mutating func visit(_ location: Location) {
        guard location != current else { return }
        entries.removeSubrange((index + 1)...)
        entries.append(location)
        if entries.count > limit { entries.removeFirst(entries.count - limit) }
        index = entries.count - 1
    }

    public func canGoBack(alive: (Location) -> Bool) -> Bool { target(step: -1, alive: alive) != nil }
    public func canGoForward(alive: (Location) -> Bool) -> Bool { target(step: 1, alive: alive) != nil }

    /// Moves to the nearest earlier live entry and returns it (nil: none; nothing changes).
    public mutating func back(alive: (Location) -> Bool) -> Location? { go(step: -1, alive: alive) }

    /// Moves to the nearest later live entry and returns it.
    public mutating func forward(alive: (Location) -> Bool) -> Location? { go(step: 1, alive: alive) }

    private func target(step: Int, alive: (Location) -> Bool) -> Int? {
        var i = index + step
        while entries.indices.contains(i) {
            if alive(entries[i]), entries[i] != current { return i }
            i += step
        }
        return nil
    }

    private mutating func go(step: Int, alive: (Location) -> Bool) -> Location? {
        guard let i = target(step: step, alive: alive) else { return nil }
        index = i
        return entries[i]
    }
}

// MARK: - The window's Back / Forward

extension AppModel {
    /// The focused pane of the displayed tab, where it is.
    public var currentLocation: PaneLocation? {
        guard let ref = window.selectedWorkspace, let tab = displayedTab, let pane = window.focusedPane(in: tab) else { return nil }
        return PaneLocation(machineId: ref.machineId, workspaceId: ref.workspaceId, tabId: tab.id, paneId: pane)
    }

    /// Records the focused pane at the end of this main-actor turn: a
    /// selection made in several steps (workspace, tab, pane) is one entry.
    func scheduleHistoryRecord() {
        guard !historyRecordPending else { return }
        historyRecordPending = true
        Task { @MainActor [weak self] in self?.recordLocation() }
    }

    /// Records the focused pane now (a pending record included).
    public func recordLocation(now: Date = Date()) {
        historyRecordPending = false
        // A pane opened or switched to (`pane.open`).
        traces.focusChanged()
        if historySkipNext { historySkipNext = false; return }
        // A pane focused as it is made (a split's result) before the catalog lists it: the tab shows its
        // first pane meanwhile, which is no visit (Back from the new pane went there, not to the pane
        // split). Recorded once listed (each catalog flush schedules a record), or as
        // shown after a few seconds without it.
        if let tab = displayedTab, let want = window.focusedPanes[tab.id], !tab.paneIds.contains(want),
           currentLocation?.paneId != want {
            if historyAwaiting?.pane != want { historyAwaiting = (want, now.addingTimeInterval(3)) }
            if let a = historyAwaiting, now < a.until { return }
        } else {
            historyAwaiting = nil
        }
        // Only a change is written (the menus observe the history). A pending pane is recorded once
        // the catalog lists it (Back could not show it before).
        if let l = currentLocation, l != history.current, pendingPane(l.machineId, l.paneId) == nil { history.visit(l) }
    }

    func locationAlive(_ l: PaneLocation) -> Bool {
        guard let p = catalog.catalog(l.machineId)?.pane(l.paneId) else { return false }
        return p.tabId == l.tabId && p.workspaceId == l.workspaceId
    }

    public var canGoBack: Bool { history.canGoBack(alive: locationAlive) }
    public var canGoForward: Bool { history.canGoForward(alive: locationAlive) }

    public func goBack() {
        if historyRecordPending { recordLocation() }
        if let l = history.back(alive: locationAlive) { show(l) }
    }

    public func goForward() {
        if historyRecordPending { recordLocation() }
        if let l = history.forward(alive: locationAlive) { show(l) }
    }

    private func show(_ l: PaneLocation) {
        select(workspace: WorkspaceRef(machineId: l.machineId, workspaceId: l.workspaceId))
        window.selectTab(l.tabId, in: l.workspaceId)
        window.focusPane(l.paneId, in: l.tabId)
        // The focus this makes is the entry itself, not a new visit (a tab
        // zoomed in Herdr may show another pane focused: no forward list lost).
        historySkipNext = historyRecordPending
    }
}
