import AppState
import Foundation
import Observation

/// Home's tabs (the tab bar of the HIG): the agents that
/// wait on the user, projects on several machines, every machine's own
/// workspaces, a Workspace Group's members (only while there is a group),
/// and Settings, the bar's detached button at the trailing end. Search is
/// not a tab: each list has its own search field.
public enum HomeTab: String, Codable, CaseIterable, Sendable {
    case needsYou, projects, machines, groups, settings
}

/// One screen of a Home tab's navigation stack (design: Workspace window ›
/// iPhone): the tab's list (the root), a group of workspaces (a project, or
/// a workspace with its linked worktrees), and a workspace's panes, one at a
/// time. The tab and the pane shown inside a workspace are the window
/// state's (`WindowState`: selected tab per workspace, focused pane per tab),
/// shared with the Mac app's model.
public enum PhoneRoute: Hashable, Codable, Sendable {
    case group(rowId: String, title: String)
    case workspace(WorkspaceRef)
}

/// The Home tab shown, each tab's navigation stack, the pane's chat/terminal
/// choice and what the pane screen shows over itself; persisted so that
/// reopening the app returns to the same tab and pane.
@MainActor @Observable public final class PhoneNavigation {
    struct Saved: Codable, Equatable {
        /// The tab's raw value: one that is not a tab (an earlier build's search tab) reads as Needs
        /// you, and the rest of the saved state is kept.
        var tab: String?
        /// Each tab's stack, by the tab's raw value.
        var paths: [String: [PhoneRoute]]?
        /// machine/pane -> "chat" | "terminal": the user's choice per pane.
        var modes: [String: String] = [:]
        /// Home's open groups (projects, machines under a project).
        var expanded: [String]?
        /// The Groups tab's group (`SidebarGroupRow.id`).
        var group: String?
    }

    /// The Home tab shown.
    public var tab: HomeTab { didSet { if tab != oldValue { save() } } }
    /// Each tab's stack (a tab keeps its own when another is shown).
    public private(set) var paths: [HomeTab: [PhoneRoute]]
    /// The shown tab's stack.
    public var path: [PhoneRoute] {
        get { path(for: tab) }
        set { setPath(newValue, for: tab) }
    }
    /// The user's chat/terminal choice per pane (machine/pane).
    public private(set) var modes: [String: String]
    /// Home's groups shown open in place (row ids; kept across launches).
    public private(set) var expanded: Set<String>
    /// The Workspace Group the Groups tab shows (`SidebarGroupRow.id`). Kept when the group is
    /// gone, so it is shown again when it comes back (`HomeModel.chosenGroup` reads it).
    public private(set) var group: String?
    /// The Groups tab's column of groups is up.
    public var groupPickerOpen = false
    /// The tab list (pull down on the tab capsule) is open.
    public var tabListOpen = false
    /// The pane switcher (Switch Pane…, or a drag from the pane button) is open.
    public var paneSwitcherOpen = false
    /// The pane button's menu (New Tab, Split, Switch Pane…) is open.
    public var paneMenuOpen = false
    /// Any of the pane screen's popups is shown.
    public var popupOpen: Bool { tabListOpen || paneSwitcherOpen || paneMenuOpen }

    public func closePopups() {
        tabListOpen = false
        paneSwitcherOpen = false
        paneMenuOpen = false
    }

    @ObservationIgnored private let storage: PreferenceStorage
    public static let key = "yahui.phone.navigation"

    public init(storage: PreferenceStorage) {
        self.storage = storage
        let s = storage.load(Saved.self, forKey: Self.key) ?? Saved()
        tab = s.tab.flatMap(HomeTab.init(rawValue:)) ?? .needsYou
        paths = Dictionary(uniqueKeysWithValues: (s.paths ?? [:]).compactMap { k, v in HomeTab(rawValue: k).map { ($0, v) } })
        modes = s.modes
        expanded = Set(s.expanded ?? [])
        group = s.group
    }

    public func path(for tab: HomeTab) -> [PhoneRoute] { paths[tab] ?? [] }

    public func setPath(_ path: [PhoneRoute], for tab: HomeTab) {
        guard self.path(for: tab) != path else { return }
        paths[tab] = path.isEmpty ? nil : path
        save()
    }

    /// A tap on a tab bar item, the shown one too: Groups puts its column up (or, up, takes it
    /// down); any other tab takes it down.
    public func tapTab(_ t: HomeTab) {
        groupPickerOpen = t == .groups && !(tab == .groups && groupPickerOpen)
        tab = t
    }

    /// The Groups tab is in the bar: with at least one group (cached ones count), and while it
    /// is the tab shown (until `followGroups` moves it once the catalogs are current).
    public func showsGroupsTab(groups: [String]) -> Bool { !groups.isEmpty || tab == .groups }

    /// The Projects tab is in the bar only while projects are grouped across machines
    /// (`AppPreferences.groupProjects`).
    public func showsProjectsTab(grouped: Bool) -> Bool { grouped }

    /// Projects not grouped: a Projects tab shown moves to Machines, where its workspaces
    /// are now. Its stack is kept for when the setting comes back on.
    public func followProjects(grouped: Bool) {
        if !grouped, tab == .projects { tab = .machines }
    }

    /// A group picked in the column: the Groups tab shows it, its list on top.
    public func chooseGroup(_ id: String) {
        groupPickerOpen = false
        if group != id {
            group = id
            save()
        }
        tab = .groups
        setPath([], for: .groups)
    }

    /// With no group left (and the catalogs current: an empty projection at launch is not
    /// "no group"), the Groups tab goes and a saved Groups tab falls back to Needs you.
    public func followGroups(_ groups: [String], current: Bool) {
        guard groups.isEmpty else { return }
        groupPickerOpen = false
        if current, tab == .groups { tab = .needsYou }
    }

    public func isExpanded(_ rowId: String) -> Bool { expanded.contains(rowId) }

    public func setExpanded(_ rowId: String, _ open: Bool) {
        guard expanded.contains(rowId) != open else { return }
        if open { expanded.insert(rowId) } else { expanded.remove(rowId) }
        save()
    }

    /// The workspace on top of the shown tab's stack.
    public var workspace: WorkspaceRef? {
        if case .workspace(let r)? = path.last { return r }
        return nil
    }

    /// Home's status slot (Network debug, else the connection pill) is shown under Home's lists, not
    /// over a workspace's panes: the pane screen says its machine's state itself (its tab capsule;
    /// Network debug under the tab strip), so a second one under the composer would repeat it.
    public var showsHomeStatus: Bool { workspace == nil }

    public func open(_ route: PhoneRoute) {
        closePopups()
        path.append(route)
    }

    /// Opens a workspace from the shown tab (its stack is the tab's list →
    /// workspace, or list → group → workspace when it came from a group).
    public func openWorkspace(_ ref: WorkspaceRef) { open(.workspace(ref)) }

    /// Another workspace in place of the shown one (the pane switcher's recent capsules): the
    /// screens under it stay, so Back leads where it led before; no workspace shown: it is opened.
    public func switchWorkspace(to ref: WorkspaceRef) {
        closePopups()
        var p = path
        if case .workspace? = p.last { p[p.count - 1] = .workspace(ref) } else { p.append(.workspace(ref)) }
        path = p
    }

    /// Every tab back to its list.
    public func popToHome() {
        guard !paths.isEmpty else { return }
        paths = [:]
        save()
    }

    public func mode(machineId: String, paneId: String) -> PaneMode? {
        modes["\(machineId)/\(paneId)"].flatMap(PaneMode.init(rawValue:))
    }

    public func setMode(_ mode: PaneMode, machineId: String, paneId: String) {
        let k = "\(machineId)/\(paneId)"
        guard modes[k] != mode.rawValue else { return }
        modes[k] = mode.rawValue
        save()
    }

    /// Keeps the model's choices (`ChatStore.modes`, machine/pane) for the next
    /// launch, whatever made them: the pane menu, the chat page's Open Terminal,
    /// and a choice dropped when an agent is started in the pane (its launch
    /// shows the chat again, after a relaunch too).
    public func followModes(_ chosen: [String: PaneMode]) {
        let m = chosen.mapValues(\.rawValue)
        guard m != modes else { return }
        modes = m
        save()
    }

    /// Drops screens whose workspace or group is gone, in every tab (only
    /// once the catalogs are current: a missing catalog is not a deletion).
    public func prune(knownWorkspaces: Set<WorkspaceRef>, knownRows: Set<String>, current: Bool) {
        guard current else { return }
        for (t, path) in paths {
            var kept: [PhoneRoute] = []
            for r in path {
                switch r {
                case .workspace(let w) where !knownWorkspaces.contains(w): break
                case .group(let id, _) where !knownRows.contains(id): break
                default: kept.append(r); continue
                }
                break
            }
            setPath(kept, for: t)
        }
    }

    private func save() {
        let saved = Dictionary(uniqueKeysWithValues: paths.map { ($0.key.rawValue, $0.value) })
        storage.save(Saved(tab: tab.rawValue, paths: saved, modes: modes, expanded: expanded.sorted(), group: group), forKey: Self.key)
    }
}
