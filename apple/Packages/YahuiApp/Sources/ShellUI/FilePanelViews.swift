#if os(macOS)
import AppKit
#else
import UIKit
#endif
import AppState
import ChatHost
import DesignSystem
import PaneLayout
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

    /// The shown owner of the file tabs (a Herdr tab or the workspace) and
    /// the tree's root follow the selection; the right sidebar follows a
    /// row that was collapsed for that owner.
    public func syncFiles() {
        let p = model.filePanel
        guard let ref = model.window.selectedWorkspace else {
            fileTree?.close(); fileTree = nil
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
        }
        // The viewer shows the shown owner's row (also after the ownership setting changed).
        viewerStorage?.show(key: p.key)
        // The Changes of the selected workspace while the right sidebar shows (its tab's count).
        if model.window.inspectorVisible {
            if changes?.machineId != ref.machineId || changes?.workspaceId != ref.workspaceId {
                changes = model.changesModel(machineId: ref.machineId, workspaceId: ref.workspaceId)
            }
        }
        // The tree: only while the Files tab shows; a new one per root.
        let wantTree = p.treeOpen && model.window.inspectorVisible
        if wantTree, fileTree?.machineId != ref.machineId || fileTree?.scope != .workspace(ref.workspaceId) {
            fileTree?.close()
            fileTree = FileTreeModel(api: model.filesAPI, machineId: ref.machineId, scope: .workspace(ref.workspaceId))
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
    }

    /// The pane area's width changed: whether the viewer fits beside the panes.
    func filePanelAreaWidth(_ w: Double, columns: Int = 1) {
        let p = model.filePanel
        let c = FilePanelStore.isCramped(width: w, columns: columns)
        guard p.cramped != c else { return }
        p.cramped = c
        viewerStorage?.setMaximized(p.showsOver)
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
        if let p = model.filePanel.pendingOpen { viewer.open(p) }
    }

    /// Opens a file of the selected workspace's tree.
    public func openFromTree(_ path: String, pinned: Bool) {
        guard let t = fileTree else { return }
        model.filePanel.open(FileRef(machineId: t.machineId, scope: t.scope, path: path,
                                     absolute: t.root?.dir.map { $0 + "/" + path }), preview: !pinned)
        model.window.inspectorVisible = true
        if let p = model.filePanel.pendingOpen { viewer.open(p) }
    }
}

/// The Files tab: the selected workspace's tree.
struct FileTreePane: View {
    let shell: Shell
    @Environment(\.theme) private var theme
    @State private var selection: String?
    @FocusState private var focused: Bool
    @State private var showLoading = false
    /// The last click on a row (a second one on it soon after: a double click, which pins).
    @State private var lastTap: (id: String, at: Date)?

    private var model: AppModel { shell.model }

    var body: some View {
        Group {
            if model.window.selectedWorkspace == nil {
                line(L10n.t("files.noWorkspace"))
            } else if let tree = shell.fileTree {
                content(tree)
            } else {
                Color.clear.onAppear { shell.syncFiles() }
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
        .debugFrame("file-tree")
    }

    @ViewBuilder private func content(_ tree: FileTreeModel) -> some View {
        if tree.rootLoading {
            // Loading shows only when it is really waited for.
            Group { if showLoading { ProgressView(L10n.t("files.loading")).controlSize(.small).padding(.top, 24) } else { Color.clear } }
                .task { showLoading = false; try? await Task.sleep(for: .milliseconds(250)); showLoading = true }
                .debugFrame("file-tree-loading")
        } else if let f = tree.rootFailure {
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
        return HStack(spacing: 4) {
            Group {
                if r.entry.isDirectory {
                    Image(systemName: r.expanded ? "chevron.down" : "chevron.right").font(.system(size: 9, weight: .semibold))
                } else { Color.clear }
            }
            .frame(width: 10)
            Image(systemName: r.entry.isDirectory ? "folder" : icon(r.name)).font(.system(size: 12))
                .foregroundStyle(r.entry.isDirectory ? theme.color(.link) : theme.color(.nativeSecondary))
                .frame(width: 16)
            Text(r.name).font(.yahui(.macBody)).lineLimit(1).truncationMode(.middle)
                .foregroundStyle(theme.color(.nativeText))
            if r.loading { ProgressView().controlSize(.mini) }
            Spacer(minLength: 0)
        }
        .padding(.leading, indent(r.depth))
        .frame(height: 22)
        .background(RoundedRectangle(cornerRadius: 5).fill(on ? theme.color(.link).opacity(focused ? 0.22 : 0.12) : .clear))
        .opacity(r.entry.hidden || r.entry.outsideRoot ? 0.55 : 1)
        .contentShape(Rectangle())
        .onTapGesture {
            // One click: a preview tab; a double click (its second click): pinned.
            #if os(macOS)
            let interval = NSEvent.doubleClickInterval
            #else
            let interval = 0.35
            #endif
            let now = Date()
            let double = lastTap.map { $0.id == r.id && now.timeIntervalSince($0.at) <= interval } ?? false
            lastTap = double ? nil : (r.id, now)
            DebugFrames.shared.event("file tap \(r.id) double=\(double)")
            selection = r.id
            focused = true
            if r.entry.isDirectory { if !double { tree.toggle(r.id) } } else { shell.openFromTree(r.id, pinned: double) }
        }
        .help(r.id)
        .accessibilityLabel(r.name)
        .accessibilityAddTraits(r.entry.isDirectory ? [] : .isButton)
        .debugFrame("file-row:\(r.id)")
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
        case "no_route", "runtime_offline": return L10n.t("files.offline", model.machineLabel(tree.machineId))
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
        ViewerView(controller: shell.viewer)
            .clipShape(plate)
            .yahuiSurface(.plate, in: plate)
            // Over the panes, the plate's glass let their text show through: an
            // opaque canvas underneath keeps the viewer legible. Beside them, nothing is behind it.
            .background { if overlay { plate.fill(theme.color(.nativeCanvas)) } }
            .overlay(plate.strokeBorder(theme.color(.nativeSeparator), lineWidth: DesignTokens.Layout.macSeparator))
            // The plate itself (inside the overlay's inset): its frame lines up with the panes' plates.
            .debugFrame(overlay ? "file-viewer-max" : "file-viewer")
            .padding(overlay ? DesignTokens.Layout.macSidebarInset : 0)
            .onAppear {
                let v = shell.viewer
                v.setTheme(theme.id)
                if let p = shell.model.filePanel.pendingOpen { v.open(p) }
                v.setMaximized(shell.model.filePanel.showsOver)
            }
            .onChange(of: theme.id) { _, id in shell.viewer.setTheme(id) }
            .onChange(of: shell.model.filePanel.pendingOpen) { _, p in if let p { shell.viewer.open(p) } }
    }
}

/// The pane area with the file viewer: beside it (narrower panes) or over
/// it (the panes keep their size).
struct PaneAreaWithViewer<Content: View>: View {
    let shell: Shell
    @ViewBuilder let content: Content
    @State private var dragging: DividerDrag?

    private var panel: FilePanelStore { shell.model.filePanel }
    /// Side-by-side panes of the shown tab (a maximised pane is one).
    private var columns: Int {
        let m = shell.model
        guard let tab = m.displayedTab else { return 1 }
        if m.window.maximizedPanes[tab.id] != nil { return 1 }
        return tab.layout?.columns ?? 1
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
            ZStack(alignment: .topLeading) {
                HStack(spacing: 0) {
                    content
                    if side {
                        // A plate like the panes': the same gap above, below and
                        // to the right, and one gap between it and the panes (the panes' own right
                        // inset), so its top and bottom are level with theirs.
                        Group {
                            if mode == .maximized { Color.clear } else { FileViewerPanel(shell: shell, overlay: false) }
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
                                .gesture(DragGesture(minimumDistance: 1, coordinateSpace: .global).onChanged { v in
                                    var d = dragging ?? DividerDrag(
                                        value: width, pointer: v.startLocation.x, scale: -1,
                                        range: FilePanelStore.minViewerWidth...max(FilePanelStore.minViewerWidth,
                                                                                   g.size.width - FilePanelStore.minPanesWidth(columns: columns)))
                                    panel.viewerWidth = d.move(to: v.location.x)
                                    dragging = d
                                }.onEnded { _ in
                                    if let d = dragging { panel.viewerWidth = d.value }
                                    dragging = nil
                                })
                                // Inside the offset: recorded where it is drawn and hit (after it, the
                                // frame was the un-offset layout one, on the viewer's own edge).
                                .debugFrame("file-viewer-divider")
                                .offset(x: -gap / 2 - 4)
                        }
                    }
                }
                if over {
                    FileViewerPanel(shell: shell, overlay: true)
                }
            }
            .onAppear { shell.filePanelAreaWidth(g.size.width, columns: columns) }
            .onChange(of: cramped) { _, _ in shell.filePanelAreaWidth(g.size.width, columns: columns) }
        }
    }
}
