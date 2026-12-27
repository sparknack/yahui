import AppState
import Observation

/// The tab views of the screens that show one pane of a tab, the iPhone's: the pane screen shows the
/// displayed tab's focused pane, and the tab pager's neighbours show theirs. A tab has a view only
/// while the pane shown of it is drawn as a terminal (architecture §11.7). When the displayed tab's
/// pane is not (it switched to its chat, or the user moved to a chat pane of the tab), every view of
/// the tab closes, shown, hidden or still opening: hidden is not enough, as a hidden view keeps the
/// tab's size in the runtime until another client takes it. A tab the screens moved away from keeps
/// its view hidden, as before. While the iPad's window shows instead (`on` false), its shell keeps
/// the rule for the panes it shows.
@MainActor public final class OnePaneViews {
    private let model: AppModel
    private let sessions: SharedSessionPool
    /// The screens show, not the window: the displayed tab's views follow the rule now and on each change.
    public var on: Bool {
        didSet { release() }
    }

    public init(model: AppModel, sessions: SharedSessionPool, on: Bool) {
        self.model = model
        self.sessions = sessions
        self.on = on
        // Started outside the view update that makes the pool, so that what the loop reads is its own.
        Task { @MainActor [weak self] in self?.follow() }
    }

    /// `screen` stops showing a terminal of its tab: the tab's views close when the pane shown of the
    /// displayed tab now is not drawn as a terminal; otherwise the view is hidden (kept connected) or
    /// closed, as `SharedSessionPool.leave` does.
    public func leave(_ screen: any SessionScreen) {
        release()
        sessions.leave(screen)
    }

    /// A page of the tab pager in `slot` (0: the shown tab's) opens its tab's view in the background
    /// (`TerminalSessionPool.warm`, with the screens' terminal theme) only as a direct neighbour (`warms`), and
    /// only when the pane it shows of that tab is drawn as a terminal.
    public func warm(client: (any ClientAPI)?, machineId: String, tabId: String, paneId: String, slot: Int, cols: Int, rows: Int,
                     theme: TerminalThemeValue, terminals: [String: TerminalCells] = [:]) {
        guard Self.warms(slot: slot), model.drawsTerminal(machineId, paneId: paneId) else { return }
        sessions.pool.warm(client: client, machineId: machineId, tabId: tabId, cols: cols, rows: rows, theme: theme, terminals: terminals)
    }

    /// A kept page of the tab pager moved to `slot`: two away or more, a view of its tab still opening stops
    /// (one already open stays hidden).
    public func moved(machineId: String, tabId: String, slot: Int) {
        guard !Self.warms(slot: slot) else { return }
        sessions.pool.cancelWarm(machineId: machineId, tabId: tabId)
    }

    /// Whether a page of the tab pager in `slot` may have its view opening: the shown tab's and its direct
    /// neighbours' (`TabPagerPages.loadReach`). The pages two away are kept off screen, and the pager's
    /// motion never draws them.
    public static func warms(slot: Int) -> Bool { abs(slot) <= TabPagerPages.loadReach }

    /// Closes every view of the displayed tab while the screens show and the pane they show of it is
    /// not drawn as a terminal (`AppModel.onePaneTabWithoutTerminal`).
    private func release() {
        guard on, let m = model.window.selectedWorkspace?.machineId, let t = model.onePaneTabWithoutTerminal else { return }
        sessions.release(machineId: m, tabId: t)
    }

    /// The rule now, and again after each change of what it reads.
    private func follow() {
        withObservationTracking { _ = model.onePaneTabWithoutTerminal } onChange: { [weak self] in
            Task { @MainActor in self?.follow() }
        }
        release()
    }
}
