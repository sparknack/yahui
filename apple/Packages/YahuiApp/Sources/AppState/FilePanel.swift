import Foundation
import Observation

/// The file panel's width state: the right sidebar
/// hidden; its Files tab (the tree); the viewer beside the panes (they get
/// narrower); the viewer over the pane area (the panes keep their size).
public enum FilePanelMode: String, Codable, Sendable, CaseIterable {
    case collapsed, narrow, expanded, maximized

    public var showsViewer: Bool { self == .expanded || self == .maximized }
}

/// Who a row of file tabs belongs to (Settings › Appearance › "File tabs
/// belong to"): each Herdr tab its own (default), or one per workspace.
public enum FileTabsOwnership: String, Codable, Sendable, CaseIterable {
    case tab, workspace
}

/// The right sidebar's tab (remembered per owner of a row of file tabs).
public enum SidebarTab: String, Codable, Sendable, CaseIterable {
    case info, files, changes

    /// The tab's label in the right sidebar's tab group. `changes`: the uncommitted files;
    /// Changes shows it after its name, and nothing at 0.
    public func title(changes: Int) -> String {
        switch self {
        case .info: L10n.t("inspector.info")
        case .files: L10n.t("inspector.files")
        case .changes: changes > 0 ? L10n.t("inspector.changes") + " \(changes)" : L10n.t("inspector.changes")
        }
    }
}

/// A file a viewer tab shows: where to read it; a diff tab (the Changes
/// tab's) also which change.
public struct FileRef: Codable, Hashable, Sendable {
    public var machineId: String
    public var scope: FileScope
    /// Relative to the workspace root, or absolute (link scope).
    public var path: String
    public var absolute: String?
    public var diff: DiffRef?
    public init(machineId: String, scope: FileScope, path: String, absolute: String? = nil, diff: DiffRef? = nil) {
        self.machineId = machineId; self.scope = scope; self.path = path; self.absolute = absolute; self.diff = diff
    }

    /// The name shown in a tab.
    public var displayName: String { (path as NSString).lastPathComponent }
}

/// One owner's viewer: its tabs as the page reported them (`tabsChanged`:
/// `{tabs, active}`, kept as JSON: the page's own snapshot), where each tab
/// reads from, and the panel's width state for this owner.
public struct FileViewerSnapshot: Codable, Equatable, Sendable {
    public var pageJSON: String?
    public var files: [String: FileRef]
    public var mode: FilePanelMode
    /// The right sidebar's tab for this owner (nil: the last one shown anywhere).
    public var sidebar: SidebarTab?
    /// What the panel goes back to when the viewer closes: what it was before a file opened it
    /// (a chat link opened the viewer over a hidden sidebar; closing the last tab
    /// must hide it again, not leave an empty viewer). Nil: the tree (narrow).
    public var closedMode: FilePanelMode?
    public init(pageJSON: String? = nil, files: [String: FileRef] = [:], mode: FilePanelMode = .narrow, sidebar: SidebarTab? = nil,
                closedMode: FilePanelMode? = nil) {
        self.pageJSON = pageJSON; self.files = files; self.mode = mode; self.sidebar = sidebar; self.closedMode = closedMode
    }

    /// The mode with the viewer closed.
    var restingMode: FilePanelMode { closedMode.flatMap { $0.showsViewer ? nil : $0 } ?? .narrow }

    public var isEmpty: Bool { files.isEmpty }

    /// The page's tab list (`[[String: Any]]`) and the active tab id.
    public func pageTabs() -> (tabs: [[String: Any]], active: String?) {
        guard let s = pageJSON, let d = s.data(using: .utf8),
              let o = try? JSONSerialization.jsonObject(with: d) as? [String: Any] else { return ([], nil) }
        return ((o["tabs"] as? [[String: Any]]) ?? [], o["active"] as? String)
    }

    static func json(tabs: [[String: Any]], active: String?) -> String? {
        var o: [String: Any] = ["tabs": tabs]
        if let active { o["active"] = active }
        guard let d = try? JSONSerialization.data(withJSONObject: o) else { return nil }
        return String(decoding: d, as: UTF8.self)
    }

    /// `other`'s tabs appended after these (a file already here stays once).
    public func merged(with other: FileViewerSnapshot) -> FileViewerSnapshot {
        var (tabs, active) = pageTabs()
        var files = self.files
        let (more, otherActive) = other.pageTabs()
        let have = Set(files.values.map { "\($0.machineId)|\($0.scope)|\($0.path)|\($0.diff?.section ?? "")" })
        for t in more {
            guard let id = t["tabId"] as? String, let ref = other.files[id] else { continue }
            if have.contains("\(ref.machineId)|\(ref.scope)|\(ref.path)|\(ref.diff?.section ?? "")") { continue }
            var t = t
            t["preview"] = false
            tabs.append(t)
            files[id] = ref
        }
        if active == nil { active = otherActive }
        let modes: [FilePanelMode] = [mode, other.mode]
        let mode = modes.contains(.maximized) ? .maximized : modes.contains(.expanded) ? .expanded : self.mode
        return FileViewerSnapshot(pageJSON: Self.json(tabs: tabs, active: active), files: files,
                                  mode: files.isEmpty ? self.mode : mode, sidebar: sidebar ?? other.sidebar,
                                  closedMode: closedMode ?? other.closedMode)
    }
}

/// The file panel of one window: the owner of the shown row of file tabs,
/// every owner's saved row, the widths; persisted.
@MainActor @Observable public final class FilePanelStore {
    struct Saved: Codable {
        var ownership: FileTabsOwnership = .tab
        var snapshots: [String: FileViewerSnapshot] = [:]
        var viewerWidth: Double = 460
        var treeOpen = false
        var sidebar: SidebarTab?
        /// Uncommitted | Branch per workspace (`m/ws`).
        var comparisons: [String: String]?
        /// The Changes list's collapsed sections.
        var collapsedSections: [String]?
        /// The diff tabs' layout (`unified`, `split`).
        var diffLayout: String?
    }

    public private(set) var ownership: FileTabsOwnership
    /// The viewer's width beside the panes (expanded).
    public var viewerWidth: Double { didSet { if viewerWidth != oldValue { save() } } }
    /// The right sidebar's tab: the shown owner's, else the last one shown.
    public var sidebarTab: SidebarTab {
        get { current.sidebar ?? lastSidebar }
        set {
            guard newValue != sidebarTab || current.sidebar == nil else { return }
            current.sidebar = newValue; lastSidebar = newValue
            persistCurrent()
        }
    }
    private var lastSidebar: SidebarTab
    /// The right sidebar shows Files (else Info or Changes).
    public var treeOpen: Bool {
        get { sidebarTab == .files }
        set { sidebarTab = newValue ? .files : (sidebarTab == .files ? .info : sidebarTab) }
    }
    /// The Changes list's collapsed sections (`staged`, …).
    public var collapsedSections: Set<String> { didSet { if collapsedSections != oldValue { save() } } }
    /// The diff tabs' layout the user chose (`unified`, `split`).
    public var diffLayout: String { didSet { if diffLayout != oldValue { save() } } }
    @ObservationIgnored private var comparisons: [String: String]
    /// The shown owner's key (`m/tab` or `m/ws`).
    public private(set) var key: String?
    /// The shown owner's viewer.
    public private(set) var current = FileViewerSnapshot()
    /// A file to open in the viewer now (the view hands it to the page and clears it).
    public var pendingOpen: PendingOpen?
    @ObservationIgnored private var snapshots: [String: FileViewerSnapshot]
    @ObservationIgnored private let storage: PreferenceStorage
    @ObservationIgnored private let storageKey: String

    public struct PendingOpen: Equatable, Sendable {
        public var tabId: String
        public var file: FileRef
        public var line: Int?
        public var column: Int?
        public var preview: Bool
        public var serial: Int
    }
    @ObservationIgnored private var serial = 0

    public static let minViewerWidth: Double = 320
    /// The panes keep at least this much beside an expanded viewer.
    public static let minPaneWidth: Double = 440

    public init(storage: PreferenceStorage, windowId: String = "main") {
        self.storage = storage
        storageKey = "yahui.filePanel.\(windowId)"
        let s = storage.load(Saved.self, forKey: storageKey) ?? Saved()
        ownership = s.ownership
        snapshots = s.snapshots
        viewerWidth = s.viewerWidth
        lastSidebar = s.sidebar ?? (s.treeOpen ? .files : .info)
        comparisons = s.comparisons ?? [:]
        collapsedSections = Set(s.collapsedSections ?? [])
        diffLayout = s.diffLayout ?? "unified"
    }

    /// Uncommitted | Branch of a workspace (remembered; Uncommitted at first).
    public func comparison(machineId: String, workspaceId: String) -> String {
        comparisons[machineId + "/" + workspaceId] ?? "uncommitted"
    }

    public func setComparison(_ c: String, machineId: String, workspaceId: String) {
        guard comparison(machineId: machineId, workspaceId: workspaceId) != c else { return }
        comparisons[machineId + "/" + workspaceId] = c
        save()
    }

    /// The owner key of a Herdr tab under the current ownership.
    public func ownerKey(machineId: String, workspaceId: String, tabId: String?) -> String {
        switch ownership {
        case .tab: return "\(machineId)/t/\(tabId ?? "-")"
        case .workspace: return "\(machineId)/w/\(workspaceId)"
        }
    }

    /// The shown Herdr tab changed: keep the row that was shown, show this
    /// owner's (a tab with no files: the panel as it was for it, never wider
    /// than narrow). Returns the new mode.
    @discardableResult
    public func show(key newKey: String?, fallback: FilePanelMode) -> FilePanelMode {
        guard newKey != key else { return current.mode }
        if let key { snapshots[key] = current }
        key = newKey
        var next = newKey.flatMap { snapshots[$0] } ?? FileViewerSnapshot(mode: fallback.showsViewer ? .narrow : fallback)
        if next.isEmpty && next.mode.showsViewer { next.mode = next.restingMode }
        current = next
        save()
        return current.mode
    }

    public var mode: FilePanelMode { current.mode }
    /// The width state under a maximised viewer (the panes keep that layout).
    public private(set) var maximizedFrom: FilePanelMode = .expanded

    public func setMode(_ m: FilePanelMode) {
        guard current.mode != m else { return }
        if m == .maximized { maximizedFrom = current.mode.showsViewer ? .expanded : current.mode }
        current.mode = m
        persistCurrent()
    }

    /// The pane area is too narrow for the viewer beside the panes (set by the view from its
    /// width, not saved): an expanded viewer then goes over the panes, as maximised, and goes back
    /// beside them by itself once the area is wide enough again.
    public var cramped = false
    /// The area needed for the viewer beside the panes: the viewer's minimum and half the panes'.
    public static let besideWidth = minViewerWidth + minPaneWidth / 2
    /// Each column of side-by-side panes keeps at least this much beside the viewer
    /// (two panes squeezed by the viewer drew their headers outside themselves).
    public static let minColumnWidth: Double = 340
    /// The pane area a viewer beside `columns` side-by-side panes needs.
    public static func besideWidth(columns: Int) -> Double {
        max(besideWidth, minViewerWidth + 8 + Double(max(1, columns)) * minColumnWidth)
    }
    public static func isCramped(width: Double, columns: Int = 1) -> Bool { width < besideWidth(columns: columns) }
    /// The panes' share beside an expanded viewer: their columns' minimum, at least `minPaneWidth`.
    public static func minPanesWidth(columns: Int) -> Double { max(minPaneWidth, Double(max(1, columns)) * minColumnWidth) }

    /// The viewer is drawn over the pane area: maximised, or expanded without room beside the
    /// panes. Its button then shows the restore glyph.
    public var showsOver: Bool { mode == .maximized || (mode == .expanded && cramped) }

    /// The viewer's Maximize button, ⇧⌘M: over the pane area and back. Returns false when
    /// there is no room beside the panes to go back to (the viewer stays over them; the caller
    /// says so). A maximised viewer then becomes expanded, so widening the area puts it beside
    /// the panes by itself.
    @discardableResult
    public func toggleMaximize() -> Bool {
        // With no file open there is nothing to maximise (a maximised viewer can still leave).
        if current.mode != .maximized && current.files.isEmpty { return true }
        let back: FilePanelMode = maximizedFrom == .maximized ? .expanded : maximizedFrom
        if cramped && (current.mode == .expanded || (current.mode == .maximized && back == .expanded)) {
            if current.mode == .maximized { setMode(.expanded) }
            return false
        }
        if current.mode == .maximized { setMode(back) } else { setMode(.maximized) }
        return true
    }

    /// Esc from the page: leaves maximise; closes a viewer with no file open.
    public func escape() {
        if current.files.isEmpty { closeViewer() } else if current.mode == .maximized { toggleMaximize() }
    }

    /// The viewer closes (its last tab closed, ⌘W or Esc with none, its Close Viewer): the
    /// tree stays. A maximised viewer leaves maximise as it closes.
    /// The right sidebar was shown or hidden while the viewer shows: closing the viewer keeps that.
    public func sidebarShown(_ visible: Bool) {
        guard current.mode.showsViewer else { return }
        current.closedMode = visible ? .narrow : .collapsed
        persistCurrent()
    }

    public func closeViewer() {
        if current.mode.showsViewer { setMode(current.restingMode) }
    }

    /// The page's tabs changed (`tabsChanged`): `json` is `{tabs, active}`.
    public func pageTabsChanged(_ json: String) {
        // Only tabs the page had and closed are forgotten: a file just opened is not in a
        // snapshot the page sent before it saw the open.
        let before = Set(current.pageTabs().tabs.compactMap { $0["tabId"] as? String })
        current.pageJSON = json
        let ids = Set(current.pageTabs().tabs.compactMap { $0["tabId"] as? String })
        current.files = current.files.filter { ids.contains($0.key) || !before.contains($0.key) }
        // No tab left (the last closed, or every one failed and closed): no empty viewer stays.
        if ids.isEmpty && current.files.isEmpty && current.mode.showsViewer { current.mode = current.restingMode }
        persistCurrent()
    }

    public func file(_ tabId: String) -> FileRef? { current.files[tabId] }

    /// Opens `file` in the viewer (a new tab id unless it is open already).
    public func open(_ file: FileRef, line: Int? = nil, column: Int? = nil, preview: Bool) {
        let id = current.files.first { $0.value.machineId == file.machineId && $0.value.scope == file.scope && $0.value.path == file.path
            && $0.value.diff?.section == file.diff?.section }?.key
            ?? "f-" + UUID().uuidString.prefix(8).lowercased()
        current.files[id] = file
        if !current.mode.showsViewer { current.closedMode = current.mode; current.mode = .expanded }
        serial += 1
        pendingOpen = PendingOpen(tabId: id, file: file, line: line, column: column, preview: preview, serial: serial)
        persistCurrent()
    }

    /// Settings › Appearance › File tabs belong to. To Workspace: the rows of
    /// that workspace's tabs become one; to Tab: the shown row stays with the
    /// shown tab.
    public func setOwnership(_ o: FileTabsOwnership, machineId: String?, workspaceId: String?, tabId: String?, tabsOfWorkspace: [String]) {
        guard o != ownership else { return }
        if let key { snapshots[key] = current }
        ownership = o
        guard let m = machineId, let w = workspaceId else { key = nil; current = FileViewerSnapshot(); save(); return }
        switch o {
        case .workspace:
            var row = current
            for t in tabsOfWorkspace where t != tabId {
                if let s = snapshots["\(m)/t/\(t)"] { row = row.merged(with: s); snapshots["\(m)/t/\(t)"] = nil }
            }
            if let tabId { snapshots["\(m)/t/\(tabId)"] = nil }
            key = "\(m)/w/\(w)"
            current = row
        case .tab:
            snapshots["\(m)/w/\(w)"] = nil
            key = "\(m)/t/\(tabId ?? "-")"
        }
        snapshots[key ?? ""] = current
        save()
    }

    private func persistCurrent() {
        if let key { snapshots[key] = current }
        save()
    }

    private func save() {
        var s = Saved()
        s.ownership = ownership
        var all = snapshots
        if let key { all[key] = current }
        s.snapshots = all
        s.viewerWidth = viewerWidth
        s.treeOpen = lastSidebar == .files
        s.sidebar = lastSidebar
        s.comparisons = comparisons
        s.collapsedSections = collapsedSections.sorted()
        s.diffLayout = diffLayout
        storage.save(s, forKey: storageKey)
    }
}
