#if os(macOS)
import AppKit
#else
import UIKit
#endif
import AppState
import ChatHost
import DesignSystem
import PaneLayout
import SharedUI
import SwiftUI

// The file panel (docs/01-overview/01.04-files.md): the
// right sidebar's Files tab is the selected workspace's tree; a file opens in
// the viewer (its own row of file tabs, the page's) beside the panes, which
// get narrower, or maximised over the pane area, which keeps its size.

extension Shell {
    /// The window's file viewer (made when first shown).
    public var viewer: ViewerController {
        if let v = viewerStorage { return v }
        let v = ViewerController(model: model, platform: Platform.isMac ? "mac" : "pad")
        let panel = model.filePanel
        v.onToggleMaximize = { [weak self] in self?.toggleViewerMaximize() }
        v.onCloseRequested = { [weak v] how in
            if how == "escape" { panel.escape() } else { panel.closeViewer() }
            v?.setMaximized(panel.showsOver)
        }
        viewerStorage = v
        if let ref = model.window.selectedWorkspace {
            v.show(key: panel.ownerKey(machineId: ref.machineId, workspaceId: ref.workspaceId, tabId: model.displayedTab?.id))
        }
        return v
    }

    /// The window's ZeroKit file viewer (made when first shown).
    public var zeroKitViewer: ZeroKitViewerController {
        if let v = zeroKitViewerStorage { return v }
        let v = ZeroKitViewerController(model: model)
        let panel = model.filePanel
        v.onToggleMaximize = { [weak self] in self?.toggleViewerMaximize() }
        v.onCloseRequested = { [weak v] how in
            if how == "escape" { panel.escape() } else { panel.closeViewer() }
            v?.setMaximized(panel.showsOver)
        }
        zeroKitViewerStorage = v
        if let ref = model.window.selectedWorkspace {
            v.show(key: panel.ownerKey(machineId: ref.machineId, workspaceId: ref.workspaceId, tabId: model.displayedTab?.id))
        }
        return v
    }

    private func openPendingInActiveViewer(_ p: FilePanelStore.PendingOpen) {
        if model.filePanel.viewerRenderer == .zerokit {
            zeroKitViewer.open(p)
            return
        }
        viewer.open(p)
    }

    /// The shown owner of the file tabs (a Herdr tab or the workspace) and
    /// the tree's root follow the selection; the right sidebar follows a
    /// row that was collapsed for that owner.
    public func syncFiles() {
        let p = model.filePanel
        // The viewer's reads and watches: the client's (it reads its waiting tabs once one is attached).
        viewerStorage?.followClient()
        zeroKitViewerStorage?.followClient()
        guard let ref = model.window.selectedWorkspace else {
            model.dropFileTree(); fileTree = nil
            changes = nil
            return
        }
        let key = p.ownerKey(machineId: ref.machineId, workspaceId: ref.workspaceId, tabId: model.displayedTab?.id)
        if p.key != key {
            let fallback: FilePanelMode = model.window.inspectorVisible ? .narrow : .collapsed
            let mode = p.show(key: key, fallback: fallback)
            if mode == .collapsed { model.window.inspectorVisible = false }
            else if mode == .narrow { model.window.inspectorVisible = true }
            viewerStorage?.setMaximized(p.showsOver)
            zeroKitViewerStorage?.setMaximized(p.showsOver)
        }
        // The viewer shows the shown owner's row (also after the ownership setting changed).
        viewerStorage?.show(key: p.key)
        zeroKitViewerStorage?.show(key: p.key)
        // The Changes of the selected workspace while the right sidebar shows (its tab's count), as the
        // tree below: the client's (none without a git API; another client's go).
        if let c = changes, c.api !== model.gitAPI { changes = nil }
        if model.window.inspectorVisible {
            if changes?.machineId != ref.machineId || changes?.workspaceId != ref.workspaceId {
                changes = model.changesModel(machineId: ref.machineId, workspaceId: ref.workspaceId)
            }
        }
        // The tree: only while the Files tab shows; a new one per root and per files API (a new client,
        // `AppModel.fileTree`). None without an API (no client yet): the pane waits, and the client's
        // attach runs this again.
        if let t = fileTree, t.api !== model.filesAPI { fileTree = nil }
        if p.treeOpen && model.window.inspectorVisible {
            let t = model.fileTree(machineId: ref.machineId, scope: .workspace(ref.workspaceId))
            if t !== fileTree { fileTree = t }
        }
    }

    /// The viewer's Maximize/Restore (its button, ⇧⌘M). Without room beside the panes it does not
    /// toggle: a brief toast says why.
    public func toggleViewerMaximize() {
        let p = model.filePanel
        if !p.toggleMaximize() {
            model.commands.toasts.show(.info, L10n.t("viewer.noRoom"), key: "viewer.noRoom")
        }
        viewerStorage?.setMaximized(p.showsOver)
        zeroKitViewerStorage?.setMaximized(p.showsOver)
    }

    /// The pane area's width changed: whether the viewer fits beside the panes.
    func filePanelAreaWidth(_ w: Double, columns: Int = 1) {
        let p = model.filePanel
        let c = FilePanelStore.isCramped(width: w, columns: columns)
        guard p.cramped != c else { return }
        p.cramped = c
        viewerStorage?.setMaximized(p.showsOver)
        zeroKitViewerStorage?.setMaximized(p.showsOver)
    }

    /// The right sidebar was shown or hidden (its button, the menu): the panel's width state follows.
    func inspectorVisibilityChanged(_ visible: Bool) {
        let p = model.filePanel
        if !visible && p.mode == .narrow { p.setMode(.collapsed) }
        if visible && p.mode == .collapsed { p.setMode(.narrow) }
        p.sidebarShown(visible)
        syncFiles()
    }

    /// Opens a changed file of the Changes list (a preview tab; pinned: a double click, Return).
    public func openChange(_ file: ChangedFile, pinned: Bool) {
        guard let c = changes else { return }
        c.selection = file.id
        model.openChange(machineId: c.machineId, workspaceId: c.workspaceId, file: file, pinned: pinned)
        model.window.inspectorVisible = true
        if let p = model.filePanel.pendingOpen { openPendingInActiveViewer(p) }
    }

    /// Keep Open on a Changes row (its pin, its menu): a row action, not a file opened, so a slide-over
    /// inspector stays (`WindowState.fileOpened`).
    public func keepOpenChange(_ file: ChangedFile) {
        guard let c = changes else { return }
        c.selection = file.id
        model.keepOpenChange(machineId: c.machineId, workspaceId: c.workspaceId, file: file)
        if let p = model.filePanel.pendingOpen { openPendingInActiveViewer(p) }
    }

    /// Opens a file of the selected workspace's tree.
    public func openFromTree(_ path: String, pinned: Bool) {
        guard let ref = pickInTree(path) else { return }
        model.filePanel.open(ref, preview: !pinned)
        model.window.inspectorVisible = true
        if let p = model.filePanel.pendingOpen { openPendingInActiveViewer(p) }
    }

    /// Keep Open on a Files row (its pin, its menu): a row action, not a file opened, so a slide-over
    /// inspector stays (`WindowState.fileOpened`).
    public func keepOpenFromTree(_ path: String) {
        guard let ref = pickInTree(path) else { return }
        model.filePanel.keepOpen(ref)
        if let p = model.filePanel.pendingOpen { openPendingInActiveViewer(p) }
    }

    /// The file `path` of the selected workspace's tree, picked there (`FileTreeModel.selection`), as
    /// `openChange` picks its Changes row.
    private func pickInTree(_ path: String) -> FileRef? {
        guard let t = fileTree else { return nil }
        t.selection = path
        return FileRef(machineId: t.machineId, scope: t.scope, path: path, absolute: t.root?.dir.map { $0 + "/" + path })
    }
}

/// The Files tab: the selected workspace's tree.
struct FileTreePane: View {
    let shell: Shell
    @Environment(\.theme) private var theme
    @FocusState private var focused: Bool
    @State private var showLoading = false
    /// The Mac: the last click on a row (a second one on it soon after: a double click, which pins).
    @State private var lastTap: (id: String, at: Date)?

    private var model: AppModel { shell.model }
    /// The picked row: the tree's (`FileTreeModel.selection`), so it is there again when the inspector comes back.
    private var selection: String? {
        get { shell.fileTree?.selection }
        nonmutating set { shell.fileTree?.selection = newValue }
    }

    var body: some View {
        Group {
            if model.window.selectedWorkspace == nil {
                line(L10n.t("files.noWorkspace"))
            } else if let tree = shell.fileTree, !tree.rootLoading {
                content(tree)
            } else {
                // No tree yet (none before the client's files API is there) or the root's first listing on its way.
                loading.onAppear { if shell.fileTree == nil { shell.syncFiles() } }
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
        .debugFrame("file-tree")
    }

    /// The wait: shown only when it is really waited for.
    private var loading: some View {
        Group { if showLoading { ProgressView(L10n.t("files.loading")).controlSize(.small).padding(.top, 24) } else { Color.clear } }
            .task { showLoading = false; try? await Task.sleep(for: .milliseconds(250)); showLoading = true }
            .debugFrame("file-tree-loading")
    }

    @ViewBuilder private func content(_ tree: FileTreeModel) -> some View {
        if let f = tree.rootFailure {
            line(message(f, tree)).debugFrame("file-tree-failure")
        } else if tree.rows.isEmpty {
            line(L10n.t("files.empty"))
        } else {
            ScrollViewReader { proxy in
                ScrollView {
                    LazyVStack(alignment: .leading, spacing: 0) {
                        ForEach(tree.rows) { r in
                            row(r, tree).id(r.id)
                            if r.expanded, let f = tree.failures[r.id], tree.dirs[r.id] == nil {
                                Text(L10n.t("files.dirFailed") + " · " + f.code)
                                    .font(.yahui(.macCaption)).foregroundStyle(theme.color(.nativeSecondary))
                                    .padding(.leading, indent(r.depth + 1))
                            }
                            if r.more, let d = tree.dirs[r.id] {
                                Button(L10n.t("files.loadMore", Int(d.total) - d.entries.count)) { tree.loadMore(r.id) }
                                    .linkButtonStyle().controlSize(.small)
                                    .padding(.leading, indent(r.depth + 1)).padding(.vertical, 2)
                                    .debugFrame("file-more:\(r.id)")
                            }
                        }
                    }
                    .padding(.horizontal, 6).padding(.bottom, 8)
                }
                .focusable()
                .focusEffectDisabled()
                .focused($focused)
                .onKeyPress(.downArrow) { move(tree, 1, proxy); return .handled }
                .onKeyPress(.upArrow) { move(tree, -1, proxy); return .handled }
                .onKeyPress(.rightArrow) { arrow(tree, open: true); return .handled }
                .onKeyPress(.leftArrow) { arrow(tree, open: false); return .handled }
                .onKeyPress(.return) { activate(tree, pinned: true); return .handled }
                .onKeyPress(.space) { activate(tree, pinned: false); return .handled }
            }
        }
    }

    private func indent(_ depth: Int) -> CGFloat { CGFloat(depth) * 14 + 4 }

    private func row(_ r: FileTreeModel.Row, _ tree: FileTreeModel) -> some View {
        let on = selection == r.id
        let file = !r.entry.isDirectory
        let touch = !Platform.isMac
        let height = InspectorRows.height(model.preferences.rowDensity)
        return HStack(spacing: 0) {
            HStack(spacing: touch ? 6 : 4) {
                Group {
                    if r.entry.isDirectory {
                        Image(systemName: r.expanded ? "chevron.down" : "chevron.right").font(.system(size: touch ? 11 : 9, weight: .semibold))
                    } else { Color.clear }
                }
                .frame(width: touch ? 12 : 10)
                Image(systemName: r.entry.isDirectory ? "folder" : icon(r.name)).font(.system(size: touch ? 15 : 12))
                    .foregroundStyle(r.entry.isDirectory ? theme.color(.link) : theme.color(.nativeSecondary))
                    .frame(width: touch ? 20 : 16)
                Text(r.name).font(InspectorRows.nameFont).lineLimit(1).truncationMode(.middle)
                    .foregroundStyle(theme.color(.nativeText))
                if r.loading { ProgressView().controlSize(.mini) }
                Spacer(minLength: 0)
            }
            .padding(.leading, indent(r.depth))
            .modifier(InspectorRowHeight(height: height))
            .contentShape(Rectangle())
            .onTapGesture { tap(r, tree) }
            .modifier(FileReferenceDrag(path: r.id))
            .modifier(TouchRowElement(id: "files.row.\(r.id)", children: .ignore))
            .accessibilityLabel(r.name)
            .accessibilityAddTraits(file ? .isButton : [])
            // Touch: Keep Open on the selected file, one tap (the Mac's double click).
            if touch && on && file {
                KeepOpenButton(panel: model.filePanel, path: r.id, diffSection: nil, height: height, id: "files.keepOpen") {
                    shell.keepOpenFromTree(r.id)
                }
            }
        }
        .background(InspectorRowSelection(on: on, focused: focused))
        .opacity(r.entry.hidden || r.entry.outsideRoot ? 0.55 : 1)
        .help(r.id)
        .modifier(InspectorRowMenu(title: r.id, path: r.id, keepOpen: file ? { shell.keepOpenFromTree(r.id) } : nil))
        .debugFrame("file-row:\(r.id)")
    }

    /// A tap on a row: a folder opens or closes, a file opens in a preview tab. On the Mac a double
    /// click (its second click) opens it kept; touch has Keep Open instead (never a double tap).
    private func tap(_ r: FileTreeModel.Row, _ tree: FileTreeModel) {
        #if os(macOS)
        let now = Date()
        let double = lastTap.map { $0.id == r.id && now.timeIntervalSince($0.at) <= NSEvent.doubleClickInterval } ?? false
        lastTap = double ? nil : (r.id, now)
        #else
        let double = false
        #endif
        DebugFrames.shared.event("file tap \(r.id) double=\(double)")
        selection = r.id
        focused = true
        if r.entry.isDirectory { if !double { tree.toggle(r.id) } } else { shell.openFromTree(r.id, pinned: double) }
    }

    private func icon(_ name: String) -> String {
        let ext = (name as NSString).pathExtension.lowercased()
        switch ext {
        case "png", "jpg", "jpeg", "gif", "webp", "heic", "bmp", "ico", "tiff", "avif": return "photo"
        case "md", "markdown", "txt": return "doc.text"
        default: return "doc"
        }
    }

    private func move(_ tree: FileTreeModel, _ d: Int, _ proxy: ScrollViewProxy) {
        let ids = tree.rows.map(\.id)
        guard !ids.isEmpty else { return }
        let i = selection.flatMap { ids.firstIndex(of: $0) } ?? (d > 0 ? -1 : ids.count)
        let j = max(0, min(ids.count - 1, i + d))
        selection = ids[j]
        proxy.scrollTo(ids[j])
    }

    private func arrow(_ tree: FileTreeModel, open: Bool) {
        guard let s = selection, let r = tree.rows.first(where: { $0.id == s }) else { return }
        if r.entry.isDirectory {
            if open != r.expanded { tree.toggle(s) }
            else if !open, let parent = s.split(separator: "/").dropLast().joined(separator: "/") as String?, !parent.isEmpty { selection = parent }
        } else if !open {
            let parent = s.split(separator: "/").dropLast().joined(separator: "/")
            if !parent.isEmpty { selection = parent }
        }
    }

    private func activate(_ tree: FileTreeModel, pinned: Bool) {
        guard let s = selection, let r = tree.rows.first(where: { $0.id == s }) else { return }
        if r.entry.isDirectory { tree.toggle(s) } else { shell.openFromTree(s, pinned: pinned) }
    }

    private func message(_ f: FilesError, _ tree: FileTreeModel) -> String {
        switch f.code {
        case "no_route", "runtime_offline": return L10n.t("files.offline", model.machineName(tree.machineId))
        case "root_gone": return L10n.t("files.rootGone")
        case "permission_denied": return L10n.t("files.permission")
        case "protocol_unavailable": return L10n.t("files.unavailable")
        default: return L10n.t("files.failed", f.code)
        }
    }

    private func line(_ text: String) -> some View {
        Text(text).font(.yahui(.macBody)).foregroundStyle(theme.color(.nativeSecondary))
            .multilineTextAlignment(.center).padding(16)
            .frame(maxWidth: .infinity, alignment: .center)
    }
}

/// The viewer beside the panes (expanded) or over them (maximised), with
/// its drag handle for the width.
struct FileViewerPanel: View {
    let shell: Shell
    let overlay: Bool
    @Environment(\.theme) private var theme

    var body: some View {
        let plate = RoundedRectangle(cornerRadius: DesignTokens.Radius.plate)
        viewerBody
            .clipShape(plate)
            .plateSurface(in: plate)
            // Over the panes, the plate (glass, or a translucent fill) let their text show
            // through: an opaque canvas underneath keeps the viewer legible with every pane
            // background. Beside them, nothing is behind it and the plate follows the setting.
            .background { if overlay { plate.fill(theme.color(.nativeCanvas)) } }
            // While a pinch moves the viewer its outline goes with the pinch (`pinchedViewer`).
            .overlay(plate.strokeBorder(theme.color(.nativeSeparator), lineWidth: DesignTokens.Layout.macSeparator)
                .opacity(PlatePinch.shared.pinched?.target == .viewer ? 0 : 1))
            // The plate itself (inside the overlay's inset): its frame lines up with the panes' plates.
            .debugFrame(overlay ? "file-viewer-max" : "file-viewer")
            .padding(overlay ? DesignTokens.Layout.macSidebarInset : 0)
            .onAppear { syncActiveViewerOnAppear() }
            .onChange(of: theme.id) { _, id in
                shell.viewerStorage?.setTheme(id)
                shell.zeroKitViewerStorage?.setTheme(id)
            }
            .onChange(of: shell.model.filePanel.pendingOpen) { _, p in
                guard let p else { return }
                if shell.model.filePanel.viewerRenderer == .zerokit {
                    shell.zeroKitViewer.open(p)
                    return
                }
                shell.viewer.open(p)
            }
            .onChange(of: shell.model.filePanel.viewerRenderer) { _, _ in
                syncActiveViewerOnAppear()
            }
    }

    @ViewBuilder
    private var viewerBody: some View {
        #if os(macOS)
        if shell.model.filePanel.viewerRenderer == .zerokit {
            ZeroKitViewerPaneView(controller: shell.zeroKitViewer) {
                shell.model.filePanel.toggleViewerRenderer()
            }
        } else {
            ZStack(alignment: .bottomTrailing) {
                ViewerView(controller: shell.viewer)
                Button {
                    shell.model.filePanel.toggleViewerRenderer()
                } label: {
                    Text("Web")
                        .font(.system(size: 10.5, weight: .semibold))
                        .padding(.horizontal, 7)
                        .padding(.vertical, 3)
                        .background(theme.color(.code).opacity(0.92), in: RoundedRectangle(cornerRadius: 5))
                        .overlay(RoundedRectangle(cornerRadius: 5).stroke(theme.color(.line), lineWidth: 0.75))
                        .foregroundStyle(theme.color(.secondary))
                }
                .buttonStyle(.plain)
                .padding(10)
                .help("Switch File Viewer to ZeroKit Metal renderer")
            }
        }
        #else
        // By touch the ZeroKit viewer has no switch of its own: Settings › Appearance › Renderer chooses.
        if shell.model.filePanel.viewerRenderer == .zerokit {
            ZeroKitTouchViewerPanel(controller: shell.zeroKitViewer)
        } else {
            ViewerView(controller: shell.viewer)
        }
        #endif
    }

    private func syncActiveViewerOnAppear() {
        if shell.model.filePanel.viewerRenderer == .zerokit {
            let v = shell.zeroKitViewer
            v.setTheme(theme.id)
            if let p = shell.model.filePanel.pendingOpen { v.open(p) }
            v.setMaximized(shell.model.filePanel.showsOver)
            return
        }
        let v = shell.viewer
        v.setTheme(theme.id)
        if let p = shell.model.filePanel.pendingOpen { v.open(p) }
        v.setMaximized(shell.model.filePanel.showsOver)
    }
}

/// The pane area with the file viewer: beside it (narrower panes) or over
/// it (the panes keep their size).
struct PaneAreaWithViewer<Content: View>: View {
    let shell: Shell
    @ViewBuilder let content: Content
    @State private var dragging: DividerDrag?
    /// The divider is held (reset when the drag ends or is cancelled): the layout is held meanwhile.
    @GestureState private var pressing = false

    private var panel: FilePanelStore { shell.model.filePanel }
    /// Side-by-side panes of the shown tab (a maximised pane is one); on touch the grid stacks them beside
    /// the viewer (`FilePanelStore.columnsBeside`).
    private var columns: Int {
        let m = shell.model
        guard let tab = m.displayedTab else { return 1 }
        if m.window.maximizedPanes[tab.id] != nil { return 1 }
        return FilePanelStore.columnsBeside(tab.layout?.columns ?? 1, stacks: !Platform.isMac)
    }

    var body: some View {
        let mode = panel.mode
        GeometryReader { g in
            // Too narrow for the viewer beside the panes (the window at its minimum with both sidebars):
            // the viewer goes over them instead, as maximised, so no pane is squeezed to nothing.
            let cramped = FilePanelStore.isCramped(width: g.size.width, columns: columns)
            let side = !cramped && (mode == .expanded || (mode == .maximized && panel.maximizedFrom == .expanded))
            let over = mode == .maximized || (mode == .expanded && cramped)
            let gap = Double(DesignTokens.Layout.macSidebarInset)
            let width = min(max(panel.viewerWidth, FilePanelStore.minViewerWidth),
                            max(FilePanelStore.minViewerWidth, g.size.width - FilePanelStore.minPanesWidth(columns: columns)))
            // The viewer's plate beside the panes and over them (a pinch takes it from one to the other).
            let beside = CGRect(x: g.size.width - gap - width, y: gap, width: width, height: max(0, g.size.height - 2 * gap))
            let overPlate = CGRect(x: gap, y: gap, width: max(0, g.size.width - 2 * gap), height: max(0, g.size.height - 2 * gap))
            // A pinch on the viewer is its Maximize (`FilePanelStore.toggleMaximize`): nothing with no file open; over the
            // panes with no room beside them to go back to, it stays there and says so.
            let back: FilePanelMode = panel.maximizedFrom == .maximized ? .expanded : panel.maximizedFrom
            let pinch: PinchStart = mode != .maximized && panel.current.isEmpty ? .ignored
                : over && cramped && (mode == .expanded || back == .expanded) ? .resists(L10n.t("viewer.noRoom")) : .moves
            ZStack(alignment: .topLeading) {
                HStack(spacing: 0) {
                    content.fadesUnderPinchedViewer()
                    if side {
                        // A plate like the panes': the same gap above, below and
                        // to the right, and one gap between it and the panes (the panes' own right
                        // inset), so its top and bottom are level with theirs.
                        Group {
                            if mode == .maximized { Color.clear } else {
                                FileViewerPanel(shell: shell, overlay: false).pinchedViewer(frame: beside, plate: beside)
                            }
                        }
                        .frame(width: width)
                        .padding([.top, .bottom, .trailing], gap)
                        // The divider: drag to resize the viewer (the panes keep a minimum); centred in that gap.
                        .overlay(alignment: .leading) {
                            Color.clear.frame(width: 8).contentShape(Rectangle())
                                #if os(macOS)
                                .onHover { inside in if inside { NSCursor.resizeLeftRight.push() } else { NSCursor.pop() } }
                                #endif
                                // In the window's space: this divider moves with the width it sets.
                                .gesture(DragGesture(minimumDistance: 1, coordinateSpace: .global)
                                    .updating($pressing) { _, p, _ in p = true }
                                    .onChanged { v in
                                        var d = dragging ?? DividerDrag(
                                            value: width, pointer: v.startLocation.x, scale: -1,
                                            range: FilePanelStore.minViewerWidth...max(FilePanelStore.minViewerWidth,
                                                                                       g.size.width - FilePanelStore.minPanesWidth(columns: columns)))
                                        panel.viewerWidth = d.move(to: v.location.x)
                                        dragging = d
                                    }
                                    .onEnded { _ in
                                        if let d = dragging { panel.viewerWidth = d.value }
                                        dragging = nil
                                    })
                                .holdsLayout(pressing)
                                // Inside the offset: recorded where it is drawn and hit (after it, the
                                // frame was the un-offset layout one, on the viewer's own edge).
                                .debugFrame("file-viewer-divider")
                                .offset(x: -gap / 2 - 4)
                        }
                    }
                }
                if over {
                    FileViewerPanel(shell: shell, overlay: true).pinchedViewer(frame: CGRect(origin: .zero, size: g.size), plate: overPlate)
                }
            }
            // iPad: two fingers on the viewer pinch it over the panes and back (`PlatePinch`).
            .viewerPinchArea(PlatePinch.Viewer(shown: over ? .alone : side && mode != .maximized ? .layout : nil,
                                               beside: beside, over: overPlate, start: pinch,
                                               toggle: { shell.toggleViewerMaximize() }))
            .onAppear { shell.filePanelAreaWidth(g.size.width, columns: columns) }
            .onChange(of: cramped) { _, _ in shell.filePanelAreaWidth(g.size.width, columns: columns) }
        }
    }
}

/// Touch: a Files row dragged into a composer becomes an @file reference: the drag carries the text
/// `@<path>` (the path under the workspace's folder), which the composer's field takes as typed text.
/// The Mac's rows are not dragged.
struct FileReferenceDrag: ViewModifier {
    let path: String

    static func reference(_ path: String) -> String { "@" + path + " " }

    func body(content: Content) -> some View {
        #if os(iOS)
        content.onDrag { NSItemProvider(object: Self.reference(path) as NSString) }
        #else
        content
        #endif
    }
}

/// The Files and Changes rows: the Mac's 22 pt rows, or on touch the Row density setting's height
/// (Settings › Appearance) with the sidebar's text size and picked look.
@MainActor enum InspectorRows {
    static func height(_ density: RowDensity) -> CGFloat { Platform.touch(22, pad: density.metrics.inspectorRow) }

    static var nameFont: Font { Platform.isMac ? .yahui(.macBody) : .subheadline }
    static var secondFont: Font { Platform.isMac ? .yahui(.macCaption) : .caption }
}

/// A row's height: the Mac's fixed one; on touch at least the density's (larger text makes it taller).
struct InspectorRowHeight: ViewModifier {
    let height: CGFloat

    func body(content: Content) -> some View {
        if Platform.isMac { content.frame(height: height) } else { content.frame(minHeight: height) }
    }
}

/// Touch: a row is one accessibility element with an identifier (for UI tests). The Mac's rows keep
/// their accessibility as it was.
struct TouchRowElement: ViewModifier {
    let id: String
    let children: AccessibilityChildBehavior?

    func body(content: Content) -> some View {
        #if os(iOS)
        if let children { content.accessibilityElement(children: children).accessibilityIdentifier(id) }
        else { content.accessibilityIdentifier(id) }
        #else
        content
        #endif
    }
}

/// A Files or Changes row's picked look: the Mac's quiet fill, or the sidebar's on touch.
struct InspectorRowSelection: View {
    let on: Bool
    let focused: Bool
    @Environment(\.theme) private var theme

    var body: some View {
        if Platform.isMac {
            RoundedRectangle(cornerRadius: 5).fill(on ? theme.color(.link).opacity(focused ? 0.22 : 0.12) : .clear)
        } else {
            RoundedRectangle(cornerRadius: 10, style: .continuous).fill(on ? theme.color(.link).opacity(0.18) : .clear)
        }
    }
}

/// Touch: a Files or Changes row's long-press menu, headed by the file's path (the Mac's tooltip):
/// Keep Open (the Mac's double click) for a file, and Copy Path.
struct InspectorRowMenu: ViewModifier {
    let title: String
    let path: String
    let keepOpen: (() -> Void)?

    func body(content: Content) -> some View {
        #if os(iOS)
        content.contextMenu {
            Section(title) {
                if let keepOpen { Button(L10n.t("files.keepOpen"), systemImage: "pin", action: keepOpen) }
                Button(L10n.t("command.copyPath"), systemImage: "doc.on.doc") { Platform.copy(path) }
            }
        }
        #else
        content
        #endif
    }
}

/// Touch: the pin at the end of the picked file's row. One tap keeps its viewer tab open (a preview
/// tab is replaced by the next file opened); filled once it is kept.
struct KeepOpenButton: View {
    let panel: FilePanelStore
    let path: String
    let diffSection: String?
    let height: CGFloat
    let id: String
    let keep: () -> Void
    @Environment(\.theme) private var theme

    var body: some View {
        let kept = panel.current.keptOpen(path: path, diffSection: diffSection) == true
        Button(action: keep) {
            Image(systemName: kept ? "pin.fill" : "pin")
                .font(.system(size: 15, weight: .medium))
                .foregroundStyle(kept ? theme.color(.link) : theme.color(.nativeSecondary))
                .frame(width: DesignTokens.Layout.touchTarget, height: height)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(L10n.t(kept ? "files.keptOpen" : "files.keepOpen"))
        .accessibilityIdentifier(id)
        .debugFrame(id)
    }
}
