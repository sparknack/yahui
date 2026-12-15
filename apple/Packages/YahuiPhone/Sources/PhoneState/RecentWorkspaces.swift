import AppState
import Foundation
import Observation

/// The workspaces this device showed, most recent first, each with the pane it showed last: the
/// Recent Workspaces under the pane switcher and the tab list. Kept on the device (its preferences),
/// never sent to a hub.
@MainActor @Observable public final class RecentWorkspaces {
    public struct Visit: Codable, Equatable, Sendable {
        public var workspace: WorkspaceRef
        /// The pane shown last in it (nil: the workspace had no pane to show).
        public var paneId: String?

        public init(workspace: WorkspaceRef, paneId: String?) {
            self.workspace = workspace
            self.paneId = paneId
        }
    }

    /// Most recent first, one per workspace.
    public private(set) var visits: [Visit]

    @ObservationIgnored private let storage: PreferenceStorage
    public static let key = "yahui.phone.recents"
    /// How many are kept: more than a column shows, so a group's column still fills from older visits.
    static let kept = 40
    /// How many capsules a column shows.
    public static let shown = 5

    public init(storage: PreferenceStorage) {
        self.storage = storage
        visits = storage.load([Visit].self, forKey: Self.key) ?? []
    }

    /// The pane screen shows `paneId` of `workspace`: the workspace moves to the front with it.
    public func visit(_ workspace: WorkspaceRef, paneId: String?) {
        let v = Visit(workspace: workspace, paneId: paneId)
        guard visits.first != v else { return }
        visits.removeAll { $0.workspace == workspace }
        visits.insert(v, at: 0)
        if visits.count > Self.kept { visits.removeLast(visits.count - Self.kept) }
        storage.save(visits, forKey: Self.key)
    }

    /// The pane shown last in `workspace`.
    public func pane(of workspace: WorkspaceRef) -> String? {
        visits.first { $0.workspace == workspace }?.paneId
    }

    /// Most recent first, without `current`, only those `keep` takes, at most `shown`.
    public func list(excluding current: WorkspaceRef, where keep: (WorkspaceRef) -> Bool) -> [Visit] {
        Array(visits.filter { $0.workspace != current && keep($0.workspace) }.prefix(Self.shown))
    }

    // MARK: The switchers' columns

    /// A recent workspace as an entry shows it: its name, and its machine's as the rest of the app
    /// names that machine (`AppModel.machineName`: the name this device showed last when the connection does
    /// not list it, never its id).
    public struct Entry: Equatable, Sendable {
        public var workspace: WorkspaceRef
        public var name: String
        public var machine: String
    }

    /// The entry for `workspace`.
    public static func entry(_ workspace: WorkspaceRef, model: AppModel) -> Entry {
        Entry(workspace: workspace, name: model.workspaceName(model.catalog.workspace(workspace)),
              machine: model.machineName(workspace.machineId))
    }

    /// The recent workspaces under the pane switcher's layout and the tab list's tabs: every
    /// workspace (left), and, when the current workspace is in a Workspace Group that has a recent
    /// workspace to show, that group's (right).
    public struct Columns: Equatable {
        public var all: [Entry]
        /// The current workspace's group, when it has an entry (nil: one column, across the width).
        public var group: SidebarGroupRow?
        public var inGroup: [Entry]
        /// No recent workspace to show (the section is left out).
        public var isEmpty: Bool { all.isEmpty && inGroup.isEmpty }
    }

    /// The group whose column shows beside the recent workspaces: the one the Groups tab shows
    /// (`PhoneNavigation.group`) when it holds the current workspace, else the first in the
    /// projection's order that holds it; nil when none does.
    public static func group(of current: WorkspaceRef, groups: [SidebarGroupRow], chosen: String?) -> SidebarGroupRow? {
        let holding = groups.filter { $0.holds(current) }
        return holding.first { $0.id == chosen } ?? holding.first
    }

    /// The columns for the switchers of `current`: workspaces the catalogs still have. A group with no
    /// recent workspace to show besides the current one has no column (a title over nothing).
    public func columns(current: WorkspaceRef, model: AppModel, chosenGroup: String?) -> Columns {
        let known = { (r: WorkspaceRef) in model.catalog.workspace(r) != nil }
        let entries = { (visits: [Visit]) in visits.map { Self.entry($0.workspace, model: model) } }
        let all = entries(list(excluding: current, where: known))
        guard let g = Self.group(of: current, groups: model.sidebar.tree.groups, chosen: chosenGroup) else {
            return Columns(all: all, group: nil, inGroup: [])
        }
        let members = Set(g.members.compactMap { r in r.machineId.flatMap { m in r.workspaceId.map { WorkspaceRef(machineId: m, workspaceId: $0) } } })
        let inGroup = entries(list(excluding: current, where: { members.contains($0) && known($0) }))
        return Columns(all: all, group: inGroup.isEmpty ? nil : g, inGroup: inGroup)
    }

    /// The pane a capsule opens: the one shown last while the workspace still has it, else the
    /// workspace's own (its remembered or active tab's focused pane).
    public func paneToOpen(_ workspace: WorkspaceRef, model: AppModel) -> String? {
        if let p = pane(of: workspace), let pane = model.catalog.catalog(workspace.machineId)?.pane(p),
           pane.workspaceId == workspace.workspaceId {
            return p
        }
        let tabs = model.shownTabs(workspace)
        return model.window.displayedTab(in: tabs, workspace: model.catalog.workspace(workspace))
            .flatMap { model.window.focusedPane(in: $0) }
    }

    /// A capsule tapped (or let go on): `workspace` on the pane it showed last (else its own), in
    /// place of the shown workspace, without going back to Home.
    public func open(_ workspace: WorkspaceRef, model: AppModel, nav: PhoneNavigation) {
        if let p = pane(of: workspace), let pane = model.catalog.catalog(workspace.machineId)?.pane(p),
           pane.workspaceId == workspace.workspaceId {
            model.window.selectTab(pane.tabId, in: workspace.workspaceId)
            model.window.focusPane(p, in: pane.tabId)
        }
        nav.switchWorkspace(to: workspace)
    }
}
