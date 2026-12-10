#if os(macOS)
import AppKit
#else
import UIKit
#endif
import AppState
import DesignSystem
import SwiftUI
import TerminalKit
import TerminalSession

/// Frames of named elements in window coordinates (top-left origin), for
/// the debug control socket's state dump: checks click and drag real
/// screen positions instead of calling into the views.
@MainActor public final class DebugFrames {
    public static let shared = DebugFrames()
    /// Every `debugFrame` records (a walkthrough's control socket reads them); otherwise only
    /// the frames the app itself reads (`tab:`, dropping a pane on a tab). Set before the
    /// window's views are made.
    public nonisolated(unsafe) static var recordsAll = false
    static func records(_ id: String) -> Bool { recordsAll || id.hasPrefix("tab:") }
    public private(set) var frames: [String: CGRect] = [:]
    public func set(_ id: String, _ rect: CGRect?) { frames[id] = rect; owners[id] = nil }
    /// Which view instance last recorded a frame: a view that leaves clears
    /// only its own frame, so a row recreated under the same id (a List cell
    /// built again) keeps the new instance's frame when the old one's
    /// onDisappear comes after it (Core 3a/3c had no frame for a row on screen).
    private var owners: [String: UUID] = [:]
    /// The last frame of a view that left. Shown again where it was (a lazy stack's row after its
    /// parent closed and opened), its geometry callback does not run again: the frame comes from here.
    private var parked: [String: (owner: UUID, rect: CGRect)] = [:]
    func set(_ id: String, _ rect: CGRect, owner: UUID) { frames[id] = rect; owners[id] = owner; parked[id] = nil }
    func clear(_ id: String, owner: UUID) {
        guard owners[id] == nil || owners[id] == owner else { return }
        if let r = frames[id] { parked[id] = (owner, r) }
        frames[id] = nil; owners[id] = nil
    }
    func restore(_ id: String, owner: UUID) {
        guard frames[id] == nil, let p = parked[id], p.owner == owner else { return }
        frames[id] = p.rect; owners[id] = owner; parked[id] = nil
    }
    public func removeAll(prefix: String) {
        frames = frames.filter { !$0.key.hasPrefix(prefix) }
        parked = parked.filter { !$0.key.hasPrefix(prefix) }
    }
    /// Interaction events the walkthrough reads back (drag sessions, drops).
    public private(set) var events: [String] = []
    /// Every event recorded so far (`events` keeps the last 200): the checks count from it.
    public private(set) var eventsTotal = 0

    public func event(_ s: String) {
        eventsTotal += 1
        events.append(s)
        if events.count > 200 { events.removeFirst(events.count - 200) }
    }

}

extension View {
    /// Records this view's frame in window coordinates under `id`.
    public func debugFrame(_ id: String) -> some View { modifier(DebugFrameRecorder(id: id)) }
}

private struct DebugFrameRecorder: ViewModifier {
    let id: String
    @State private var token = UUID()

    func body(content: Content) -> some View {
        if DebugFrames.records(id) {
            content
                .onGeometryChange(for: CGRect.self) { $0.frame(in: .global) } action: { DebugFrames.shared.set(id, $0, owner: token) }
                .onAppear { DebugFrames.shared.restore(id, owner: token) }
                .onDisappear { DebugFrames.shared.clear(id, owner: token) }
        } else {
            content
        }
    }
}

/// What a plate shows below its header.
public enum PlateContent: Equatable {
    case terminal(String)
    /// The pane's conversation (chat mode).
    case chat(String)
    case placeholder(symbol: String, title: String, message: String?, progress: Bool, retry: Bool)
    /// A shell pane being created (pending): its terminal, still empty.
    case newTerminal
}

/// The displayed tab's layout tree as glass plates (`PaneGeometry`): one
/// plate per pane with a 40pt header, 8pt gaps that resize their split when
/// dragged, and a maximized pane alone at the plate area. Reports the size
/// of the whole tab area in cells to the tab's terminal session.
public struct PaneGrid: View {
    let model: AppModel
    let tab: TabInfo
    let session: TabTerminalSession?
    let surfaces: SurfaceRegistry
    let ratioDrag: RatioDrag
    /// The grid's size whenever it changes (the shell sizes a session it
    /// shows from it: `Shell.syncDisplay`).
    let onArea: ((CGSize) -> Void)?
    @State private var drag = PaneDragHandler()
    @State private var slideReport = SlideReportBox()
    @Environment(\.theme) private var theme
    @Environment(\.paneAreaSlide) private var slide

    public static let contentInset: Double = 6

    public init(model: AppModel, tab: TabInfo, session: TabTerminalSession?, surfaces: SurfaceRegistry, ratioDrag: RatioDrag,
                onArea: ((CGSize) -> Void)? = nil) {
        self.model = model; self.tab = tab; self.session = session; self.surfaces = surfaces; self.ratioDrag = ratioDrag
        self.onArea = onArea
    }

    private typealias Layout = DesignTokens.Layout

    public var body: some View {
        let _ = PerfProbe.count("PaneGrid")
        GeometryReader { proxy in
            let size = proxy.size
            // The size told to Herdr: while the sidebar slides, the slide's end size, once.
            let reported = CGSize(width: slideReport.value.width(measured: size.width, change: slide), height: size.height)
            let gap = Double(Layout.macSidebarInset)
            if let layout = tab.layout {
                let maximized = model.shownAlone(in: tab)
                // Herdr gives a zoomed tab's pane the whole tab surface: the
                // size reported is then one plate's, so the zoomed terminal
                // fills its plate.
                let sizeLayout = Self.sizeLayout(tab, layout)
                let plates = PaneGeometry.visiblePlates(layout, maximized: maximized, width: size.width, height: size.height, gap: gap) { path, r in
                    ratioDrag.ratio(tabId: tab.id, path: path, catalog: r)
                }
                ZStack(alignment: .topLeading) {
                    // The glass of every plate in one container, behind the
                    // content: a glass container draws its glass over whatever
                    // else it holds, so the headers and terminals are a separate
                    // layer on top (never glass on glass).
                    GlassEffectContainer(spacing: Layout.macPlateGlassSpacing) {
                        ZStack(alignment: .topLeading) {
                            ForEach(plates.panes) { plate in
                                PlateGlass(focused: model.window.focusedPane(in: tab) == plate.id)
                                    .frame(width: max(0, plate.rect.width), height: max(0, plate.rect.height))
                                    .offset(x: plate.rect.x, y: plate.rect.y)
                            }
                        }
                        .frame(width: size.width, height: size.height, alignment: .topLeading)
                    }
                    .allowsHitTesting(false)
                    .accessibilityHidden(true)
                    ForEach(plates.panes) { plate in
                        PanePlate(model: model, tab: tab, paneId: plate.id, session: session, surfaces: surfaces,
                                  maximized: maximized == plate.id, width: plate.rect.width, drag: drag)
                            .opacity(drag.dragging == plate.id ? 0.55 : 1)
                            .frame(width: max(0, plate.rect.width), height: max(0, plate.rect.height))
                            // Inside the offset: the recorded frame includes it.
                            .debugFrame("plate:\(plate.id)")
                            .offset(x: plate.rect.x, y: plate.rect.y)
                    }
                    ForEach(plates.gaps, id: \.path) { g in
                        GapHandle(gap: g, enabled: model.canSetRatio, gapWidth: gap) { ratio, ended in
                            if ended { ratioDrag.ended(tabId: tab.id, path: g.path, ratio: ratio) }
                            else { ratioDrag.changed(tabId: tab.id, path: g.path, ratio: ratio) }
                        }
                    }
                    // The drop preview of a header drag: a translucent target.
                    if let p = drag.preview {
                        RoundedRectangle(cornerRadius: DesignTokens.Radius.plate)
                            .fill(theme.color(.nativeAccent).opacity(0.18))
                            .overlay(RoundedRectangle(cornerRadius: DesignTokens.Radius.plate)
                                .strokeBorder(theme.color(.nativeAccent), lineWidth: 2))
                            .frame(width: p.rect.width, height: p.rect.height)
                            .offset(x: p.rect.minX, y: p.rect.minY)
                            .allowsHitTesting(false)
                            .debugFrame("drop-preview")
                    }
                }
                .frame(width: size.width, height: size.height, alignment: .topLeading)
                .coordinateSpace(name: PaneGrid.space)
                .onGeometryChange(for: CGRect.self) { $0.frame(in: .global) } action: { drag.gridFrame = $0 }
                .onChange(of: plates.panes, initial: true) { _, p in
                    drag.plates = Dictionary(p.map { ($0.id, CGRect(x: $0.rect.x, y: $0.rect.y, width: $0.rect.width, height: $0.rect.height)) },
                                             uniquingKeysWith: { a, _ in a })
                    drag.tab = tab
                    drag.model = model
                }
                .onChange(of: SizeKey(layout: sizeLayout, size: reported), initial: true) { _, key in onArea?(key.size); report(key) }
                .onChange(of: session?.phase) { _, _ in report(SizeKey(layout: sizeLayout, size: reported)) }
                // The tab's session may be created after the grid got its size.
                .onChange(of: session.map { ObjectIdentifier($0) }) { _, _ in report(SizeKey(layout: sizeLayout, size: reported)) }
            } else {
                ContentUnavailableView(L10n.t("empty.detail.emptyTab"), systemImage: "rectangle.dashed",
                                       description: Text(L10n.t("empty.detail.emptyTabMessage")))
                    .frame(width: size.width, height: size.height)
            }
        }
    }

    static let space = "yahui-pane-grid"

    struct SizeKey: Equatable {
        var layout: LayoutTree
        var size: CGSize
    }

    /// The whole tab area in cells: the largest size whose layout fits every plate.
    private func report(_ key: SizeKey) {
        guard let session else { return }
        Self.size(session, layout: key.layout, area: key.size, cell: surfaces.runtime.cellSize)
    }

    /// The layout the tab's size is computed for: Herdr gives a zoomed tab's
    /// pane the whole tab surface.
    static func sizeLayout(_ tab: TabInfo, _ layout: LayoutTree) -> LayoutTree { tab.sharedZoom.map { .pane($0) } ?? layout }

    /// Opens an idle session at the tab area's size in cells (the largest
    /// size whose layout fits every plate), or sends an open one that size.
    static func size(_ session: TabTerminalSession, layout: LayoutTree, area: CGSize, cell: CGSize) {
        // Transient layouts (a window or column animating in) are not a size to send.
        guard area.width > 200, area.height > 120 else { return }
        let s = PaneGeometry.viewSize(layout, areaWidth: area.width, areaHeight: area.height,
                                      gap: Double(Layout.macSidebarInset), header: Double(Layout.macPlateHeaderHeight),
                                      inset: Self.contentInset, cellWidth: cell.width, cellHeight: cell.height)
        switch session.phase {
        case .idle: session.open(cols: s.cols, rows: s.rows)
        case .open, .opening: session.resize(cols: s.cols, rows: s.rows)
        case .ended: break
        }
    }

    /// The same for the session of `tab` shown in a grid of `area` points
    /// (the shell, when it shows a session: see `Shell.syncDisplay`).
    public static func size(_ session: TabTerminalSession, tab: TabInfo, area: CGSize, cell: CGSize) {
        guard session.tabId == tab.id, let layout = tab.layout else { return }
        size(session, layout: sizeLayout(tab, layout), area: area, cell: cell)
    }
}

/// The grid's `SlideReport`, kept across its evaluations without redrawing it (a reference:
/// writes are not observed).
final class SlideReportBox {
    var value = SlideReport()
}

extension EnvironmentValues {
    /// While the sidebar column slides: how much it changes the pane area's width
    /// (`PaneAreaHold.change`); nil otherwise. The grid then reports its end size once.
    @Entry public var paneAreaSlide: Double? = nil
}

/// The divider between two plates: dragging it previews the ratio and
/// submits `layout.set_ratio` (trailing-debounced).
private struct GapHandle: View {
    let gap: PaneGeometry.Gap
    let enabled: Bool
    let gapWidth: Double
    let changed: (Double, Bool) -> Void
    @State private var hovering = false
    @State private var dragging: DividerDrag?

    var body: some View {
        let _ = PerfProbe.count("GapHandle")
        let r = gap.rect
        // A slightly wider hit area than the 8pt gap, centred on it.
        let grow = 4.0
        let hit = gap.axis == .horizontal
            ? CGRect(x: r.x - grow, y: r.y, width: r.width + 2 * grow, height: r.height)
            : CGRect(x: r.x, y: r.y - grow, width: r.width, height: r.height + 2 * grow)
        Color.clear
            .contentShape(Rectangle())
            .frame(width: hit.width, height: hit.height)
            .debugFrame("gap:\(gap.path.map(\.rawValue).joined(separator: "/"))")
            .offset(x: hit.minX, y: hit.minY)
            .onHover { inside in
                guard enabled else { return }
                if inside { Platform.resizeCursor(true, columns: gap.axis == .horizontal) }
                else if hovering { Platform.resizeCursor(false, columns: gap.axis == .horizontal) }
                hovering = inside
            }
            // Double-click a gap: back to half and half.
            .onTapGesture(count: 2) {
                guard enabled else { return }
                changed(0.5, true)
            }
            // In the window's space (the gap moves with the drag): the ratio follows the
            // pointer from where it was grabbed, and the release commits the last ratio shown.
            .gesture(DragGesture(minimumDistance: 1, coordinateSpace: .global)
                .onChanged { v in
                    guard enabled else { return }
                    let horizontal = gap.axis == .horizontal
                    var d = dragging ?? gap.drag(from: horizontal ? v.startLocation.x : v.startLocation.y, gap: gapWidth)
                    changed(d.move(to: horizontal ? v.location.x : v.location.y), false)
                    dragging = d
                }
                .onEnded { _ in
                    guard enabled, let d = dragging else { return }
                    dragging = nil
                    changed(d.value, true)
                })
            .accessibilityLabel(L10n.t(gap.axis == .horizontal ? "plate.resizeColumns" : "plate.resizeRows"))
    }
}

/// One pane: a Liquid Glass plate (`RoundedRectangle(16)`, 9% hairline)
/// with a 40pt header and the content drawn transparently over the glass.
struct PanePlate: View {
    let model: AppModel
    let tab: TabInfo
    let paneId: String
    let session: TabTerminalSession?
    let surfaces: SurfaceRegistry
    let maximized: Bool
    var width: Double = .infinity
    let drag: PaneDragHandler
    @State private var hovered = false
    @Environment(\.theme) private var theme

    private typealias Layout = DesignTokens.Layout

    private var catalog: CatalogSnapshot? { model.displayedCatalog }
    private var pane: PaneInfo? { catalog?.pane(paneId) }
    /// With its pending request ("Needs approval" in the header; derived from the watched conversation).
    private var terminal: TerminalInfo? {
        pane?.terminalId.flatMap { catalog?.terminal($0) }.map { model.withRequests($0, machineId: catalog?.machineId ?? "") }
    }
    private var focused: Bool { model.window.focusedPane(in: tab) == paneId }
    /// Asked when a keyboard claim runs (the views' `focused` is SwiftUI's last update): the panes still
    /// have the focus and this is still the focused pane. A claim may take the keyboard from another pane
    /// (KeyboardHandoff), never back from one clicked meanwhile.
    private var stillWants: @MainActor () -> Bool {
        { [weak model, tab, paneId] in
            guard let model else { return false }
            return model.focusArea == .panes && model.window.focusedPane(in: model.displayedTab ?? tab) == paneId
        }
    }

    var body: some View {
        let _ = PerfProbe.count("PanePlate")
        let shape = RoundedRectangle(cornerRadius: DesignTokens.Radius.plate, style: .circular)
        VStack(spacing: 0) {
            PlateHeader(model: model, tab: tab, paneId: paneId, pane: pane, terminal: terminal, maximized: maximized,
                        focused: focused, hovered: hovered, width: width, drag: drag)
            contentView
                .padding([.leading, .trailing, .bottom], PaneGrid.contentInset)
                .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        }
        .clipShape(shape)
        .contentShape(shape)
        .onHover { h in
            hovered = h
            if h { DebugFrames.shared.event("hover plate \(paneId)") }
        }
        .simultaneousGesture(TapGesture().onEnded { focus() })
    }

    private func focus() {
        model.window.focusPane(paneId, in: tab.id)
        model.focusArea = .panes

        session?.setFocused(true)
        #if os(macOS)
        if case .chat = content, let c = ChatViewRegistry.shared.existing(machineId: machineId, paneId: paneId, model: model), let w = c.webView.window {
            w.makeFirstResponder(c.webView)
        } else if let tid = pane?.terminalId, let s = surfaces.surface(tid), let w = s.view.window { w.makeFirstResponder(s.view) }
        #endif
        // iPad: a tap in a terminal or a page takes the keyboard itself.
    }

    private var machineId: String { model.window.selectedWorkspace?.machineId ?? "" }

    #if os(macOS)
    /// The pane's context menu for a right-click in its content (built when it opens).
    private var paneMenuItems: @MainActor () -> [NSMenuItem] {
        { [model, machineId, paneId] in PaneContextMenu.items(model: model, machineId: machineId, paneId: paneId) }
    }
    private var paneMenu: @MainActor () -> NSMenu? {
        { [model, machineId, paneId] in PaneContextMenu.menu(model: model, machineId: machineId, paneId: paneId) }
    }
    #else
    private var paneMenuItems: (@MainActor () -> Void)? { nil }
    private var paneMenu: (@MainActor () -> Void)? { nil }
    #endif

    private var content: PlateContent {
        guard let pane else {
            // A pane being created here: its agent's starting chat, else its empty terminal.
            if model.pendingPane(machineId, paneId) != nil {
                return model.paneMode(machineId, paneId) == .chat ? .chat(paneId) : .newTerminal
            }
            return .placeholder(symbol: "hourglass", title: L10n.t("plate.loading"), message: nil, progress: true, retry: false)
        }
        // The chat: a bound conversation shown in chat mode (read devices may watch it).
        if model.paneMode(machineId, paneId) == .chat, model.selectedMachine?.reachable != false {
            return .chat(paneId)
        }
        guard case .terminal(let tid) = pane.content else {
            if case .other(let kind) = pane.content {
                return .placeholder(symbol: "rectangle.dashed", title: L10n.t("plate.otherKind", kind.capitalized),
                                    message: L10n.t("plate.otherKindMessage"), progress: false, retry: false)
            }
            return .placeholder(symbol: "questionmark.square.dashed", title: L10n.t("plate.unknownKind"), message: nil, progress: false, retry: false)
        }
        if let m = model.selectedMachine, !m.reachable {
            return .placeholder(symbol: "network.slash", title: L10n.t("plate.unreachable", m.label),
                                message: L10n.t("plate.unreachableMessage"), progress: false, retry: false)
        }
        if let m = model.selectedMachine, m.readOnly {
            return .placeholder(symbol: "eye", title: L10n.t("plate.readOnly"), message: L10n.t("plate.readOnlyMessage", m.label),
                                progress: false, retry: false)
        }
        switch session?.phase {
        case .ended(_, let message):
            // The reason in words only: no code.
            return .placeholder(symbol: "exclamationmark.triangle", title: L10n.t("plate.ended"),
                                message: message.isEmpty ? nil : message, progress: false, retry: true)
        case .open where session?.surfaceIds.contains(tid) == true:
            return .terminal(tid)
        case _ where surfaces.isKept(tid):
            // The terminal's last screen while its view (re)opens.
            return .terminal(tid)
        case .open:
            return .placeholder(symbol: "terminal", title: L10n.t("plate.waiting"), message: nil, progress: true, retry: false)
        default:
            return .placeholder(symbol: "terminal", title: L10n.t("plate.connecting"), message: nil, progress: true, retry: false)
        }
    }

    @ViewBuilder private var contentView: some View {
        switch content {
        case .chat:
            let chat = ChatPaneContent(controller: ChatViewRegistry.shared.controller(machineId: machineId, paneId: paneId, model: model),
                                       session: model.chatSession(machineId, paneId),
                                       launchJSON: model.paneLaunch(machineId, paneId)?.json,
                                       metaJSON: ChatMeta.json(model: model, machineId: machineId, paneId: paneId),
                                       themeId: theme.id, focused: focused && model.focusArea == .panes,
                                       terminalId: pane?.terminalId, contextMenu: paneMenuItems, stillWants: stillWants)
            #if os(macOS)
            chat.chatZoom(model.preferences.chatZoomPercent)
                .debugFrame("chat:\(paneId)")
                .accessibilityLabel(L10n.t("plate.chat"))
            #else
            chat.debugFrame("chat:\(paneId)").accessibilityLabel(L10n.t("plate.chat"))
            #endif
        case .terminal(let tid):
            // The focused pane's terminal takes the keyboard only while the panes
            // have the focus: a click on a sidebar row keeps it there (Return renames
            // the row, ⌘T reaches the menu), and a later click in the terminal moves it.
            TerminalPaneContent(surface: surfaces.surface(tid), focused: focused && model.focusArea == .panes,
                                stillWants: stillWants, contextMenu: paneMenu)
                .debugFrame("terminal:\(paneId)")
        case .newTerminal:
            // The terminal draws on the plate's glass (no background of its own).
            Color.clear.frame(maxWidth: .infinity, maxHeight: .infinity)
                .debugFrame("new-terminal:\(paneId)")
        case let .placeholder(symbol, title, message, progress, retry):
            VStack(spacing: 10) {
                if progress { ProgressView().controlSize(.small) } else {
                    Image(systemName: symbol).font(.system(size: 22)).foregroundStyle(theme.color(.nativeSecondary))
                }
                Text(title).font(.yahui(.macPaneTitle)).foregroundStyle(theme.color(.nativeText))
                if let message {
                    Text(message).font(.yahui(.macPaneSubtitle)).foregroundStyle(theme.color(.nativeSecondary))
                        .multilineTextAlignment(.center)
                }
                if retry { Button(L10n.t("plate.retry")) { session?.retry() }.debugFrame("retry:\(paneId)") }
            }
            .padding()
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
    }
}

/// One plate's glass: quieter glass, or the focused level and a deeper
/// shadow, outlined by a 1pt hairline (the old WorkspacePlate).
struct PlateGlass: View {
    let focused: Bool
    @Environment(\.theme) private var theme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        let _ = PerfProbe.count("PlateGlass")
        let shape = RoundedRectangle(cornerRadius: DesignTokens.Radius.plate, style: .circular)
        Color.clear.animation(reduceMotion ? nil : .timingCurve(DesignTokens.Easing.easeStandard, duration: DesignTokens.Motion.durFast)) { content in
            content
                .yahuiSurface(focused ? .plateFocused : .plate, in: shape)
                .overlay(shape.strokeBorder(theme.color(.nativeSeparator), lineWidth: DesignTokens.Layout.macSeparator))
                .yahuiShadow(focused ? .plateFocused : .plate)
        }
    }
}

