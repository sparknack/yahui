import AppState
import Foundation

/// What a Home row's long-press menu holds (design: Context menus; the Mac sidebar's row menus).
public enum HomeRowMenu: Equatable, Sendable {
    /// A workspace, a workspace with linked worktrees, or a Groups member: the Mac sidebar's
    /// workspace menu (`WorkspaceMenu`).
    case workspace(WorkspaceRef)
    /// A Needs-you row: its agent's pane (Rename Pane…, then `HomeActions.agentCommands`).
    case agent(rowId: String, machineId: String, paneId: String)
    /// A project, a machine's Home group or a machine under a project: New Workspace… on its machine.
    case newWorkspace(machineId: String?)
    /// An unplaced terminal (`HomeActions.terminalItems`).
    case terminal(machineId: String, terminalId: String)
    /// Nothing to act on (also an Unplaced group).
    case empty
}

/// What a left swipe on a Home row shows, in order from the trailing edge.
public enum HomeSwipe: Equatable, Sendable {
    /// Close Workspace… (it confirms).
    case close
    /// Remove Worktree… (it confirms).
    case remove
    /// The menu's other commands as an action sheet (the iPad's sidebar).
    case more
}

/// Which actions a Home row offers. The sources' capabilities decide, through the availability
/// the same commands have on the Mac (`AppModel.entry`); never the backend's name.
@MainActor public enum HomeActions {
    /// The sidebar row a Home row stands for: a workspace's own line under its worktrees is
    /// `<id>#self`, a Needs-you row `needs/<agent row>`.
    public static func sidebarRowId(_ row: HomeRow) -> String {
        if let agent = HomeModel.needsAgent(row.id) { return agent }
        if row.id.hasSuffix("#self") { return String(row.id.dropLast(5)) }
        return row.id
    }

    /// The row's menu. `sidebar`: the sidebar row it stands for (`sidebarRowId`); `agentPane`: a
    /// Needs-you row's pane.
    public static func menu(for row: HomeRow, sidebar: SidebarRow?, agentPane: String?) -> HomeRowMenu {
        // A Needs-you row of an agent in a pane: its pane's commands (an agent in no pane: its terminal's, below).
        if HomeModel.needsAgent(row.id) != nil, case .workspace(let ref) = row.kind {
            guard let agentPane else { return .empty }
            return .agent(rowId: sidebarRowId(row), machineId: ref.machineId, paneId: agentPane)
        }
        if case .workspace(let ref) = row.kind { return .workspace(ref) }
        if case let .terminal(m, t) = row.kind { return .terminal(machineId: m, terminalId: t) }
        guard let sidebar else { return .empty }
        switch sidebar.kind {
        case .workspace:
            guard let m = sidebar.machineId, let w = sidebar.workspaceId else { return .empty }
            return .workspace(WorkspaceRef(machineId: m, workspaceId: w))
        case .project, .home, .machine:
            return .newWorkspace(machineId: sidebar.machineId)
        case .agent:
            return .empty
        }
    }

    /// A Needs-you row's registry commands after Rename Pane…, in order: Mute Pane (the row leaves Needs You
    /// once the catalog carries the mute; no swipe, which holds only destructive actions), then Close Pane.
    public static let agentCommands: [ShortcutCommand] = [.toggleMutePane, .closePane]

    /// The workspace menu's registry commands that More lists, in the menu's order. Close
    /// Workspace… has its own swipe button.
    public static let moreCommands: [ShortcutCommand] = [
        .newTab, .newWorkspace, .renameWorkspace, .moveWorkspaceUp, .moveWorkspaceDown,
        .newWorktree, .openWorktree, .copyPath, .removeWorktree
    ]

    /// More's items: the commands that can run now. An action sheet has no disabled rows, so a
    /// disabled one is left out here; the long-press menu shows it disabled with its reason.
    public static func more(_ availability: (ShortcutCommand) -> Availability) -> [ShortcutCommand] {
        moreCommands.filter { availability($0).isEnabled }
    }

    /// A left swipe: only on workspace rows, each action only while the source can carry it out now
    /// (the long-press menu says why it can't). On iPhone the destructive ones alone: Close
    /// Workspace…, and on a linked worktree Remove Worktree… beside it. In the iPad's sidebar
    /// (`sidebar`) Close Workspace…, then More (its items are read when it opens).
    public static func swipes(_ menu: HomeRowMenu, close: Availability, remove: Availability, sidebar: Bool) -> [HomeSwipe] {
        guard case .workspace = menu else { return [] }
        let closing: [HomeSwipe] = close.isEnabled ? [.close] : []
        if sidebar { return closing + [.more] }
        return closing + (remove.isEnabled ? [.remove] : [])
    }

    /// What an unplaced terminal's menu holds, in order, before each is asked whether it runs now: the terminal
    /// is placed into a tab (Open in New Tab; beside or below the tab's focused pane, as the pane switcher's
    /// splits) or ended.
    public enum TerminalItem: Equatable, Sendable {
        case openInNewTab, openBeside, openBelow, end
    }

    public static let terminalItems: [TerminalItem] = [.openInNewTab, .openBeside, .openBelow, .end]

    /// The iPhone Home lists with New Workspace… ("+") in the navigation bar: Machines and Projects.
    /// Needs you lists agents and Groups a group's members; the iPad's sidebar has it over every list.
    public static func offersNewWorkspace(on tab: HomeTab) -> Bool { tab == .all || tab == .machines || tab == .projects }
}
