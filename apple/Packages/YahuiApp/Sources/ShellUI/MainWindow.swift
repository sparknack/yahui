#if os(macOS)
import AppKit
#endif
import AppState
import ChatHost
import DesignSystem
import PaneLayout
#if os(iOS)
import SharedUI
#endif
import SwiftUI
import TerminalSession

/// The main window: a transparent window (opaque with the Opaque pane
/// background) with no visible toolbar or title row; the tab capsule and the
/// pane plates share one inset, one top line and `radius-plate`. The Mac's
/// sidebar and inspector are the split view's own glass panels, which their
/// content fills; both reach the window's top. Touch draws its own: the sidebar
/// card at the left edge (`TouchSidebarColumns`), the inspector panel at the
/// right (`InspectorPanelOverlay`).
/// Structure ported from the old app's MacWindow.
public struct MainWindow: View {
    let shell: Shell
    let touchSidebar: AnyView?
    let notice: AnyView?

    public static let space = "yahui-window-content"

    public init(shell: Shell) {
        self.shell = shell
        touchSidebar = nil
        notice = nil
    }

    /// Touch (iPad, the iPhone Duo laid flat): `sidebar` in the sidebar card instead of the Mac
    /// sidebar; `notice` (the app's toasts) at the top of the pane area, under the tab row.
    public init<S: View, N: View>(shell: Shell, @ViewBuilder touchSidebar: () -> S, @ViewBuilder notice: () -> N) {
        self.shell = shell
        self.touchSidebar = AnyView(touchSidebar())
        self.notice = AnyView(notice())
    }

    public var body: some View {
        MainWindowContent(shell: shell, touchSidebar: touchSidebar, notice: notice).yahuiThemeRoot()
    }
}

struct MainWindowContent: View {
    let shell: Shell
    /// The touch sidebar (`MainWindow(shell:touchSidebar:notice:)`); nil: the Mac sidebar.
    var touchSidebar: AnyView? = nil
    var notice: AnyView? = nil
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
    /// The room the sidebar takes when shown (`SidebarColumnWidth`).
    @State private var sidebarColumn: SidebarColumnWidth
    /// Touch: a live resize of the window under way holds the layout (`LayoutRest`) until it ends.
    @State private var resizeHold: LayoutHold?
    /// Touch: the inspector as a column or sliding over the plates (`InspectorPlacementTracker`).
    @State private var inspectorPlacement: InspectorPlacement?
    /// Touch: where the inspector's panel is on screen (`InspectorPanelOverlay`).
    @State private var inspectorSlide = InspectorSlide()
    /// Touch: the sidebar card beside the plates or over them (`SidebarFit`), from the window's width.
    @State private var sidebarPlacement: SidebarPlacement?
    /// Touch: the window's latest width (read when another input changes; not observed).
    @State private var windowWidth = MeasuredWidth()
    #if os(iOS)
    /// Touch: where the sidebar card is on screen.
    @State private var sidebarSlide = EdgePanelSlide(edge: .leading, travel: TouchSidebar.travel)
    /// Touch: the card's half of a window its fold divides left and right (`SidebarHalves`); nil: the usual card.
    @State private var sidebarHalves: SidebarHalves?
    /// The system's fold (a foldable iPhone partly open): the sidebar and the plates divide at it.
    @Environment(\.screenPlaces) private var places
    #endif
    /// Touch: the tab overview, pulled down from the tab capsule.
    @State private var tabMotion = TabMotion()

    init(shell: Shell, touchSidebar: AnyView? = nil, notice: AnyView? = nil) {
        self.shell = shell
        self.touchSidebar = touchSidebar
        self.notice = notice
        // The Mac: until the column has been shown, it is expected to open at its ideal width.
        // Touch: the room comes from the placement (`placeSidebar`).
        _sidebarColumn = State(initialValue: SidebarColumnWidth(sidebarVisible: shell.model.window.sidebarVisible,
                                                                width: touchSidebar == nil ? DesignTokens.Layout.macSidebarIdeal : 0))
    }

    private func measured(sidebar: Double) {
        var c = sidebarColumn
        c.measured(sidebar, visible: model.window.sidebarVisible)
        if c != sidebarColumn { sidebarColumn = c }
    }

    /// How long a side column slides (`splitColumn`, or the toggle's `durBase`), and a little more.
    private static var columnSlide: Double { max(DesignTokens.Motion.splitColumn, DesignTokens.Motion.durBase) + 0.1 }

    /// The column slides: the layout is held meanwhile (`LayoutRest`: the pane area's size is
    /// reported once, at rest), and its width is measured again after.
    private func sidebarToggled(_ visible: Bool) {
        let settle = { sidebarColumn.settle(visible: visible) }
        if reduceMotion { settle(); return }
        let wait = Self.columnSlide
        LayoutRest.shared.hold(.sidebar, for: .seconds(wait))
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
        windowWidth.value = Double(w)
        placeSidebar()
        let narrow = Platform.isMac && w < MainWindowContent.narrowBelow
        ColumnDebug.state = ["window": w, "measured": measured, "narrow": narrowWindow]
        guard narrow != narrowWindow else { return }
        narrowWindow = narrow
        ColumnDebug.note("w=\(Int(w)) narrow=\(narrow)")
    }

    /// Touch: the sidebar's placement from the window's width and the pane font's cell width, and the
    /// room it takes (the inspector's rule reads it). A sidebar beside the plates when the window
    /// turns or narrows past the line goes away rather than lying over them.
    private func placeSidebar() {
        #if os(iOS)
        guard touchSidebar != nil, let w = windowWidth.value else { return }
        let fit = SidebarFit(cellWidth: Double(shell.runtime.cellSize.width), plateInset: PaneGrid.terminalInset,
                             gap: Double(Layout.macSidebarInset), sidebarWidth: Double(TouchSidebar.travel))
        // A fold that divides the window left and right: the card on one side of it, the detail on the other.
        let halves = fit.halves(window: w, fold: places.division)
        if halves != sidebarHalves { sidebarHalves = halves }
        let p = halves == nil ? fit.placement(window: w) : .beside
        let old = sidebarPlacement
        if p != old {
            sidebarPlacement = p
            if old == .beside, p == .over, model.window.sidebarVisible {
                var t = Transaction()
                t.disablesAnimations = true
                withTransaction(t) { model.window.sidebarVisible = false }
            }
        }
        var c = sidebarColumn
        c.takes(halves?.room ?? fit.room(p))
        if c != sidebarColumn { sidebarColumn = c }
        #endif
    }

    /// Touch: a live resize of the window began or ended (one terminal resize when it ends).
    private func interactiveResize(_ resizing: Bool) {
        resizeHold = LayoutRest.shared.held(resizeHold, while: resizing)
    }

    /// The Mac's sidebar column (on iPad only without a touch sidebar).
    private func macSidebar(_ toggle: Binding<NavigationSplitViewVisibility>) -> some View {
        SidebarView(shell: shell, visibility: toggle)
            .toolbar(removing: .sidebarToggle)
            .hidesNavigationBarOnPad()
            // Last on the column: the split view reads its width range from the column's root only
            // (a modifier after it, the measuring one of ad339ea, let a drag shrink it below its minimum).
            .modifier(SidebarWidth(narrow: narrowWindow) { measured(sidebar: $0) })
    }

    var body: some View {
        let _ = PerfProbe.count("MainWindowContent")
        // Toggle Sidebar (its buttons, the menu, the shortcut): the model decides.
        let toggle = Binding<NavigationSplitViewVisibility>(
            get: { model.window.sidebarVisible ? .all : .detailOnly },
            set: { model.window.sidebarVisible = $0 != .detailOnly })
        columns(toggle)
        .modifier(InspectorPlacementTracker(shell: shell, sidebarWidth: sidebarColumn.width, resizing: resizeHold != nil,
                                            placement: $inspectorPlacement))
        #if os(macOS)
        // The collapsed sidebar as its own panel from the window's left edge: above the split
        // view, not in it (no column shows, the panes keep their size).
        .overlay(alignment: .topLeading) {
            SidebarPeekPanel(shell: shell, visibility: toggle, width: sidebarColumn.width.map { CGFloat($0) } ?? Layout.macSidebarIdeal)
        }
        // Search (⇧⌘F): its palette over everything else of the window's content.
        .overlay { SearchPaletteOverlay(shell: shell) }
        #endif
        // A narrow window (at the 760 pt minimum): the columns keep the widths they had, and the
        // right panel ran past the window's right edge. Below `narrowBelow` both side columns take
        // their minimum widths, so the pane area keeps its own minimum inside the window.
        // The Mac only; touch places its sidebar by the same width (`placeSidebar`).
        // The window's own width decides (the split view's stays at its columns' sum while they do not
        // fit, and does not change while the window shrinks further): its resizes, and the view's.
        .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { windowResized($0) }
        #if os(macOS)
        .onReceive(NotificationCenter.default.publisher(for: NSWindow.didResizeNotification)) { n in
            if let w = n.object as? NSWindow, w === shell.window { windowResized(w.contentLayoutRect.width) }
        }
        #else
        .onChange(of: model.terminalSettings.value.fontSize) { _, _ in placeSidebar() }
        .onChange(of: places.division) { _, _ in placeSidebar() }
        .environment(\.paneCrease, places.crease)
        .onInteractiveResizeChange { interactiveResize($0) }
        #endif
        .animation(reduceMotion ? nil : .easeInOut(duration: DesignTokens.Motion.splitColumn), value: model.window.sidebarVisible)
        .onChange(of: model.window.sidebarVisible) { _, v in sidebarToggled(v) }
        // The Mac's inspector column slides too.
        .onChange(of: model.window.inspectorVisible) { _, _ in
            if Platform.isMac, !reduceMotion { LayoutRest.shared.hold(.inspector, for: .seconds(Self.columnSlide)) }
        }
        // Full screen with the menu bar revealed: right below it, with it (the traffic lights lie over the
        // top row, which makes room for them: `TopRow`).
        .padding(.top, shell.fullScreenTopInset)
        .animation(reduceMotion ? nil : .easeOut(duration: 0.2), value: shell.fullScreenTopInset)
        .animation(reduceMotion ? nil : .easeOut(duration: 0.2), value: shell.fullScreenLights != nil)
        .onChange(of: shell.fullScreenTopInset) { _, _ in
            if !reduceMotion { LayoutRest.shared.hold(.topInset, for: .milliseconds(200)) }
        }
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
                .closeKeys(L10n.t("forward.done")) { model.forwards.webSheet = nil }
        }
        #endif
    }

    /// The window's columns: touch, the detail and the sidebar card; the Mac, the split view.
    @ViewBuilder private func columns(_ toggle: Binding<NavigationSplitViewVisibility>) -> some View {
        #if os(iOS)
        if let touchSidebar {
            TouchSidebarColumns(shell: shell, sidebar: touchSidebar, slide: sidebarSlide, placement: sidebarPlacement,
                                cardWidth: sidebarHalves.map { CGFloat($0.cardWidth) } ?? TouchSidebar.width,
                                room: sidebarHalves.map { CGFloat($0.room) } ?? TouchSidebar.travel) {
                detail(toggle)
            }
            .background(BehindWindowBackdrop().ignoresSafeArea())
        } else {
            split(toggle)
        }
        #else
        split(toggle)
        #endif
    }

    private func split(_ toggle: Binding<NavigationSplitViewVisibility>) -> some View {
        // The split view's own changes. On the Mac it never shows the collapsed column itself: its
        // native peek (the pointer resting at the window's left edge) revealed it and pinned the
        // sidebar; the edge is the peek panel's (`SidebarPeekPanel`).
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
        return NavigationSplitView(columnVisibility: columns) {
            macSidebar(toggle)
        } detail: {
            detail(toggle)
        }
    }

    /// The tab row and the pane area, with the inspector.
    private func detail(_ toggle: Binding<NavigationSplitViewVisibility>) -> some View {
        let touch = touchSidebar != nil
        // The Mac's inspector is the split view's column; touch draws its own panel (`InspectorPanelOverlay`).
        let inspectorColumn = Platform.isMac
        let inspector = Binding(get: { model.window.inspectorVisible && inspectorColumn },
                                set: { if $0 || inspectorColumn { model.window.inspectorVisible = $0 } })
        return VStack(spacing: 0) {
            // The model's visibility, not the column's: Show Inspector is in the tab row only while the
            // inspector is hidden, whether it shows as a column or slides over (or a finger brings it in).
            TabStrip(shell: shell, sidebarVisibility: toggle,
                     inspectorPresented: Binding(get: { model.window.inspectorVisible || inspectorSlide.present },
                                                 set: { model.window.inspectorVisible = $0 }),
                     motion: tabMotion)
            .modifier(InspectorTabRowRoom(slide: inspectorSlide))
            // Touch, over the pane area: the row's end buttons may stand outside the row (`TabStrip.sideBar`).
            .zIndex(touch ? 1 : 0)
            // The file viewer beside the panes or over them (docs/01-overview/01.04).
            PaneAreaWithViewer(shell: shell) {
                DetailContent(shell: shell)
                    .debugFrame("pane-area")
            }
            // Touch: the overview comes down over the plates (inside the inspector's room).
            .modifier(TabMotionArea(shell: shell, motion: tabMotion))
            .modifier(InspectorPaneArea(shell: shell, slide: inspectorSlide, placement: inspectorPlacement))
            #if os(iOS)
            .modifier(SidebarEdgeSwipe(shell: shell, slide: touch ? sidebarSlide : nil))
            #endif
            // A refused action's reason, over the plates and clear of the tab row.
            .overlay(alignment: .top) { notice }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
        // A disabled control's reason (`hoverTip`), over the tab strip and every pane.
        .hoverTipHost()
        // The column keeps its size with the software keyboard up: the grid draws the plates above it
        // itself (`TouchLayout.keyboardPlates`), and no terminal is resized for it.
        .modifier(FootInset(touch: touch, keyboard: true))
        .ignoresSafeArea(.container, edges: Platform.titleBarEdges)
        .background(BehindWindowBackdrop().ignoresSafeArea())
        .modifier(WorkspaceTitle(model: model))
        .hidesNavigationBarOnPad()
        .inspector(isPresented: inspector) {
            InspectorView(shell: shell)
                .modifier(InspectorWidth(narrow: narrowWindow))
        }
        .overlay(alignment: .topTrailing) {
            InspectorPanelOverlay(shell: shell, slide: inspectorSlide, placement: inspectorPlacement)
                .modifier(FootInset(touch: touch))
        }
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
                                   inspector: model.window.inspectorVisible, ownership: model.filePanel.ownership,
                                   client: model.client.map { ObjectIdentifier($0) }), initial: true) { old, new in
                if old.inspector != new.inspector { shell.inspectorVisibilityChanged(new.inspector) } else { shell.syncFiles() }
            }
            .onChange(of: shell.focusKey, initial: true) { _, _ in shell.syncFocusedTerminal() }
            // The workspace the window shows, by any route (the one restored at launch too): a visit (Recent).
            .onChange(of: model.window.selectedWorkspace, initial: true) { _, w in if let w { model.visits.visit(w) } }
            .onChange(of: theme.id, initial: true) { _, _ in shell.applyTheme(theme) }
            .onChange(of: model.terminalSettings.value) { _, _ in shell.applyTheme(theme, force: true) }
    }
}

/// Touch: the detail column runs to the window's bottom edge, under the bottom safe area, so the
/// plates (their outer gap) and the inspector panel (its inset) end the gap above it, as the sidebar
/// card does (`TouchSidebarColumns`): all three by layout. `keyboard`: under the keyboard too, in
/// the same modifier (a separate `.ignoresSafeArea(.keyboard)` around it left the column the home
/// indicator's inset short while the keyboard was up).
private struct FootInset: ViewModifier {
    let touch: Bool
    var keyboard = false
    func body(content: Content) -> some View {
        if touch {
            content.ignoresSafeArea(keyboard ? [.container, .keyboard] : .container, edges: .bottom)
        } else if keyboard {
            content.ignoresSafeArea(.keyboard)
        } else {
            content
        }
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

/// What the file panel follows: the selected workspace and Herdr tab, the Files tab, the right sidebar,
/// the client (none until one is attached; another one after a reconnect), whose files and git APIs
/// the tree and the Changes are made with.
private struct FilesKey: Equatable {
    var ws: WorkspaceRef?
    var tab: String?
    var tree: SidebarTab
    var inspector: Bool
    var ownership: FileTabsOwnership
    var client: ObjectIdentifier?
}

/// The Mac's window around the shell: transparent or opaque as the pane
/// background says, its toolbar hidden, its minimum size, the window
/// configuration (visibility, the toast panel). The iPad's window is the system's.
private struct MacWindowChrome: ViewModifier {
    let shell: Shell
    private typealias Layout = DesignTokens.Layout
    @Environment(\.theme) private var theme
    @Environment(\.paneBackground) private var paneBackground

    func body(content: Content) -> some View {
        #if os(macOS)
        content
            .containerBackground(.clear, for: .window)
            .background(WindowConfiguration(shell: shell, paneBackground: paneBackground,
                                            backdrop: NSColor(theme.color(.nativeBackdrop))))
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
            // The Dock badge is the Needs You count (`NeedsYou.badge`): the main shell's.
            .onChange(of: NeedsYou.badge(model: model), initial: true) { _, label in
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
        #if os(macOS)
        // An unplaced terminal shown live over the pane area (`AppModel.peek`).
        .overlay {
            if let p = model.peek, let t = model.peekedTerminal {
                TerminalPeekOverlay(model: model, terminal: t, machineId: p.machineId, surfaces: shell.surfaces)
                    .id("\(p.machineId)/\(p.terminalId)")
            }
        }
        // The peek ends by itself once its terminal is placed or ends, and with a click outside it that
        // shows another workspace or tab.
        .onChange(of: model.peekedTerminal == nil) { _, gone in if gone { model.closePeek() } }
        .onChange(of: model.window.selectedWorkspace) { _, _ in model.closePeek() }
        .onChange(of: model.displayedTab?.id) { _, _ in model.closePeek() }
        #endif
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
                let session = shell.sessions.current(for: shell).flatMap { $0.tabId == tab.id ? $0 : nil }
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
