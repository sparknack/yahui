import Foundation

/// Next / Previous Workspace from the keyboard (pure; tested; for every platform's keyboard). A step key pressed with
/// its chord's modifiers held starts a pending switch to the workspace after or before the current one in the
/// sidebar's order (wrapping); each further step, either direction, moves the target from the pending one. While it is
/// pending only the sidebar's capsule follows it: the window, its keyboard and the hubs stay with the current
/// workspace. The switch is made when the held modifiers no longer contain the last step's chord's (the user lets go),
/// or first when another key is pressed; Escape, the app or the window no longer active and a mouse down cancel it. A
/// step with no modifier held (a menu item clicked, a chord without modifiers, the control channel) switches at once.
public struct WorkspaceStepping: Equatable, Sendable {
    public struct Pending: Equatable, Sendable {
        public var target: WorkspaceRef
        /// The modifiers of the last step's chord: the switch is made once one of them is let go.
        public var modifiers: KeyChord.Modifiers
    }

    public private(set) var pending: Pending?

    public init() {}

    public var target: WorkspaceRef? { pending?.target }

    /// The workspace `offset` places from `from` in `order`, wrapping; from before the first when `from` is not in it.
    public static func neighbour(_ offset: Int, of from: WorkspaceRef?, in order: [WorkspaceRef]) -> WorkspaceRef? {
        guard !order.isEmpty else { return nil }
        let i = from.flatMap { order.firstIndex(of: $0) } ?? -1
        return order[((i + offset) % order.count + order.count) % order.count]
    }

    /// A step key (`offset` 1: Next, -1: Previous) pressed with `modifiers`, its chord's, held. Returns the workspace
    /// to select now: the step's own when no modifier is held, nil while the switch is pending.
    public mutating func step(_ offset: Int, modifiers: KeyChord.Modifiers, order: [WorkspaceRef], current: WorkspaceRef?) -> WorkspaceRef? {
        guard let next = Self.neighbour(offset, of: pending?.target ?? current, in: order) else { return nil }
        guard !modifiers.isEmpty else {
            pending = nil
            return next
        }
        pending = Pending(target: next, modifiers: modifiers)
        return nil
    }

    /// The modifiers held are now `held`: once they no longer contain the pending chord's, the switch is made.
    /// Returns the workspace to select (nil: still pending, nothing pending, or the target is `current`).
    public mutating func modifiersChanged(_ held: KeyChord.Modifiers, current: WorkspaceRef?) -> WorkspaceRef? {
        guard let p = pending, !held.isSuperset(of: p.modifiers) else { return nil }
        return commit(current: current)
    }

    /// The switch made now (another key pressed while it is pending: the switch first, then that key).
    public mutating func commit(current: WorkspaceRef?) -> WorkspaceRef? {
        guard let p = pending else { return nil }
        pending = nil
        return p.target == current ? nil : p.target
    }

    /// Nothing switched. Returns whether a switch was pending.
    @discardableResult
    public mutating func cancel() -> Bool {
        guard pending != nil else { return false }
        pending = nil
        return true
    }

    /// The line the sidebar's capsule is lifted onto while a switch to `target` is pending: the target's row when
    /// `items` draw it, else its nearest drawn ancestor's (a folded project or machine header, a runtime's header);
    /// nil when none is drawn (a filtered list). Nothing is unfolded for it.
    public static func liftedLine(_ items: [SidebarItem], target: WorkspaceRef, tree: SidebarTree) -> String? {
        guard let row = tree.allRows.first(where: { $0.kind == .workspace && $0.machineId == target.machineId && $0.workspaceId == target.workspaceId })
        else { return nil }
        if let own = items.first(where: { $0.kind == .row && $0.row?.id == row.id }) { return own.id }
        for id in tree.path(to: row.id).dropLast().reversed() {
            if let up = items.first(where: { ($0.kind == .row || $0.kind == .machine) && $0.row?.id == id }) { return up.id }
        }
        guard let runtime = row.runtimeId else { return nil }
        return items.first { $0.kind == .machine && $0.row?.machineId == target.machineId && $0.row?.runtimeId == runtime }?.id
    }
}

extension SidebarPeek {
    /// The collapsed sidebar's panel is shown: by its own pointer rules (`visible`), or while a workspace switch is
    /// pending (`stepping`), so the capsule's travel can be seen; it goes when the switch is made or cancelled.
    public static func panelShown(visible: Bool, stepping: Bool) -> Bool { visible || stepping }
}

extension AppModel {
    /// Next / Previous Workspace from the keyboard with `modifiers`, its chord's, held (`WorkspaceStepping`): pending
    /// while they are held, at once without.
    public func stepWorkspace(_ offset: Int, modifiers: KeyChord.Modifiers) {
        var s = workspaceStepping
        let now = s.step(offset, modifiers: modifiers, order: workspaceOrder, current: window.selectedWorkspace)
        if s != workspaceStepping { workspaceStepping = s }
        if let now { select(workspace: now) }
    }

    /// The modifiers held changed: a pending switch is made once its chord's are let go.
    public func workspaceStepModifiers(_ held: KeyChord.Modifiers) {
        guard workspaceStepping.pending != nil else { return }
        var s = workspaceStepping
        let now = s.modifiersChanged(held, current: window.selectedWorkspace)
        if s != workspaceStepping { workspaceStepping = s }
        if let now { select(workspace: now) }
    }

    /// A pending switch made now, before another key's command runs.
    public func commitWorkspaceStep() {
        guard workspaceStepping.pending != nil else { return }
        var s = workspaceStepping
        let now = s.commit(current: window.selectedWorkspace)
        workspaceStepping = s
        if let now { select(workspace: now) }
    }

    /// A pending switch dropped (Escape, the window or the app no longer active, a mouse down). Returns whether one was.
    @discardableResult
    public func cancelWorkspaceStep() -> Bool {
        guard workspaceStepping.pending != nil else { return false }
        workspaceStepping.cancel()
        return true
    }

    /// The agent row of the pane the user is on in this window (its focused pane, or the one shown alone); nil when
    /// that pane runs no agent.
    public var focusedAgentRow: String? { shownAgentRow() }

    /// The row the sidebar's selection capsule is on in the list of `filter` (`searching`: a search's list). Needs
    /// You's own list draws agents only: the capsule is on the agent of the window's focused pane, and moves with the
    /// focus to another pane, tab or workspace (none when that pane runs no agent, or its group is folded). Every
    /// other list: the selected row.
    public func capsuleRowId(filter: SidebarFilter, searching: Bool) -> String? {
        filter == .needsYou && !searching ? focusedAgentRow : window.selectedRowId
    }
}
