import AppState
import Foundation
import Observation

/// Home's tabs (the tab bar of the HIG; the iPad sidebar's filter chips, `HomeChip`): everything (the projects on
/// several machines and every machine's workspaces), the agents that wait on the user, projects on several machines,
/// every machine's own workspaces, a Workspace Group's members (only while there is a group). Settings is not a tab
/// (the gear above the lists on iPhone, in the sidebar's foot on iPad), nor is search: one search field over every
/// list searches everything.
public enum HomeTab: String, Codable, CaseIterable, Sendable {
    case all, needsYou, projects, machines, groups
}

/// What the Needs you tab lists, chosen in the column over its tab bar item: the agents that wait
/// on the user, or the workspaces shown in the last 24 hours on any device (`AppModel.recentWorkspaces`).
public enum NeedsList: String, Codable, CaseIterable, Sendable {
    case needsYou, recent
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
        /// The tab's raw value: one that is not a tab (an earlier build's search or settings tab) reads as All, and
        /// the rest of the saved state is kept.
        var tab: String?
        /// Each tab's stack, by the tab's raw value.
        var paths: [String: [PhoneRoute]]?
        /// machine/pane -> "chat" | "terminal": the user's choice per pane.
        var modes: [String: String] = [:]
        /// Home's open groups (projects, machines under a project).
        var expanded: [String]?
        /// The Groups tab's group (`SidebarGroupRow.id`).
        var group: String?
        /// What the Needs you tab lists (absent: Needs you).
        var needs: NeedsList?
    }

    /// The Home tab shown. Another tab ends the list's edit state (`reordering`).
    public var tab: HomeTab {
        didSet {
            guard tab != oldValue else { return }
            reordering = nil
            followJumpBack()
            save()
        }
    }
    /// The Home list in its edit state (Reorder in a workspace row's menu: the drag handles, Done). Not kept: it
    /// ends with Done, when its screen is left (another tab, a screen pushed over the list, the layout handed to
    /// the window) and when the app goes to the background (`endReorder`).
    public private(set) var reordering: HomeTab?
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
    /// What the Needs you tab lists; its tab bar item shows the choice.
    public private(set) var needs: NeedsList
    /// The Needs you tab's column (Needs you, Recent) is up.
    public var needsPickerOpen = false
    /// The tab list (pull down on the tab capsule) is open.
    public var tabListOpen = false
    /// The pane switcher (Switch Pane…, or a drag from the pane button) is open.
    public var paneSwitcherOpen = false
    /// The pane button's menu (New Tab, Split, Switch Pane…) is open.
    public var paneMenuOpen = false
    /// The way back after a jump to a Herdr address (PaneJump.swift): the Pane menu offers it while the screens
    /// stay in the workspace jumped to. Not kept.
    public internal(set) var jumpBack: JumpBack?
    /// Home's one search text (`HomeModel.content`): every tab's list, and the iPad's sidebar, show its hits. A new
    /// text drops the keyboard's highlight. Not kept.
    public var search = "" {
        didSet { if search != oldValue { searchHighlight = nil } }
    }
    /// The hit a hardware keyboard's ↓ ↑ put the highlight on (HomeSearch.swift); nil: none chosen yet.
    public internal(set) var searchHighlight: String?
    /// The keyboard is in Home's search field: the Search command (⇧⌘F) puts it there, Esc in an empty field takes
    /// it out; the field's own focus follows it both ways.
    public var searchFocused = false
    /// Where the shown list scrolls to once (a machine or a project hit opened: `open(_:model:opensPanes:)`).
    public internal(set) var reveal: HomeReveal?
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
        // First launch: All; later ones the tab the user was in.
        tab = s.tab.flatMap(HomeTab.init(rawValue:)) ?? .all
        paths = Dictionary(uniqueKeysWithValues: (s.paths ?? [:]).compactMap { k, v in HomeTab(rawValue: k).map { ($0, v) } })
        modes = s.modes
        expanded = Set(s.expanded ?? [])
        group = s.group
        needs = s.needs ?? .needsYou
    }

    public func path(for tab: HomeTab) -> [PhoneRoute] { paths[tab] ?? [] }

    public func setPath(_ path: [PhoneRoute], for tab: HomeTab) {
        guard self.path(for: tab) != path else { return }
        // A screen over the list in its edit state (or a stack set for a fold) leaves that state.
        if reordering == tab { reordering = nil }
        paths[tab] = path.isEmpty ? nil : path
        followJumpBack()
        save()
    }

    /// Reorder: the shown tab's list in its edit state, when it is the tab's own screen (nothing pushed over it)
    /// and a list that offers it (`HomeReorder.offers`). The edit state lists every workspace: a search under way is
    /// cleared.
    public func beginReorder() {
        guard HomeReorder.offers(on: tab), path(for: tab).isEmpty else { return }
        search = ""
        closePopups()
        groupPickerOpen = false
        needsPickerOpen = false
        reordering = tab
    }

    /// Done, or the app gone to the background: the list leaves its edit state.
    public func endReorder() { reordering = nil }

    /// A tap on a tab bar item, the shown one too: Groups and Needs you put their column up (or,
    /// up, take it down); any other tab takes them down. Needs you's column goes up only over its
    /// list, not over a pane screen its stack ends in.
    public func tapTab(_ t: HomeTab) {
        groupPickerOpen = t == .groups && !(tab == .groups && groupPickerOpen)
        needsPickerOpen = t == .needsYou && path(for: .needsYou).isEmpty && !(tab == .needsYou && needsPickerOpen)
        tab = t
    }

    /// Needs you or Recent picked in the Needs you tab's column: the tab lists it, its list on top.
    public func chooseNeeds(_ list: NeedsList) {
        needsPickerOpen = false
        if needs != list {
            needs = list
            save()
        }
        tab = .needsYou
        setPath([], for: .needsYou)
    }

    /// The Groups tab is in the bar: with at least one group (cached ones count), and while it
    /// is the tab shown (until `followGroups` moves it once the catalogs are current).
    public func showsGroupsTab(groups: [String]) -> Bool { !groups.isEmpty || tab == .groups }

    /// The Projects tab is in the bar only while projects are grouped across machines
    /// (`AppPreferences.groupProjects`).
    public func showsProjectsTab(grouped: Bool) -> Bool { grouped }

    /// The lists in the tab bar, in order: All first.
    public func barTabs(grouped: Bool, groups: [String]) -> [HomeTab] {
        [.all, .needsYou] + (showsProjectsTab(grouped: grouped) ? [.projects] : []) + [.machines]
            + (showsGroupsTab(groups: groups) ? [.groups] : [])
    }

    /// The list Home shows in the iPad's sidebar: the shown tab while it is in the bar, else the bar's first.
    public func sidebarTab(grouped: Bool, groups: [String]) -> HomeTab {
        let bar = barTabs(grouped: grouped, groups: groups)
        return bar.contains(tab) ? tab : bar[0]
    }

    /// A tab's stack in the iPad's sidebar: its lists only, up to the first workspace. A
    /// workspace opens beside the sidebar, so an iPhone stack that ends in one (a Duo unfolded
    /// with a workspace open) keeps its lists, and the workspace shows in the window.
    public func sidebarPath(for tab: HomeTab) -> [PhoneRoute] {
        Array(path(for: tab).prefix { if case .workspace = $0 { false } else { true } })
    }

    /// The window (iPad, the Duo laid flat) shows `ref`, picked in its sidebar or reached another
    /// way (Back / Forward, a Needs-you row, a new workspace): after a fold the iPhone's screens
    /// open on it, from the list the sidebar shows (`sidebarTab`). That tab becomes the shown one;
    /// its stack keeps its lists and ends with the workspace, in place of the one it ended with.
    public func followWindow(_ ref: WorkspaceRef, sidebarTab: HomeTab) {
        windowPick = ref
        let next = sidebarPath(for: sidebarTab) + [.workspace(ref)]
        if path(for: sidebarTab) != next { closePopups() }
        tab = sidebarTab
        setPath(next, for: sidebarTab)
    }

    /// The workspace the window showed by a pick or a move since it came on screen (not kept).
    @ObservationIgnored public private(set) var windowPick: WorkspaceRef?

    /// The layout changes between the iPhone's screens and the window. To the iPhone's screens:
    /// they open on the workspace the window was moved to, under the lists its sidebar shows by
    /// now (a list pushed or popped there replaces the stack's lists); nothing moved there, they
    /// open where they were. Either way a new window starts with no pick.
    public func layoutChanged(toWindow: Bool, sidebarTab: HomeTab) {
        defer { windowPick = nil }
        // The iPhone's list in its edit state is not on screen any more (the window's sidebar has none).
        reordering = nil
        guard !toWindow, let ref = windowPick else { return }
        followWindow(ref, sidebarTab: sidebarTab)
    }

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
    /// "no group"), the Groups tab goes and a saved Groups tab falls back to All, the first.
    public func followGroups(_ groups: [String], current: Bool) {
        guard groups.isEmpty else { return }
        groupPickerOpen = false
        if current, tab == .groups { tab = .all }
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
        followJumpBack()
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
        storage.save(Saved(tab: tab.rawValue, paths: saved, modes: modes, expanded: expanded.sorted(), group: group, needs: needs),
                     forKey: Self.key)
    }
}

extension WindowState {
    /// The layout changes between the iPhone's screens and the window (the Duo folded or
    /// unfolded, a window narrowed or widened). Each reads the focused pane its own way: the
    /// window follows Herdr's zoom (its split layout shows a zoomed tab as Herdr does), the
    /// iPhone's screens keep their own choice. So the pane the leaving layout showed focused in
    /// the displayed tab is kept as the tab's focused pane first. Coming to the window, this
    /// window's maximize of another pane is dropped, so that pane is on screen.
    public func handOver(toWindow: Bool, displayed tab: TabInfo?) {
        if let tab, let pane = focusedPane(in: tab) {
            focusPane(pane, in: tab.id)
            if toWindow, let m = maximizedPane(in: tab), m != pane { setMaximized(nil, in: tab.id) }
        }
        followsSharedZoom = toWindow
    }
}
