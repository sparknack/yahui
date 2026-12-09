#if os(macOS)
import AppKit
#endif
import AppState
import ChatHost
import DesignSystem
import PaneLayout
import SwiftUI
import TerminalSession

/// The main window: a transparent window with no visible toolbar or title
/// row; the tab capsule and the pane plates share one inset, one top line and
/// `radius-plate`. The sidebar and the inspector are the split view's own glass
/// panels, which their content fills; both reach the window's top.
/// Structure ported from the old app's MacWindow.
public struct MainWindow: View {
    let shell: Shell

    public static let space = "yahui-window-content"

    public init(shell: Shell) {
        self.shell = shell
    }

    public var body: some View {
        MainWindowContent(shell: shell).yahuiThemeRoot()
    }
}

struct MainWindowContent: View {
    let shell: Shell
    @Environment(\.theme) private var theme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    private typealias Layout = DesignTokens.Layout
    private var model: AppModel { shell.model }
    /// The window is narrower than the side columns at their ideal widths and the pane area need.
    @State private var narrowWindow = false
    static let narrowBelow: CGFloat = DesignTokens.Layout.macSidebarIdeal + DesignTokens.Layout.macInspectorIdeal + 340
    // Widened again after being narrow, the columns stay at their minimum widths unless the user had
    // dragged them (the split view keeps dragged widths, not ones set from SwiftUI: a fixed width given
    // back was undone at its next layout). Left as it is.
    /// The pane area's size told to Herdr while the sidebar column slides (`PaneAreaHold`: one resize per slide).
    @State private var hold: PaneAreaHold
    /// The pane area's latest measured width (read when a slide ends; not observed).
    @State private var areaWidth = MeasuredWidth()

    init(shell: Shell) {
        self.shell = shell
        // Until the column has been shown, it is expected to open at its ideal width.
        _hold = State(initialValue: PaneAreaHold(sidebarVisible: shell.model.window.sidebarVisible,
                                                 sidebarWidth: DesignTokens.Layout.macSidebarIdeal))
    }

    private func measured(area: Double? = nil, sidebar: Double? = nil) {
        if let area { areaWidth.value = area }
        var h = hold
        h.measured(area: area, sidebar: sidebar, visible: model.window.sidebarVisible)
        if h != hold { hold = h }
    }

    /// The column slides for `splitColumn` (or the toggle's `durBase`): the area's own size is told after.
    private func sidebarToggled(_ visible: Bool) {
        let settle = { [areaWidth] in hold.settle(visible: visible, area: areaWidth.value) }
        if reduceMotion { settle(); return }
        let wait = max(DesignTokens.Motion.splitColumn, DesignTokens.Motion.durBase) + 0.1
        Task { @MainActor in
            try? await Task.sleep(for: .seconds(wait))
            if model.window.sidebarVisible == visible { settle() }
        }
    }

    /// The window's width: its content area on the Mac (else what the view measured).
    private func windowWidth(_ measured: CGFloat) -> CGFloat {
        #if os(macOS)
        if let w = shell.window { return w.contentLayoutRect.width }
        #endif
        return measured
    }

    /// Narrow below `narrowBelow` (the Mac), by the window's own width: the split view's stays at its
    /// columns' sum while they do not fit (wide dragged columns never measured narrow; l1b-after2).
    private func windowResized(_ measured: CGFloat) {
        let w = windowWidth(measured)
        let narrow = Platform.isMac && w < MainWindowContent.narrowBelow
        ColumnDebug.state = ["window": w, "measured": measured, "narrow": narrowWindow]
        guard narrow != narrowWindow else { return }
        narrowWindow = narrow
        ColumnDebug.note("w=\(Int(w)) narrow=\(narrow)")
    }

    var body: some View {
        let _ = PerfProbe.count("MainWindowContent")
        // Toggle Sidebar (its buttons, the menu, the shortcut): the model decides.
        let toggle = Binding<NavigationSplitViewVisibility>(
            get: { model.window.sidebarVisible ? .all : .detailOnly },
            set: { model.window.sidebarVisible = $0 != .detailOnly })
        // The split view's own changes. On the Mac it never shows the collapsed column itself: its
        // native peek (the pointer resting at the window's left edge) revealed it and pinned the
        // sidebar; the edge is the peek panel's (`SidebarPeekPanel`). The iPad's system shows it.
        let columns = Binding<NavigationSplitViewVisibility>(
            get: { model.window.sidebarVisible ? .all : .detailOnly },
            set: { v in
                #if os(macOS)
                if model.window.sidebarVisible != (v != .detailOnly) {
                    DebugFrames.shared.event("split view \(v == .detailOnly ? "hides" : "shows (refused)") the sidebar column")
                }
                if v != .detailOnly, !model.window.sidebarVisible { return }
                #endif
                model.window.sidebarVisible = v != .detailOnly
            })
        let inspector = Binding(get: { model.window.inspectorVisible }, set: { model.window.inspectorVisible = $0 })
        NavigationSplitView(columnVisibility: columns) {
            SidebarView(shell: shell, visibility: toggle)
                .toolbar(removing: .sidebarToggle)
                .hidesNavigationBarOnPad()
                // Last on the column: the split view reads its width range from the column's root only
                // (a modifier after it, the measuring one of ad339ea, let a drag shrink it below its minimum).
                .modifier(SidebarWidth(narrow: narrowWindow) { measured(sidebar: $0) })
        } detail: {
            VStack(spacing: 0) {
                TabStrip(shell: shell, sidebarVisibility: toggle, inspectorPresented: inspector)
                // The file viewer beside the panes or over them (docs/01-overview/01.04).
                PaneAreaWithViewer(shell: shell) {
                    DetailContent(shell: shell)
                        .debugFrame("pane-area")
                }
                // Laid out at the column's width every frame of a slide; Herdr is told the end size once.
                .environment(\.paneAreaSlide, hold.change(visible: model.window.sidebarVisible))
                .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { measured(area: $0) }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
            // A disabled control's reason (`hoverTip`), over the tab strip and every pane.
            .hoverTipHost()
            .ignoresSafeArea(.container, edges: Platform.titleBarEdges)
            .background(BehindWindowBackdrop().ignoresSafeArea())
            .modifier(WorkspaceTitle(model: model))
            .hidesNavigationBarOnPad()
            .inspector(isPresented: inspector) {
                InspectorView(shell: shell)
                    .modifier(InspectorWidth(narrow: narrowWindow))
            }
        }
        #if os(macOS)
        // The collapsed sidebar as its own panel from the window's left edge: above the split
        // view, not in it (no column shows, the panes keep their size).
        .overlay(alignment: .topLeading) {
            SidebarPeekPanel(shell: shell, visibility: toggle, width: hold.sidebarWidth.map { CGFloat($0) } ?? Layout.macSidebarIdeal)
        }
        #endif
        // A narrow window (at the 760 pt minimum): the columns keep the widths they had, and the
        // right panel ran past the window's right edge. Below `narrowBelow` both side columns take
        // their minimum widths, so the pane area keeps its own minimum inside the window.
        // The Mac only: the iPad's system window sizes its columns itself (portrait included).
        // The window's own width decides (the split view's stays at its columns' sum while they do not
        // fit, and does not change while the window shrinks further): its resizes, and the view's.
        .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { windowResized($0) }
        #if os(macOS)
        .onReceive(NotificationCenter.default.publisher(for: NSWindow.didResizeNotification)) { n in
            if let w = n.object as? NSWindow, w === shell.window { windowResized(w.contentLayoutRect.width) }
        }
        #endif
        .animation(reduceMotion ? nil : .easeInOut(duration: DesignTokens.Motion.splitColumn), value: model.window.sidebarVisible)
        .onChange(of: model.window.sidebarVisible) { _, v in sidebarToggled(v) }
        // Full screen with the menu bar revealed: below it and the titlebar, with them.
        .padding(.top, shell.fullScreenTopInset)
        .animation(reduceMotion ? nil : .easeOut(duration: 0.2), value: shell.fullScreenTopInset)
        .coordinateSpace(name: MainWindow.space)
        .modifier(MacWindowChrome(shell: shell))
        .managementDialogs(model)
        .machineSheets(shell)
        .onAppear {
            #if os(macOS)
            shell.aliases.install(shell)
            #endif
            // A restored window starts with its focused pane's terminal taking
            // the keyboard, as it is drawn focused (a fresh window has no tab).
            if model.window.selectedWorkspace != nil { model.focusArea = .panes }
        }
        .modifier(ShellSync(shell: shell))
        .modifier(MacAppEvents(shell: shell))
        #if os(iOS)
        // iPad: a localhost link of another machine opens in the app (the forward lives here).
        .sheet(item: Binding(get: { model.forwards.webSheet }, set: { model.forwards.webSheet = $0 })) { s in
            ForwardWebSheet(model: model, sheet: s)
        }
        #endif
    }
}

/// The window's title: the selected workspace's label. Its own view, so a catalog change
/// re-evaluates this, not the whole window.
private struct WorkspaceTitle: ViewModifier {
    let model: AppModel
    func body(content: Content) -> some View {
        content.navigationTitle(model.selectedWorkspace?.label ?? "Yahui")
    }
}

/// What the shell follows (the displayed tab's view, the file panel, the focused terminal, the
/// terminal theme). Its own view: these keys read the displayed machine's catalog, and a change
/// there re-evaluates this, not the whole window.
private struct ShellSync: ViewModifier {
    let shell: Shell
    @Environment(\.theme) private var theme
    private var model: AppModel { shell.model }

    func body(content: Content) -> some View {
        let _ = PerfProbe.count("ShellSync")
        content
            .onChange(of: shell.displayKey, initial: true) { _, _ in shell.syncDisplay() }
            .onChange(of: FilesKey(ws: model.window.selectedWorkspace, tab: model.displayedTab?.id, tree: model.filePanel.sidebarTab,
                                   inspector: model.window.inspectorVisible, ownership: model.filePanel.ownership), initial: true) { old, new in
                if old.inspector != new.inspector { shell.inspectorVisibilityChanged(new.inspector) } else { shell.syncFiles() }
            }
            .onChange(of: shell.focusKey, initial: true) { _, _ in shell.syncFocusedTerminal() }
            .onChange(of: theme.id, initial: true) { _, _ in shell.applyTheme(theme) }
            .onChange(of: model.terminalSettings.value) { _, _ in shell.applyTheme(theme, force: true) }
    }
}

/// The right panel's width: its range, or its minimum in a narrow window (the split view keeps a
/// column's width when the window shrinks; a fixed width makes it give the room back).
private struct InspectorWidth: ViewModifier {
    let narrow: Bool
    private typealias Layout = DesignTokens.Layout
    func body(content: Content) -> some View {
        // One modifier either way (the panel keeps its identity and state across the switch).
        content.inspectorColumnWidth(min: Layout.macInspectorMin, ideal: narrow ? Layout.macInspectorMin : Layout.macInspectorIdeal,
                                     max: narrow ? Layout.macInspectorMin : Layout.macInspectorMax)
    }
}

/// A width kept for reading later without redrawing the view (a reference: writes are not observed).
final class MeasuredWidth {
    var value: Double?
}

/// The sidebar's width: its range, or its minimum in a narrow window; `measured` is told the
/// column's width. The column width is the outermost modifier of the sidebar column (measuring
/// outside it, the split view no longer held the column at its minimum: e4fc4f9, again in ad339ea).
struct SidebarWidth: ViewModifier {
    let narrow: Bool
    var measured: (Double) -> Void = { _ in }
    private typealias Layout = DesignTokens.Layout
    func body(content: Content) -> some View {
        content
            .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { measured(Double($0)) }
            .navigationSplitViewColumnWidth(min: Layout.macSidebarMin, ideal: narrow ? Layout.macSidebarMin : Layout.macSidebarIdeal,
                                            max: narrow ? Layout.macSidebarMin : Layout.macSidebarMax)
    }
}

/// What the window's column logic did last (the checks' state dump: `columns`).
public enum ColumnDebug {
    public nonisolated(unsafe) static var state: [String: Any] = [:]
    public nonisolated(unsafe) static var log: [String] = []
    static func note(_ s: String) {
        log.append(s)
        if log.count > 30 { log.removeFirst(log.count - 30) }
    }
}

/// What the file panel follows: the selected workspace and Herdr tab, the Files tab, the right sidebar.
private struct FilesKey: Equatable {
    var ws: WorkspaceRef?
    var tab: String?
    var tree: SidebarTab
    var inspector: Bool
    var ownership: FileTabsOwnership
}

/// The Mac's window around the shell: transparent, its toolbar hidden, its
/// minimum size, the window configuration (visibility, the toast panel).
/// The iPad's window is the system's.
private struct MacWindowChrome: ViewModifier {
    let shell: Shell
    private typealias Layout = DesignTokens.Layout

    func body(content: Content) -> some View {
        #if os(macOS)
        content
            .containerBackground(.clear, for: .window)
            .background(WindowConfiguration(shell: shell))
            // An empty window toolbar: with the unified toolbar style it gives the
            // titlebar the height that centers the traffic lights on the tab row.
            // Its view is hidden (WindowConfigurationView): on macOS 26 it spans the
            // titlebar strip and takes every click meant for the tab strip under it.
            .toolbar { ToolbarSpacer(.flexible) }
            .toolbarBackgroundVisibility(.hidden, for: .windowToolbar)
            .frame(minWidth: Layout.macWindowMinWidth, minHeight: Layout.macWindowMinHeight)
        #else
        content.toolbar(.hidden, for: .navigationBar)
        #endif
    }
}

/// The app's own events: the Dock badge, hidden / unhidden, active. The
/// iPad's shell follows the scene's phase instead.
private struct MacAppEvents: ViewModifier {
    let shell: Shell
    private var model: AppModel { shell.model }

    func body(content: Content) -> some View {
        #if os(macOS)
        content
            // The Dock badge counts the terminals that wait on the user (backlog platform note): the main shell's.
            .onChange(of: NeedsYouBadge.label(Array(model.catalog.catalogs.values), asking: model.askingTerminals), initial: true) { _, label in
                if shell.ownsAppState { NSApp.dockTile.badgeLabel = label }
            }
            .onReceive(NotificationCenter.default.publisher(for: NSApplication.didHideNotification)) { _ in shell.appHidden = true }
            .onReceive(NotificationCenter.default.publisher(for: NSApplication.didUnhideNotification)) { _ in shell.appHidden = false }
            .onReceive(NotificationCenter.default.publisher(for: NSApplication.didBecomeActiveNotification)) { _ in
                shell.runtime.setAppFocus(true)
            }
            .onReceive(NotificationCenter.default.publisher(for: NSApplication.didResignActiveNotification)) { _ in
                shell.runtime.setAppFocus(false)
            }
        #else
        content
        #endif
    }
}

/// The displayed tab's plates, or why there are none.
private struct DetailContent: View {
    let shell: Shell
    private var model: AppModel { shell.model }

    var body: some View {
        let _ = PerfProbe.count("DetailContent")
        Group {
            switch model.connection.phase {
            case .noInvite:
                // Plain copy, no shell commands.
                ContentUnavailableView {
                    Label(L10n.t("empty.detail.noInvite"), systemImage: "envelope")
                } description: {
                    Text(L10n.t("empty.detail.noInviteMessage"))
                } actions: {
                    if let open = shell.openInvite {
                        Button(L10n.t("empty.detail.openInvite"), action: open).help(L10n.t("empty.detail.noInviteHelp"))
                    }
                }
            case .failed(let message):
                if let p = model.hubProblem {
                    // The app's own hub could not start: what happened and what to do.
                    ContentUnavailableView {
                        Label(L10n.t("machines.hubFailed"), systemImage: "exclamationmark.triangle")
                    } description: {
                        VStack(spacing: 6) {
                            Text(p.message)
                            if !p.remedy.isEmpty { richText(p.remedy) }
                        }
                    }
                    .debugFrame("hub-problem")
                } else {
                    ContentUnavailableView {
                        Label(L10n.t("empty.detail.cannotStart"), systemImage: "exclamationmark.triangle")
                    } description: { Text(message) } actions: {
                        if let open = shell.openInvite { Button(L10n.t("empty.detail.openInvite"), action: open) }
                    }
                }
            case .connecting:
                ContentUnavailableView {
                    ProgressView()
                    Text(L10n.t("empty.detail.connecting")).font(.title3)
                } description: { Text(model.inviteSource ?? "") }
            case .ready:
                ready
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .debugFrame("detail")
    }

    @ViewBuilder private var ready: some View {
        if model.connection.machines.isEmpty, let store = model.machineStore {
            // The app's own hub with no machine online yet: add one.
            ContentUnavailableView {
                Label(L10n.t("machines.empty"), systemImage: "desktopcomputer")
            } description: {
                Text(L10n.t("machines.emptyMessage"))
            } actions: {
                HStack {
                    if store.thisMac == nil {
                        Button(L10n.t("machines.addThisMac")) {
                            store.beginSetup()
                            Task { await store.setup?.next() }
                        }
                        .debugFrame("empty-add-this-mac")
                    }
                    Button(L10n.t("machines.addMachine")) { store.openAddMachine() }
                        .debugFrame("empty-add-machine")
                }
            }
            .debugFrame("empty-machines")
        } else if model.connection.machines.isEmpty {
            ContentUnavailableView(L10n.t("empty.detail.noMachines"), systemImage: "desktopcomputer.trianglebadge.exclamationmark",
                                   description: Text(L10n.t(model.connection.allHubsDown ? "empty.detail.noHub" : "empty.detail.noMachinesListed")))
        } else if let ref = model.window.selectedWorkspace {
            if model.catalog.catalog(ref.machineId) == nil {
                ContentUnavailableView {
                    ProgressView()
                    Text(L10n.t("empty.detail.loadingWorkspace")).font(.title3)
                }
            } else if model.selectedWorkspace == nil && model.displayedTab == nil {
                // Closing the selected workspace selects a neighbour, never nothing; should a vanished
                // selection remain anyway, show nothing. (A workspace just created shows its pending pane.)
                Color.clear
            } else if let tab = model.displayedTab {
                let session = shell.pool.current.flatMap { $0.tabId == tab.id ? $0 : nil }
                PaneGrid(model: model, tab: tab, session: session, surfaces: shell.surfaces, ratioDrag: shell.ratioDrag) { shell.paneArea = $0 }
            } else {
                let a = model.canNewTab(ref)
                ContentUnavailableView {
                    Label(L10n.t("empty.detail.noTabs"), systemImage: "rectangle.split.2x1")
                } actions: {
                    if !a.isHidden {
                        Button(ShortcutCommand.newTab.title) { Task { await model.newTab(in: ref) } }
                            .disabled(!a.isEnabled)
                            .hoverTip(a.reason)
                            .debugFrame("empty-new-tab")
                    }
                }
            }
        } else {
            ContentUnavailableView {
                Label(L10n.t("empty.detail.selectWorkspace"), systemImage: "sidebar.left")
            } actions: {
                if !model.window.sidebarVisible {
                    Button(L10n.t("empty.detail.showSidebar")) { model.window.sidebarVisible = true }
                }
            }
        }

    }
}

#if os(macOS)
extension Scene {
    /// The main window's chrome: no title row, and the unified toolbar's
    /// taller titlebar, which centers the traffic lights on the tab row.
    public func macWindowStyle() -> some Scene {
        windowStyle(.hiddenTitleBar).windowToolbarStyle(.unified)
    }
}
#endif
