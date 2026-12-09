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
    public private(set) var selectedWorkspace: WorkspaceRef?
    /// workspace id -> tab id
    public private(set) var selectedTabs: [String: String]
    /// tab id -> pane id
    public private(set) var focusedPanes: [String: String]
    /// tab id -> pane id (local presentation only)
    public private(set) var maximizedPanes: [String: String]
    public var sidebarVisible: Bool { didSet { save() } }
    public var inspectorVisible: Bool { didSet { save() } }
    /// What the sidebar's list shows. Changing it changes only the list: the
    /// selected workspace and what the window shows stay.
    public private(set) var sidebarFilter: SidebarFilter
    /// Whether the window is on screen (not hidden, minimized or occluded)
    /// and the app is not hidden. Not persisted.
    public var windowVisible = true
    /// The focused pane of a tab zoomed in Herdr is the zoomed pane (the
    /// split layouts of the Mac and iPad). The iPhone, which shows one pane
    /// at a time, keeps its own. Not persisted.
    public var followsSharedZoom = true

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
    public func select(row: SidebarRow?, workspace: WorkspaceRef?) {
        selectedRowId = row?.id
        selectedWorkspace = workspace
        save()
    }

    public func selectTab(_ tabId: String, in workspaceId: String) {
        guard selectedTabs[workspaceId] != tabId else { return }
        selectedTabs[workspaceId] = tabId
        save()
    }

    public func focusPane(_ paneId: String, in tabId: String) {
        guard focusedPanes[tabId] != paneId else { return }
        focusedPanes[tabId] = paneId
        save()
    }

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
