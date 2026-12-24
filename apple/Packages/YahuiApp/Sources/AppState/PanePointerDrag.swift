import Foundation

/// A pane dragged by its plate header with a pointer: what letting go at the pointer does, the tab a
/// rest on its capsule opens, and how the drag ends. What a target offers and why one is refused are
/// the shared rule, the same as by touch (`AppModel.paneDropTarget`, `TouchDrop.overPlate`,
/// `TouchDrop.overTab`, `TouchDrop.overNewTab`). Points and rectangles are in the window's space
/// (top-left origin); the window feeds the pointer, the shown tab's plates (`show`), the tab
/// capsules (`tabFrames`) and New Tab (`newTabFrame`).
///
/// - Over a plate of the shown tab other than the pane's own: the zone of what is offered there, or
///   that zone refused with its reason when its command cannot run now (a tab zoomed in Herdr, offline,
///   another machine). The pane's home, and where nothing is offered, are nothing.
/// - Over a tab capsule other than the pane's own tab: the pane moves into that tab; over ＋, into a new
///   tab of the workspace; refused with the reason `pane.move` cannot run now. Nothing where the runtime
///   has no `pane.move`. Resting on a tab of the shown workspace other than the shown one for
///   `WindowState.springDelay` opens it, and the drag goes on over its plates.
/// - Over a workspace's row in the sidebar (`rowFrames`): a workspace that takes the pane
///   (`AppModel.paneMoveWorkspaces`) takes it into a new tab; one that cannot now is refused with the
///   reason; others are no target (dimmed while the drag is under way, `WindowState.carriedPane`).
///   Resting on such a row, or on the pane's own, for `WindowState.springDelay` shows that workspace,
///   and the drag goes on over its tabs, its ＋ and its plates as if it had begun there.
/// - Let go: the command, once. A drag that sends none (let go over nothing, at home or on a refusal,
///   cancelled) shows the tab it began in again (`WindowState.endSpringOpen`).
@MainActor @Observable public final class PanePointerDrag {
    public struct Preview: Equatable, Sendable {
        /// What letting go there does (`swap`, `beside`, `tab`, `newTab`), or why it is refused
        /// (`refused`); never `home` or `reorder`.
        public var outcome: TouchDrop.Outcome
        /// Accepted: what the window draws for it (the half of the plate the pane takes, the plate it
        /// swaps with, the tab or ＋ it goes into). Refused: what the reason is shown under, as a
        /// disabled control's: the tab or ＋, or the upper half of the plate (the reason at its middle).
        public var rect: CGRect
        /// The sidebar's row of this workspace, when the target is a row (the sidebar draws its own highlight).
        public var row: WorkspaceRef?

        public init(outcome: TouchDrop.Outcome, rect: CGRect, row: WorkspaceRef? = nil) { self.outcome = outcome; self.rect = rect; self.row = row }
    }

    /// The pane dragged, while the drag is under way.
    public private(set) var paneId: String?
    /// What letting go now does (nil: nothing, nothing is drawn).
    public private(set) var preview: Preview?

    /// The tab capsules of the window's tab row, by tab id.
    @ObservationIgnored public var tabFrames: @MainActor () -> [String: CGRect] = { [:] }
    /// New Tab (＋) of the window's tab row, while it is shown.
    @ObservationIgnored public var newTabFrame: @MainActor () -> CGRect? = { nil }
    /// The sidebar's workspace rows, by workspace, with their row ids (by default those of the sidebar list on screen).
    @ObservationIgnored public var rowFrames: @MainActor () -> [Row] = { PanePointerDrag.sidebarRows?() ?? [] }
    /// The workspace rows of the sidebar list on screen, in the window's space: the list sets it while it is shown.
    public static var sidebarRows: (@MainActor () -> [Row])?
    public struct Row: Equatable, Sendable {
        public var workspace: WorkspaceRef
        public var rowId: String
        public var frame: CGRect
        public init(workspace: WorkspaceRef, rowId: String, frame: CGRect) { self.workspace = workspace; self.rowId = rowId; self.frame = frame }
    }
    /// What a rest opens: a tab of the workspace shown, or a workspace by its row.
    enum Rest: Equatable { case tab(String), workspace(Row) }
    @ObservationIgnored var springDelay = WindowState.springDelay

    @ObservationIgnored private weak var model: AppModel?
    @ObservationIgnored private var machineId = ""
    @ObservationIgnored private var springs = false
    /// The plates the window draws, and the tab they are of.
    @ObservationIgnored private var plates: [String: CGRect] = [:]
    @ObservationIgnored private var platesTab: String?
    @ObservationIgnored private var last: CGPoint?
    /// The tab or row the pointer rests on, waiting to open.
    @ObservationIgnored private var resting: Rest?
    @ObservationIgnored private var spring: Task<Void, Never>?

    public init() {}

    /// The window draws tab `tabId` with these plates (by pane id). During a drag the preview follows
    /// (a tab opened under the pointer).
    public func show(_ plates: [String: CGRect], of tabId: String?) {
        self.plates = plates
        platesTab = tabId
        if let last { update(at: last) }
    }

    /// A drag of `paneId`, a pane of the selected workspace, begins at `point`. `springs`: a rest on a tab
    /// opens it; only for a drag that goes on when its header leaves the window with its tab.
    public func begin(_ paneId: String, model: AppModel, at point: CGPoint, springs: Bool) {
        finish(taken: false)
        guard let machine = model.window.selectedWorkspace?.machineId else { return }
        self.model = model
        machineId = machine
        self.springs = springs
        self.paneId = paneId
        model.window.carriedPane = WindowState.CarriedPane(machineId: machine, paneId: paneId)
        moved(to: point)
    }

    public func moved(to point: CGPoint) {
        guard paneId != nil else { return }
        last = point
        update(at: point)
    }

    /// Let go at `point`: the command letting go there runs, if there is one. Whether one was sent.
    @discardableResult
    public func release(at point: CGPoint) -> Bool {
        guard let paneId, let model else { return false }
        let command = carried(paneId).flatMap { p in target(p, at: point).flatMap { TouchDrop.command(.pane(p), $0.outcome) } }
        finish(taken: command != nil)
        guard let command else { return false }
        Task {
            switch command {
            case let .swap(machine, pane, other): await model.swapPane(machine, pane, with: other)
            case let .move(machine, pane, destination): await model.movePane(machine, pane, to: destination, following: true)
            case .moveTab: break
            }
        }
        return true
    }

    /// Cancelled (Esc, the window or the app lost the focus, the grid went away): nothing is sent.
    public func cancel() { finish(taken: false) }

    private func finish(taken: Bool) {
        spring?.cancel()
        spring = nil
        resting = nil
        last = nil
        guard paneId != nil else { return }
        paneId = nil
        preview = nil
        model?.window.carriedPane = nil
        model?.window.paneDropRow = nil
        model?.window.endSpringOpen(taken: taken)
    }

    private func update(at point: CGPoint) {
        guard let paneId else { return }
        let p = carried(paneId).flatMap { target($0, at: point) }
        if p != preview {
            preview = p
            let row = p.flatMap { $0.outcome.accepted ? $0.row : nil }
            if model?.window.paneDropRow != row { model?.window.paneDropRow = row }
        }
        // A rest on a tab other than the one shown opens it; on a row the pane can go to (or its own), that
        // workspace.
        let candidate = springs ? rest(at: point) : nil
        guard candidate != resting else { return }
        resting = candidate
        spring?.cancel()
        spring = nil
        guard let candidate else { return }
        let delay = springDelay
        spring = Task { [weak self] in
            try? await Task.sleep(for: delay)
            guard !Task.isCancelled else { return }
            self?.springOpen(candidate)
        }
    }

    private func rest(at point: CGPoint) -> Rest? {
        guard let model, let paneId else { return nil }
        if let row = rowFrames().first(where: { $0.frame.contains(point) }) {
            guard row.workspace != model.window.selectedWorkspace, let p = carried(paneId),
                  let o = TouchDrop.overWorkspace(p, workspace: row.workspace.workspaceId, machineId: row.workspace.machineId,
                                                  toWorkspace: model.canMovePane(machineId, paneId, toWorkspace: row.workspace)),
                  o == .home || o.accepted else { return nil }
            return .workspace(row)
        }
        let over = tabFrames().first(where: { $0.value.contains(point) })?.key
        return over == nil || over == model.displayedTab?.id ? nil : over.map(Rest.tab)
    }

    private func springOpen(_ rest: Rest) {
        guard paneId != nil, resting == rest, let model else { return }
        switch rest {
        case .tab(let tabId): springOpen(tabId)
        case .workspace(let row):
            resting = nil
            spring = nil
            model.window.springOpen(workspace: row.workspace, row: row.rowId)
            if let last { update(at: last) }
        }
    }

    /// Opens `tabId`, a tab of the workspace shown.
    private func springOpen(_ tabId: String) {
        guard paneId != nil, let model, let shown = model.window.selectedWorkspace,
              shown.machineId == machineId, let tab = model.catalog.catalog(machineId)?.tab(tabId),
              tab.workspaceId == shown.workspaceId else { return }
        resting = nil
        spring = nil
        model.window.springOpen(tabId, in: tab.workspaceId)
        if let last { update(at: last) }
    }

    /// The pane dragged, with what its runtime offers for it now (nil: gone from the catalog).
    private func carried(_ paneId: String) -> TouchDrop.Pane? {
        guard let model, let tab = model.catalog.catalog(machineId)?.pane(paneId)?.tabId else { return nil }
        return TouchDrop.Pane(machineId: machineId, paneId: paneId, tabId: tab, move: model.canMovePane(machineId, paneId),
                              workspaceId: model.catalog.catalog(machineId)?.pane(paneId)?.workspaceId)
    }

    private func target(_ p: TouchDrop.Pane, at point: CGPoint) -> Preview? {
        guard let model, let shownRef = model.window.selectedWorkspace else { return nil }
        let shown = shownRef.machineId
        // A workspace's row: a new tab there.
        if let row = rowFrames().first(where: { $0.frame.contains(point) }) {
            guard !p.move.isHidden, let o = TouchDrop.overWorkspace(
                p, workspace: row.workspace.workspaceId, machineId: row.workspace.machineId,
                toWorkspace: model.canMovePane(p.machineId, p.paneId, toWorkspace: row.workspace)), o != .home else { return nil }
            return Preview(outcome: o, rect: row.frame, row: row.workspace)
        }
        // ＋ and the tab capsules: `pane.move` (nothing where the runtime has none). ＋ is the shown workspace's.
        if let r = newTabFrame(), r.contains(point) {
            return p.move.isHidden ? nil : Preview(outcome: TouchDrop.overNewTab(
                p, machineId: shown, workspace: shownRef.workspaceId,
                toWorkspace: model.canMovePane(p.machineId, p.paneId, toWorkspace: shownRef)), rect: r)
        }
        if let hit = tabFrames().first(where: { $0.value.contains(point) }) {
            guard !p.move.isHidden else { return nil }
            let o = TouchDrop.overTab(p, tab: hit.key, machineId: shown, moveTo: model.canMovePane(p.machineId, p.paneId, toTab: hit.key))
            return o == .home ? nil : Preview(outcome: o, rect: hit.value)
        }
        // A plate of the tab shown (only plates the window draws for it now). The fold threshold is
        // touch's: with a pointer every side fits.
        guard let tab = model.displayedTab, tab.id == platesTab,
              let hit = plates.first(where: { $0.value.contains(point) }) else { return nil }
        let r = hit.value
        let offered = shown == p.machineId ? model.paneDropTarget(p.machineId, p.paneId, overTab: tab.id) : PaneDropTarget.none
        guard let o = TouchDrop.overPlate(p, plate: hit.key, tab: tab.id, layout: tab.layout, machineId: shown,
                                          x: (point.x - r.minX) / max(1, r.width), y: (point.y - r.minY) / max(1, r.height),
                                          target: offered, fits: { _ in true }) else { return nil }
        switch o {
        case .swap: return Preview(outcome: o, rect: r)
        case let .beside(_, _, d): return Preview(outcome: o, rect: Self.half(r, d))
        case .refused: return Preview(outcome: o, rect: CGRect(x: r.minX, y: r.minY, width: r.width, height: r.height / 2))
        case .home, .tab, .newTab, .newTabIn, .reorder: return nil
        }
    }

    /// The half of `r` on side `d`.
    static func half(_ r: CGRect, _ d: PaneDirection) -> CGRect {
        switch d {
        case .left: CGRect(x: r.minX, y: r.minY, width: r.width / 2, height: r.height)
        case .right: CGRect(x: r.midX, y: r.minY, width: r.width / 2, height: r.height)
        case .up: CGRect(x: r.minX, y: r.minY, width: r.width, height: r.height / 2)
        case .down: CGRect(x: r.minX, y: r.midY, width: r.width, height: r.height / 2)
        }
    }
}

extension WindowState {
    /// How long a carried pane rests on a tab before the tab opens (`springOpen`): with a pointer
    /// (`PanePointerDrag`) and by touch.
    public nonisolated static let springDelay: Duration = .milliseconds(500)
}
