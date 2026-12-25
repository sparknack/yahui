import Foundation
import Observation

/// A workspace across machines.
public struct WorkspaceRef: Equatable, Hashable, Sendable, Codable {
    public var machineId: String
    public var workspaceId: String

    public init(machineId: String, workspaceId: String) { self.machineId = machineId; self.workspaceId = workspaceId }
}

/// The local presentation state of one window: selection, the selected tab
/// per workspace, the focused and the maximized pane per tab, sidebar and
/// inspector visibility. None of it is a command (焦点不是命令); it is
/// restored across launches.
@MainActor @Observable public final class WindowState {
    struct Saved: Codable, Equatable {
        var selectedRowId: String?
        var selectedWorkspace: WorkspaceRef?
        var selectedTabs: [String: String] = [:]
        var focusedPanes: [String: String] = [:]
        var maximizedPanes: [String: String] = [:]
        var sidebarVisible = true
        var inspectorVisible = false
        /// Absent in a window saved before the filter row: All.
        var sidebarFilter: SidebarFilter?
    }

    public let id: String
    public private(set) var selectedRowId: String?

    /// A visible line observes its own key. A switch touches just the old
    /// and new keys, without keeping a dictionary of previously seen rows.
    public subscript(selected id: String?) -> Bool {
        guard let id else { return false }
        access(keyPath: \.[selected: id])
        return _selectedRowId == id
    }
    public subscript(picked ref: WorkspaceRef) -> Bool {
        access(keyPath: \.[picked: ref])
        return _selectedWorkspace == ref
    }
    public private(set) var selectedWorkspace: WorkspaceRef?
    /// workspace id -> tab id
    public private(set) var selectedTabs: [String: String]
    /// tab id -> pane id
    public private(set) var focusedPanes: [String: String]
    /// tab id -> pane id (local presentation only)
    public private(set) var maximizedPanes: [String: String]
    /// tab id -> panes folded by hand in this window (a flick on a gap; Pane
    /// folding): they stay folded until focused. Herdr's layout is not changed.
    /// Not persisted.
    public private(set) var foldedPanes: [String: Set<String>] = [:]
    /// tab id -> the tab's last fit in this window (`PaneFit`: what the pane
    /// area folds and stacks), the start of the next. Not persisted.
    public private(set) var paneFits: [String: PaneFit] = [:]
    /// tab id -> its panes, most recently focused first (which panes stay
    /// shown when not all fit). Not persisted.
    private var recents: [String: [String]] = [:]
    public var sidebarVisible: Bool { didSet { save() } }
    public var inspectorVisible: Bool { didSet { save() } }
    /// What the sidebar's list shows. Changing it changes only the list: the
    /// selected workspace and what the window shows stay.
    public private(set) var sidebarFilter: SidebarFilter
    /// Whether the window is on screen (not hidden, minimized or occluded)
    /// and the app is not hidden or in the background; the platform's shell
    /// sets it, what is on screen (`OnScreen`) reads it first. On the Mac it
    /// follows the window's occlusion: after a wake with the screen locked
    /// the window stays occluded, so nothing is on screen until it shows,
    /// and the client is told then. Not persisted.
    public var windowVisible = true
    /// The user is at this window: the Mac's window is key; the iPhone's and iPad's app is active. A `done` on
    /// screen counts as looked at only then (SeenMarks.swift). The platform's shell sets it; false until it
    /// does. Not persisted.
    public var windowActive = false
    /// The focused pane of a tab zoomed in Herdr is the zoomed pane (the
    /// split layouts of the Mac and iPad). The iPhone, which shows one pane
    /// at a time, keeps its own. Not persisted.
    public var followsSharedZoom = true
    /// The last workspace the user was taken into: one New Workspace or New Worktree made, one Open
    /// Worktree opened, or a notice's Show. A layout that shows one workspace at a time (the
    /// iPhone) opens it; a window shows its selection anyway. A selection that moves for another
    /// reason (the shown workspace closed) asks nothing. Not persisted.
    public private(set) var openRequest: OpenRequest? = nil
    /// `number` tells two requests for the same workspace apart.
    public struct OpenRequest: Equatable, Sendable {
        public let workspace: WorkspaceRef
        public let number: Int
    }
    /// The tab to show again when a drag that sprang tabs open ends without a drop taken
    /// (`springOpen`, PaneDrops.swift). Not persisted.
    struct SpringReturn: Equatable {
        var workspaceId: String
        var tabId: String?
        var workspace: WorkspaceRef?
        var rowId: String?
    }
    @ObservationIgnored var springReturn: SpringReturn?
    /// The pane a drag carries (pointer or touch) while it is under way: the sidebar dims the rows it
    /// cannot go to (`AppModel.dimsWhileCarrying`) and they return in the frame the drag ends.
    public var carriedPane: CarriedPane?
    /// The sidebar row of the workspace a pointer drag of `carriedPane` would drop into now (a new tab there).
    public var paneDropRow: WorkspaceRef?
    public struct CarriedPane: Equatable, Sendable {
        public let machineId: String
        public let paneId: String
        public init(machineId: String, paneId: String) { self.machineId = machineId; self.paneId = paneId }
    }

    /// After every change (the model records Back / Forward history from it).
    @ObservationIgnored public var onChange: (() -> Void)?

    @ObservationIgnored private let storage: PreferenceStorage

    public init(id: String = "main", storage: PreferenceStorage) {
        self.id = id
        self.storage = storage
        let s = storage.load(Saved.self, forKey: PreferenceKey.window(id)) ?? Saved()
        selectedRowId = s.selectedRowId
        selectedWorkspace = s.selectedWorkspace
        selectedTabs = s.selectedTabs
        focusedPanes = s.focusedPanes
        maximizedPanes = s.maximizedPanes
        sidebarVisible = s.sidebarVisible
        inspectorVisible = s.inspectorVisible
        sidebarFilter = s.sidebarFilter ?? .all
    }

    public func setSidebarFilter(_ filter: SidebarFilter) {
        guard filter != sidebarFilter else { return }
        sidebarFilter = filter
        save()
    }

    /// Selects a sidebar row; a workspace row (or an agent's workspace) also
    /// becomes the displayed workspace.
    public func select(row: SidebarRow?, workspace: WorkspaceRef?) { select(rowId: row?.id, workspace: workspace) }

    func select(rowId new: String?, workspace: WorkspaceRef?) {
        let old = selectedRowId
        if old != new {
            withMutation(keyPath: \.[selected: old]) {
                withMutation(keyPath: \.[selected: new]) { selectedRowId = new }
            }
        }
        if selectedWorkspace != workspace {
            func selectNew() {
                if let workspace {
                    withMutation(keyPath: \.[picked: workspace]) { selectedWorkspace = workspace }
                } else { selectedWorkspace = nil }
            }
            if let old = selectedWorkspace { withMutation(keyPath: \.[picked: old]) { selectNew() } }
            else { selectNew() }
        }
        save()
    }

    /// Asks the layout to open `ref` (`openRequest`).
    func requestOpen(_ ref: WorkspaceRef) {
        openRequest = OpenRequest(workspace: ref, number: (openRequest?.number ?? 0) + 1)
    }

    public func selectTab(_ tabId: String, in workspaceId: String) {
        guard selectedTabs[workspaceId] != tabId else { return }
        selectedTabs[workspaceId] = tabId
        save()
    }

    /// The workspace shows `tabId` again (nil: the tab it shows when none was selected).
    func restoreTab(_ tabId: String?, in workspaceId: String) {
        guard selectedTabs[workspaceId] != tabId else { return }
        selectedTabs[workspaceId] = tabId
        save()
    }

    /// Focuses a pane; a folded one opens (the focused pane never folds). `inPane`: a click or tap in the pane's own
    /// content moved the focus there (`lastFocusMove`).
    public func focusPane(_ paneId: String, in tabId: String, inPane: Bool = false) {
        unfold(paneId, in: tabId)
        if recents[tabId]?.first != paneId {
            recents[tabId] = [paneId] + (recents[tabId] ?? []).filter { $0 != paneId }
        }
        guard focusedPanes[tabId] != paneId else { return }
        focusedPanes[tabId] = paneId
        lastFocusMove = FocusMove(number: lastFocusMove.number + 1, inPane: inPane)
        save()
    }

    /// The last move of a tab's focused pane, counted. A move made by a click or tap in the pane's own content
    /// (`inPane`) leaves the keyboard to the view under it, which takes it (a message box, a terminal) or puts it away
    /// (a conversation); the keyboard follows any other move (`Shell.keyboardFollowsFocus`). Not persisted.
    public struct FocusMove: Equatable, Sendable {
        public let number: Int
        public let inPane: Bool
    }
    @ObservationIgnored public private(set) var lastFocusMove = FocusMove(number: 0, inPane: false)

    /// Toggles the maximized pane of a tab (this window only).
    public func toggleMaximized(_ paneId: String, in tabId: String) {
        setMaximized(maximizedPanes[tabId] == paneId ? nil : paneId, in: tabId)
    }

    /// Sets or clears the tab's maximized pane (this window only).
    public func setMaximized(_ paneId: String?, in tabId: String) {
        guard maximizedPanes[tabId] != paneId else { return }
        maximizedPanes[tabId] = paneId
        save()
    }

    /// Folds `paneIds` of `tab` by hand; never the focused pane, never every
    /// pane of the tab.
    public func fold(_ paneIds: [String], in tab: TabInfo) {
        let focused = focusedPane(in: tab)
        let next = pinnedFolds(in: tab).union(paneIds.filter { tab.paneIds.contains($0) && $0 != focused })
        guard next.count < tab.paneIds.count, next != foldedPanes[tab.id] ?? [] else { return }
        foldedPanes[tab.id] = next
    }

    /// Ends a fold by hand.
    public func unfold(_ paneId: String, in tabId: String) {
        guard foldedPanes[tabId]?.contains(paneId) == true else { return }
        foldedPanes[tabId]?.remove(paneId)
        if foldedPanes[tabId]?.isEmpty == true { foldedPanes[tabId] = nil }
    }

    /// The tab's panes folded by hand that are still in it (never all of them).
    public func pinnedFolds(in tab: TabInfo) -> Set<String> {
        guard let f = foldedPanes[tab.id] else { return [] }
        let present = f.filter(tab.paneIds.contains)
        return present.count < tab.paneIds.count ? present : []
    }

    /// The tab's last fit (nil before its pane area was laid out here).
    public func paneFit(in tabId: String) -> PaneFit? { paneFits[tabId] }

    /// Records the tab's fit as its pane area draws it.
    public func setPaneFit(_ fit: PaneFit, in tabId: String) {
        guard paneFits[tabId] != fit else { return }
        paneFits[tabId] = fit
    }

    /// The tab's panes, most recently focused first.
    public func recentPanes(in tabId: String) -> [String] { recents[tabId] ?? [] }

    /// The tab to display for a workspace: the remembered one while it
    /// exists, else the source's active tab, else the first.
    public func displayedTab(in tabs: [TabInfo], workspace: WorkspaceInfo?) -> TabInfo? {
        guard let ws = workspace ?? tabs.first.map({ WorkspaceInfo(id: $0.workspaceId, runtimeId: $0.runtimeId, label: "") }) else {
            return nil
        }
        if let id = selectedTabs[ws.id], let t = tabs.first(where: { $0.id == id }) { return t }
        if let id = ws.activeTabId, let t = tabs.first(where: { $0.id == id }) { return t }
        return tabs.first
    }

    /// The focused pane of a tab: the remembered one while it is in the tab, else the first.
    /// A tab zoomed in Herdr and shown as Herdr shows it (no maximize of this
    /// window) is focused on the zoomed pane: Herdr's zoom follows its focus.
    public func focusedPane(in tab: TabInfo) -> String? {
        if followsSharedZoom, maximizedPane(in: tab) == nil, let z = tab.sharedZoom { return z }
        if let id = focusedPanes[tab.id], tab.paneIds.contains(id) { return id }
        return tab.paneIds.first
    }

    /// This window's own maximized pane, only while the tab has more than one pane and still has it.
    public func maximizedPane(in tab: TabInfo) -> String? {
        guard tab.paneIds.count > 1, let id = maximizedPanes[tab.id], tab.paneIds.contains(id) else { return nil }
        return id
    }

    /// Forgets per-tab and per-workspace entries of entities that are gone.
    public func prune(knownTabs: Set<String>, knownWorkspaces: Set<String>) {
        // By key only: a value may name an entity the catalog does not have yet
        // (the tab a New Tab just made), and the lookups fall back meanwhile.
        let tabs = selectedTabs.filter { knownWorkspaces.contains($0.key) }
        // A tab a New Tab just made is remembered before the catalog has it.
        let pendingTabs = Set(tabs.values)
        let focus = focusedPanes.filter { knownTabs.contains($0.key) || pendingTabs.contains($0.key) }
        let maxi = maximizedPanes.filter { knownTabs.contains($0.key) }
        guard tabs != selectedTabs || focus != focusedPanes || maxi != maximizedPanes else { return }
        selectedTabs = tabs; focusedPanes = focus; maximizedPanes = maxi
        save()
    }

    private func save() {
        onChange?()
        storage.save(Saved(selectedRowId: selectedRowId, selectedWorkspace: selectedWorkspace, selectedTabs: selectedTabs,
                           focusedPanes: focusedPanes, maximizedPanes: maximizedPanes,
                           sidebarVisible: sidebarVisible, inspectorVisible: inspectorVisible, sidebarFilter: sidebarFilter),
                     forKey: PreferenceKey.window(id))
    }
}
