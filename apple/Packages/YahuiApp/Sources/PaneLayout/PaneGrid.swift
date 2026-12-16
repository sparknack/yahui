#if os(macOS)
import AppKit
#else
import UIKit
#endif
import AppState
import DesignSystem
import SharedUI
import SwiftUI
import TerminalKit
import TerminalSession

/// Frames of named elements in window coordinates (top-left origin), for
/// the debug control socket's state dump: checks click and drag real
/// screen positions instead of calling into the views.
@MainActor public final class DebugFrames {
    public static let shared = DebugFrames()
    /// Every `debugFrame` records (a walkthrough's control socket reads them); otherwise only
    /// the frames the app itself reads (`tab:` and `new-tab`, dropping a pane on a tab or ＋). Set
    /// before the window's views are made.
    public nonisolated(unsafe) static var recordsAll = false
    static func records(_ id: String) -> Bool { recordsAll || id.hasPrefix("tab:") || id == "new-tab" }
    /// Each id's frame: that of the view that showed last under it among those still shown.
    public private(set) var frames: [String: CGRect] = [:]

    /// One `debugFrame`'s last frame, kept in its view's state: a view shown again where it was (a lazy stack's row
    /// after its parent closed and opened) gets no geometry callback, and its frame is still here.
    @MainActor final class Record {
        var rect: CGRect?
        nonisolated init() {}
    }

    /// The views shown under each id, in the order they showed: the last one sets and takes away the id's frame. A
    /// view built again under the same id (a list's cell, a row below a modifier that switched branch, a window's
    /// content built again) shows before or after the one it replaces leaves, and either can report a move after
    /// the other showed. When the last one leaves, the one shown before it is the last again, and its next move
    /// gives the id its frame (not its old one: a closed window's views that never left stay here, and never move).
    private var shown: [String: [Record]] = [:]

    func moved(_ id: String, _ r: Record, to rect: CGRect) {
        r.rect = rect
        if shown[id]?.last === r { frames[id] = rect }
    }

    func appeared(_ id: String, _ r: Record) {
        shown[id, default: []].removeAll { $0 === r }
        shown[id, default: []].append(r)
        if let rect = r.rect { frames[id] = rect }
    }

    func left(_ id: String, _ r: Record) {
        guard var views = shown[id], let i = views.lastIndex(where: { $0 === r }) else { return }
        if i == views.count - 1 { frames[id] = nil }
        views.remove(at: i)
        shown[id] = views.isEmpty ? nil : views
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

    /// The views in here are hidden although they stay in the window (a collapsed column keeps its
    /// views, laid out outside the window): their `debugFrame`s are taken away while `hidden`, as they
    /// are when a view disappears, and come back when it shows again.
    public func debugFramesHidden(_ hidden: Bool) -> some View { environment(\.debugFramesHidden, hidden) }
}

extension EnvironmentValues {
    @Entry var debugFramesHidden = false
}

private struct DebugFrameRecorder: ViewModifier {
    let id: String
    @State private var record = DebugFrames.Record()
    @Environment(\.debugFramesHidden) private var hidden

    func body(content: Content) -> some View {
        if DebugFrames.records(id) {
            content
                .onGeometryChange(for: CGRect.self) { $0.frame(in: .global) } action: { DebugFrames.shared.moved(id, record, to: $0) }
                .onAppear { if !hidden { DebugFrames.shared.appeared(id, record) } }
                .onDisappear { DebugFrames.shared.left(id, record) }
                .onChange(of: hidden) { _, now in
                    if now { DebugFrames.shared.left(id, record) } else { DebugFrames.shared.appeared(id, record) }
                }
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
/// plate per pane with its header, 8pt gaps that resize their split when
/// dragged, and a maximized pane alone at the plate area. Panes that do not
/// fit at the fold threshold fold to header lines and too narrow left/right
/// splits stack (`PaneFit`, on every platform with its own threshold).
/// Reports the size of the whole tab area in cells to the tab's terminal
/// session.
///
/// By touch (`PlateMetrics.touch`): gaps carry a grabber, snap to 1/3, 1/2
/// and 2/3, show each terminal's size and the panes that would fold while
/// held, and write Herdr's ratio once, on release; a flick folds the pane it
/// points to (Yahui only). With the docked software keyboard up the plates
/// are drawn between the grid's top and the keyboard (`TouchLayout.keyboardPlates`):
/// the focused one in view, every other one's header where there is room; a
/// shortened terminal keeps its size and shows its bottom part, a chat or a
/// placeholder is laid out in what is left, and content that does not fit
/// there is not drawn (`TouchLayout.ContentRoom`: a plate given its header
/// line shows its header alone); the grid keeps its size, no terminal is
/// resized and nothing folds for it.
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
    /// The grid's frame in the window (the keyboard and the crease are in the window's space).
    @State private var gridFrame: CGRect = .zero
    /// The split whose gap a finger holds (touch).
    @State private var heldGap: [SplitStep]?
    /// The tab the grid showed at its last update: switching tabs is not animated.
    @State private var shownTab: String?
    @Environment(\.theme) private var theme
    @Environment(\.paneCrease) private var crease
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    /// A plate's content inset at the bottom, and at the sides of a chat or a placeholder.
    public static let contentInset: Double = 6
    /// A terminal's inset at each side: on the iPad and iPhone its text starts on the header icon's
    /// leading line; the Mac keeps `contentInset`.
    public static var terminalInset: Double { Platform.isMac ? contentInset : Double(Layout.macPlateHeaderLeading) }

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
            let gap = Double(Layout.macSidebarInset)
            let metrics = PlateMetrics.current
            if let layout = tab.layout {
                let shown = model.shownAlone(in: tab)
                // While a pinch moves one of the tab's plates the layout is drawn under it (`PlatePinch`).
                let pinching = PlatePinch.shared.pinches(tab: tab.id)
                let maximized = pinching ? nil : shown
                let focusedId = model.window.focusedPane(in: tab)
                // Herdr gives a zoomed tab's pane the whole tab surface: the
                // size reported is then one plate's, so the zoomed terminal
                // fills its plate. A zoom or a ratio Herdr accepted counts
                // before the catalog shows it (`LayoutChange`).
                let sizeZoom = model.sizeZoom(in: tab)
                let sizeLayout = Self.sizeLayout(sizeZoom, ratioDrag.sizeLayout(tabId: tab.id, layout))
                let creaseX = crease.map { $0 - gridFrame.minX }
                // While a gap is held (pointer or finger) the fit stays as it was decided at rest, so the gap
                // stays (by touch the plates that would fold say so); the release decides it again (`RatioDrag.fit`).
                let fit = ratioDrag.fit(tabId: tab.id, kept: model.window.paneFit(in: tab.id)) {
                    fitting(layout, size: size, focused: focusedId, crease: creaseX) { path, r in
                        ratioDrag.ratio(tabId: tab.id, path: path, catalog: r)
                    }
                }
                let sizeFit = sizeZoom == nil ? fit : .none
                let arrange = { (alone: String?) in
                    PaneGeometry.visiblePlates(layout, maximized: alone, width: size.width, height: size.height, gap: gap,
                                               folded: fit.folded, line: Double(metrics.header), stacked: fit.stacked,
                                               crease: creaseX) { path, r in
                        ratioDrag.ratio(tabId: tab.id, path: path, catalog: r)
                    }
                }
                let area = PaneGeometry.plateArea(size.width, size.height, gap: gap)
                let plates = PlatePinch.shared.keep(arrange(maximized), tab: tab.id, area: area)
                let keyboardTop = keyboardTop(height: size.height)
                // Over a docked keyboard the plates are drawn in the room above it (`keyboardPlates`; nothing is
                // resized for it): the focused one in view, every other one's header where there is room.
                let overKeyboard = TouchLayout.keyboardPlates(plates.panes, focused: focusedId, keyboardTop: keyboardTop, gap: gap,
                                                              header: Double(metrics.header))
                let drawn = { (p: PaneGeometry.Plate) in
                    overKeyboard[p.id] ?? TouchLayout.LiftedPlate(y: p.rect.y, height: p.rect.height, clipTop: 0, hidden: false)
                }
                let moved = plates.panes.contains { p in drawn(p).hidden || drawn(p).y != p.rect.y }
                // Touch: a swipe down from the focused plate's content to the keyboard takes it down.
                let focusedContent = metrics.touch ? plates.panes.first(where: { $0.id == focusedId && !$0.folded }).map { p in
                    let d = drawn(p)
                    return CGRect(x: gridFrame.minX + p.rect.x, y: gridFrame.minY + d.y + Double(metrics.header),
                                  width: p.rect.width, height: max(0, d.height - Double(metrics.header)))
                } : nil
                let badges = heldGap.map { gapBadges($0, plates: plates, layout: layout, area: size, focused: focusedId) } ?? [:]
                // While a drop lands, the plates whose snapshots slide (and the one carried) are not drawn at their
                // old places.
                let landing = landingHides()
                // Maximize, restore, fold and unfold by touch move the plates with the iPhone's spring.
                let motion = shownTab == tab.id ? PlateMotion.spring(reduceMotion: reduceMotion) : nil
                ZStack(alignment: .topLeading) {
                    // The glass of every plate in one container, behind the
                    // content: a glass container draws its glass over whatever
                    // else it holds, so the headers and terminals are a separate
                    // layer on top (never glass on glass). With a flat pane
                    // background the plates have no glass; the container stays,
                    // so a switch restyles the same plates.
                    GlassEffectContainer(spacing: Layout.macPlateGlassSpacing) {
                        ZStack(alignment: .topLeading) {
                            ForEach(plates.panes) { plate in
                                let d = drawn(plate)
                                PlateGlass(focused: focusedId == plate.id)
                                    .frame(width: max(0, plate.rect.width), height: max(0, d.height))
                                    .modifier(PinchedGlass(tabId: tab.id, paneId: plate.id))
                                    .offset(x: plate.rect.x, y: d.y)
                                    .opacity(d.hidden || landing.contains(plate.id) ? 0 : 1)
                            }
                        }
                        .frame(width: size.width, height: size.height, alignment: .topLeading)
                    }
                    .allowsHitTesting(false)
                    .accessibilityHidden(true)
                    ForEach(plates.panes) { plate in
                        let d = drawn(plate)
                        PanePlate(model: model, tab: tab, paneId: plate.id, session: session, surfaces: surfaces,
                                  maximized: shown == plate.id, width: plate.rect.width, height: d.height, drag: drag,
                                  folded: plate.folded, metrics: metrics, keyboardClip: d.clipTop, badge: badges[plate.id])
                            .opacity(drag.dragging == plate.id ? 0.55 : 1)
                            .frame(width: max(0, plate.rect.width), height: max(0, d.height))
                            .modifier(PinchedPlate(tabId: tab.id, paneId: plate.id,
                                                   frame: CGRect(x: plate.rect.x, y: d.y, width: plate.rect.width, height: d.height),
                                                   focused: focusedId == plate.id))
                            // Inside the offset: the recorded frame includes it.
                            .debugFrame("plate:\(plate.id)")
                            .offset(x: plate.rect.x, y: d.y)
                            .opacity(d.hidden || landing.contains(plate.id) ? 0 : 1)
                            .allowsHitTesting(!d.hidden && !landing.contains(plate.id))
                    }
                    // A gap on the crease is Yahui's own: drawn, never dragged; none while the keyboard or a pinch moves the plates.
                    ForEach(moved || pinching ? [] : plates.gaps.filter { !$0.fixed }, id: \.path) { g in
                        GapHandle(gap: g, enabled: model.canSetRatio, gapWidth: gap, touch: metrics.touch) { ratio, ended in
                            if ended { ratioDrag.ended(tabId: tab.id, path: g.path, ratio: ratio, catalog: catalogRatio(layout, g.path)) }
                            else { ratioDrag.preview(tabId: tab.id, path: g.path, ratio: ratio) }
                        } held: { ratio in
                            if heldGap != g.path { heldGap = g.path }
                            ratioDrag.preview(tabId: tab.id, path: g.path, ratio: ratio)
                        } released: { ratio in
                            // The panes it takes under the threshold fold by the fit, at the new ratio.
                            heldGap = nil
                            ratioDrag.ended(tabId: tab.id, path: g.path, ratio: ratio, catalog: catalogRatio(layout, g.path))
                        } flicked: { side in
                            heldGap = nil
                            ratioDrag.cancel()
                            flickFold(g.path + [side], layout: layout, folded: fit.folded, focused: focusedId)
                        } halved: {
                            // A double tap: half and half, the plates moving there with the spring.
                            heldGap = nil
                            PlateMotion.holdLayout(reduceMotion: reduceMotion)
                            withAnimation(PlateMotion.spring(reduceMotion: reduceMotion)) {
                                ratioDrag.ended(tabId: tab.id, path: g.path, ratio: 0.5, catalog: catalogRatio(layout, g.path))
                            }
                        } abandoned: {
                            heldGap = nil
                            ratioDrag.abandon(tabId: tab.id, path: g.path)
                        }
                    }
                    // The drop preview of a header drag: a translucent target; refused, its reason as
                    // a disabled control's tip (`hoverTip`) under the tab or ＋, at the plate's middle.
                    if let p = drag.preview {
                        if let reason = p.outcome.reason {
                            Color.clear
                                .frame(width: p.rect.width, height: p.rect.height)
                                .anchorPreference(key: HoverTipKey.self, value: .bounds) { [HoverTipItem(text: reason, anchor: $0)] }
                                .position(x: p.rect.midX, y: p.rect.midY)
                                .allowsHitTesting(false)
                        } else {
                            RoundedRectangle(cornerRadius: DesignTokens.Radius.plate)
                                .fill(theme.color(.nativeAccent).opacity(0.18))
                                .overlay(RoundedRectangle(cornerRadius: DesignTokens.Radius.plate)
                                    .strokeBorder(theme.color(.nativeAccent), lineWidth: 2))
                                .frame(width: p.rect.width, height: p.rect.height)
                                // Inside the offset: the frame recorded is the one drawn (outside it, the layout's, at the origin).
                                .debugFrame("drop-preview")
                                .offset(x: p.rect.minX, y: p.rect.minY)
                                .allowsHitTesting(false)
                        }
                    }
                    // Touch: a carried pane's hole and the result under the finger; the split preview.
                    if metrics.touch {
                        PlateDropLayer(model: model, tab: tab, layout: layout, plates: plates.panes, maximized: maximized != nil,
                                       size: size, gap: gap, header: Double(metrics.header), cell: surfaces.runtime.cellSize)
                    }
                }
                .animation(motion, value: Arrangement(maximized: shown, folded: fit.folded, stacked: fit.stacked))
                // The spring holds the layout until the plates are at rest; so does a pane dragged or carried
                // (a tab it springs open, a drop landing).
                .onChange(of: Arrangement(maximized: shown, folded: fit.folded, stacked: fit.stacked)) { _, _ in
                    if motion != nil { PlateMotion.holdLayout(reduceMotion: reduceMotion) }
                }
                .modifier(PaneDragHold(drag: drag))
                .frame(width: size.width, height: size.height, alignment: .topLeading)
                .modifier(TouchPlateDrops(model: model, tab: tab, plates: plates.panes, gap: gap, header: Double(metrics.header),
                                          cell: surfaces.runtime.cellSize, touch: metrics.touch))
                // iPad: two fingers on a plate pinch it to maximize or restore it (`PlatePinch`).
                .platePinchGrid(PlatePinch.Grid(model: model, tab: tab, plates: plates.panes, lifted: overKeyboard,
                                                layout: shown == nil ? plates.panes : arrange(nil).panes, area: area,
                                                keyboardTop: keyboardTop, gap: gap, header: Double(metrics.header)))
                .coordinateSpace(name: PaneGrid.space)
                .swipeDownTakesKeyboard(content: focusedContent)
                .onGeometryChange(for: CGRect.self) { $0.frame(in: .global) } action: { f in
                    drag.gridFrame = f
                    if f != gridFrame { gridFrame = f }
                }
                .onChange(of: plates.panes, initial: true) { _, p in
                    drag.show(tab, plates: Dictionary(p.map { ($0.id, CGRect($0.rect)) }, uniquingKeysWith: { a, _ in a }), model: model)
                }
                // The next fit starts from this one (hysteresis); the shell sizes a session it shows by it.
                .onChange(of: fit, initial: true) { _, f in model.window.setPaneFit(f, in: tab.id) }
                .onChange(of: tab.id, initial: true) { _, t in shownTab = t }
                // A new grid size reports once it has stayed (the frames of a motion that sends no end).
                .onChange(of: size) { _, _ in LayoutRest.shared.areaChanged() }
                .onChange(of: SizeKey(layout: sizeLayout, size: size, fit: sizeFit, header: metrics.header, crease: creaseX),
                          initial: true) { _, key in
                    onArea?(key.size); report(key)
                }
                .onChange(of: session?.phase) { _, _ in
                    report(SizeKey(layout: sizeLayout, size: size, fit: sizeFit, header: metrics.header, crease: creaseX))
                }
                // The tab's session may be created after the grid got its size.
                .onChange(of: session.map { ObjectIdentifier($0) }) { _, _ in
                    report(SizeKey(layout: sizeLayout, size: size, fit: sizeFit, header: metrics.header, crease: creaseX))
                }
            } else {
                ContentUnavailableView(L10n.t("empty.detail.emptyTab"), systemImage: "rectangle.dashed",
                                       description: Text(L10n.t("empty.detail.emptyTabMessage")))
                    .frame(width: size.width, height: size.height)
            }
        }
        // The software keyboard changes no plate area: the plates it covers are fitted above it (`keyboardTop`).
        .modifier(IgnoresKeyboard())
        // A header drag under way ends with the grid, nothing sent.
        .onDisappear { drag.cancel() }
    }

    /// The docked keyboard's top edge in the grid's space, while it covers part of the grid.
    private func keyboardTop(height: Double) -> Double? {
        #if os(iOS)
        guard let k = SoftwareKeyboard.shared.docked, k.minY < gridFrame.maxY, k.maxX > gridFrame.minX, k.minX < gridFrame.maxX
        else { return nil }
        return min(height, Double(k.minY - gridFrame.minY))
        #else
        return nil
        #endif
    }

    /// Folding happens below this size in cells (Pane folding): low on the Mac,
    /// where the user arranges panes in Herdr.
    static var foldThreshold: TouchLayout.FoldThreshold { Platform.isMac ? .mac : .touch }

    /// The tab's fit in a grid of `size` (`PaneFit`), from its last one. A
    /// transient size (a window or column animating in) keeps the last.
    private func fitting(_ layout: LayoutTree, size: CGSize, focused: String?, crease: Double?,
                     ratio: ([SplitStep], Double) -> Double) -> PaneFit {
        let previous = model.window.paneFit(in: tab.id)
        if size.width <= 200 || size.height <= 120, let previous { return previous }
        let cell = surfaces.runtime.cellSize
        return PaneFit.fit(layout, width: size.width, height: size.height, gap: Double(Layout.macSidebarInset),
                           line: Double(PlateMetrics.current.header), inset: Self.contentInset, side: Self.terminalInset,
                           cellWidth: cell.width, cellHeight: cell.height, threshold: Self.foldThreshold, focused: focused,
                           recent: model.window.recentPanes(in: tab.id), pinned: model.window.pinnedFolds(in: tab),
                           previous: previous, crease: crease, ratio: ratio)
    }

    /// While a gap is held: the size each terminal of its split would get from
    /// Herdr at the ratio shown, and the panes the fit would fold if let go.
    private func gapBadges(_ path: [SplitStep], plates: (panes: [PaneGeometry.Plate], gaps: [PaneGeometry.Gap]),
                           layout: LayoutTree, area: CGSize, focused: String?) -> [String: PlateBadge] {
        guard let g = plates.gaps.first(where: { $0.path == path }) else { return [:] }
        let cell = surfaces.runtime.cellSize
        let header = Double(PlateMetrics.current.header)
        let creaseX = crease.map { $0 - gridFrame.minX }
        let after = fitting(layout, size: area, focused: focused, crease: creaseX) { p, r in
            p == path ? g.ratio : ratioDrag.ratio(tabId: tab.id, path: p, catalog: r)
        }
        let tree = layout.setting(ratio: g.ratio, at: path)
        let tabCells = PaneGeometry.viewSize(tree, areaWidth: area.width, areaHeight: area.height, gap: Double(Layout.macSidebarInset),
                                             header: header, inset: Self.contentInset, side: Self.terminalInset,
                                             cellWidth: cell.width, cellHeight: cell.height,
                                             folded: after.folded, stacked: after.stacked, crease: creaseX)
        let sizes = PaneGeometry.cellSizes(tree, cols: tabCells.cols, rows: tabCells.rows)
        var out: [String: PlateBadge] = [:]
        for p in plates.panes where !p.folded && TouchLayout.contains(g.frame, p.rect) {
            if after.folded.contains(p.id) { out[p.id] = .folds } else if let s = sizes[p.id] { out[p.id] = .cells(s.cols, s.rows) }
        }
        return out
    }

    /// A gap flicked toward `side` (the path of that side): its panes fold by
    /// hand, in Yahui only; the focus moves out of them first (the focused pane
    /// never folds).
    private func flickFold(_ side: [SplitStep], layout: LayoutTree, folded: Set<String>, focused: String?) {
        guard let ids = layout.node(at: side)?.paneIds, let last = side.last,
              let other = layout.node(at: Array(side.dropLast()) + [last == .first ? .second : .first])?.paneIds else { return }
        if let focused, ids.contains(focused), let next = other.first(where: { !folded.contains($0) }) ?? other.first {
            model.window.focusPane(next, in: tab.id)
        }
        PlateMotion.tick()
        model.window.fold(ids, in: tab)
    }

    static let space = "yahui-pane-grid"

    struct SizeKey: Equatable {
        var layout: LayoutTree
        var size: CGSize
        var fit: PaneFit = .none
        var header: CGFloat = DesignTokens.Layout.macPlateHeaderHeight
        /// A foldable screen's crease in the grid's space (the root columns are drawn on it).
        var crease: Double?
    }

    /// What the plates' spring follows: a pane maximized or restored, folded or unfolded, a split stacked.
    struct Arrangement: Equatable {
        var maximized: String?
        var folded: Set<String>
        var stacked: Set<[SplitStep]>
    }

    /// The whole tab area in cells: the largest size whose layout fits every plate.
    private func report(_ key: SizeKey) {
        guard let session else { return }
        Self.size(session, layout: key.layout, area: key.size, cell: surfaces.runtime.cellSize, fit: key.fit, crease: key.crease)
    }

    /// The ratio Herdr has for the split at `path`.
    private func catalogRatio(_ layout: LayoutTree, _ path: [SplitStep]) -> Double? {
        if case .split(_, let ratio, _, _)? = layout.node(at: path) { return ratio }
        return nil
    }

    /// The plates not drawn while a drop on this tab lands (`TouchLift.Landing.hides`): their snapshots slide over
    /// the grid until they are in their places and start to fade (`settled`), whenever the new layout comes.
    private func landingHides() -> Set<String> {
        #if os(iOS)
        guard let l = TouchLift.shared.landing, l.tabId == tab.id, !l.settled else { return [] }
        return l.hides
        #else
        return []
        #endif
    }

    /// The layout the tab's size is computed for: Herdr gives a zoomed tab's
    /// pane (`AppModel.sizeZoom`) the whole tab surface.
    static func sizeLayout(_ zoom: String?, _ layout: LayoutTree) -> LayoutTree { zoom.map { .pane($0) } ?? layout }

    /// Opens an idle session at the tab's size in cells (`PaneGeometry.viewSize`:
    /// the largest size at which every shown terminal fits the plate `fit` and
    /// the `crease` draw it in; folded panes keep theirs), or sends an open one
    /// that size.
    static func size(_ session: TabTerminalSession, layout: LayoutTree, area: CGSize, cell: CGSize, fit: PaneFit = .none,
                     crease: Double? = nil) {
        // Transient layouts (a window or column animating in) are not a size to send.
        guard area.width > 200, area.height > 120 else { return }
        let s = PaneGeometry.viewSize(layout, areaWidth: area.width, areaHeight: area.height,
                                      gap: Double(Layout.macSidebarInset), header: Double(PlateMetrics.current.header),
                                      inset: Self.contentInset, side: Self.terminalInset, cellWidth: cell.width, cellHeight: cell.height,
                                      folded: fit.folded, stacked: fit.stacked, crease: crease)
        switch session.phase {
        case .idle: session.open(cols: s.cols, rows: s.rows)
        case .open, .opening: session.resize(cols: s.cols, rows: s.rows)
        case .ended: break
        }
    }

    /// Holds the layout for the plates' spring of a change the model makes, before the grid draws it
    /// (`ZoomChanges.platesMove`; nothing on the Mac or with Reduce Motion).
    public static func holdForChange() {
        #if os(iOS)
        PlateMotion.holdLayout(reduceMotion: UIAccessibility.isReduceMotionEnabled)
        #endif
    }

    /// The same for the session of `tab` shown in a grid of `area` points
    /// with the tab's last fit (the shell: when it shows a session, see
    /// `Shell.syncDisplay`; when Herdr accepted a change of the tab's
    /// layout, see `Shell.sizeShown`).
    public static func size(_ session: TabTerminalSession, tab: TabInfo, model: AppModel, ratioDrag: RatioDrag,
                            area: CGSize, cell: CGSize) {
        guard session.tabId == tab.id, let layout = tab.layout else { return }
        let zoom = model.sizeZoom(in: tab)
        size(session, layout: sizeLayout(zoom, ratioDrag.sizeLayout(tabId: tab.id, layout)), area: area, cell: cell,
             fit: zoom == nil ? model.window.paneFit(in: tab.id) ?? .none : .none)
    }
}

/// How the plates' arrangement changes by touch: maximize and restore, fold
/// and unfold, a flick, a gap set to half and half move the plates with the
/// iPhone's spring and end with a selection tick. With Reduce Motion they move
/// at once; the Mac keeps its own (no spring, no haptics).
enum PlateMotion {
    @MainActor private static let plates = Spring(duration: 0.35, bounce: 0.15)

    @MainActor static func spring(reduceMotion: Bool) -> Animation? {
        Platform.isMac || reduceMotion ? nil : .spring(plates)
    }

    /// Holds the layout while the spring moves the plates (`LayoutRest`): their terminals' size is
    /// reported once they are at rest.
    @MainActor static func holdLayout(reduceMotion: Bool) {
        if !(Platform.isMac || reduceMotion) { LayoutRest.shared.hold(.plates, settling: plates) }
    }

    /// The selection tick of a change made by touch (iPad, iPhone).
    @MainActor static func tick() {
        #if os(iOS)
        UISelectionFeedbackGenerator().selectionChanged()
        #endif
    }
}

/// What a plate shows over its content while a gap is held (touch).
enum PlateBadge: Equatable {
    /// The columns × rows the terminal would get.
    case cells(Int, Int)
    /// The pane would fold if the gap were let go here.
    case folds
}

/// Holds the layout while a pane is dragged or carried and while a drop lands: a tab it springs open
/// and the layout it lands in report their size at rest. Its own view: the carry changes on every move.
private struct PaneDragHold: ViewModifier {
    let drag: PaneDragHandler

    func body(content: Content) -> some View {
        content.holdsLayout(drag.dragging != nil || touchCarries)
    }

    private var touchCarries: Bool {
        #if os(iOS)
        TouchLift.shared.carried != nil || TouchLift.shared.landing != nil
        #else
        false
        #endif
    }
}

/// iPad: the grid keeps its size under the software keyboard (it fits the plates itself).
private struct IgnoresKeyboard: ViewModifier {
    func body(content: Content) -> some View {
        #if os(iOS)
        content.ignoresSafeArea(.keyboard)
        #else
        content
        #endif
    }
}

/// The divider between two plates.
///
/// Pointer: a 16 pt hit area with the resize cursor; dragging previews the
/// ratio and the release submits `layout.set_ratio`; a double click
/// sets half and half. A drag holds the layout (`LayoutRest`) until it ends,
/// however it ends.
///
/// Touch: a grabber in the gap's middle; the gap is grabbed 44 pt wide along
/// the grabber band and 24 pt wide elsewhere. While held the gap is tinted
/// and the ratio follows the finger, caught by 1/3, 1/2 and 2/3 (a haptic
/// tick); `released` sends it once. A flick (`TouchLayout.flick`) folds the
/// side it points to instead; a double tap sets half and half (`halved`). Both
/// end with a selection tick.
private struct GapHandle: View {
    let gap: PaneGeometry.Gap
    let enabled: Bool
    let gapWidth: Double
    let touch: Bool
    let changed: (Double, Bool) -> Void
    let held: (Double) -> Void
    let released: (Double) -> Void
    let flicked: (SplitStep) -> Void
    let halved: () -> Void
    /// The gap went away while held (its drag never ends).
    let abandoned: () -> Void
    @State private var hovering = false
    @State private var dragging: DividerDrag?
    @State private var snap: TouchLayout.GapSnap?
    @State private var shown: Double?
    /// A finger or the pointer is on the gap (reset when the gesture ends or is cancelled).
    @GestureState private var pressing = false
    @Environment(\.theme) private var theme

    private typealias Layout = DesignTokens.Layout

    var body: some View {
        let _ = PerfProbe.count("GapHandle")
        Group { if touch { touchHandle } else { pointerHandle } }
            .holdsLayout(pressing && enabled)
            .onDisappear { if dragging != nil { abandoned() } }
    }

    private var pointerHandle: some View {
        let r = gap.rect
        // A slightly wider hit area than the 8pt gap, centred on it.
        let grow = (Double(Layout.macGapHit) - gapWidth) / 2
        let hit = gap.axis == .horizontal
            ? CGRect(x: r.x - grow, y: r.y, width: r.width + 2 * grow, height: r.height)
            : CGRect(x: r.x, y: r.y - grow, width: r.width, height: r.height + 2 * grow)
        return Color.clear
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
                .updating($pressing) { _, p, _ in p = true }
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

    private var touchHandle: some View {
        let r = gap.rect
        let horizontal = gap.axis == .horizontal
        let hits = TouchLayout.gapHitRects(r, axis: gap.axis, band: Double(Layout.touchGapHit),
                                           bandLength: Double(Layout.touchGrabberBand), edge: Double(Layout.touchGapHitEdge))
        let box = hits.dropFirst().reduce(CGRect(hits[0])) { $0.union(CGRect($1)) }
        let shape = Path { p in for h in hits { p.addRect(CGRect(h).offsetBy(dx: -box.minX, dy: -box.minY)) } }
        let thickness = Double(Layout.touchGrabberThickness), length = Double(Layout.touchGrabberLength)
        return ZStack(alignment: .topLeading) {
            // The held gap is tinted.
            if dragging != nil {
                Rectangle().fill(theme.color(.link))
                    .frame(width: r.width, height: r.height)
                    .offset(x: r.x, y: r.y)
            }
            // The grabber, so the gap shows it can be dragged without a cursor.
            Capsule().fill(theme.color(.nativeText).opacity(DesignTokens.Opacity.grabber))
                .frame(width: horizontal ? thickness : length, height: horizontal ? length : thickness)
                .offset(x: r.x + r.width / 2 - (horizontal ? thickness : length) / 2,
                        y: r.y + r.height / 2 - (horizontal ? length : thickness) / 2)
            Color.clear
                .frame(width: box.width, height: box.height)
                .contentShape(shape)
                .debugFrame("gap:\(gap.path.map(\.rawValue).joined(separator: "/"))")
                .offset(x: box.minX, y: box.minY)
                // Double tap: back to half and half.
                .onTapGesture(count: 2) {
                    guard enabled else { return }
                    PlateMotion.tick()
                    halved()
                }
                .gesture(DragGesture(minimumDistance: 1, coordinateSpace: .global)
                    .updating($pressing) { _, p, _ in p = true }
                    .onChanged { v in
                        guard enabled else { return }
                        var d = dragging ?? gap.drag(from: horizontal ? v.startLocation.x : v.startLocation.y, gap: gapWidth)
                        var s = snap ?? TouchLayout.GapSnap(catchDistance: Double(Layout.touchSnapCatch))
                        let raw = d.move(to: horizontal ? v.location.x : v.location.y)
                        let caughtBefore = s.caught
                        let extent = (horizontal ? gap.frame.width : gap.frame.height) - gapWidth
                        let ratio = s.apply(raw, extent: extent, time: v.time.timeIntervalSinceReferenceDate)
                        if s.caught != nil, s.caught != caughtBefore { Platform.tick() }
                        dragging = d; snap = s; shown = ratio
                        held(ratio)
                    }
                    .onEnded { v in
                        guard enabled, dragging != nil else { return }
                        let ratio = shown ?? gap.ratio
                        dragging = nil; snap = nil; shown = nil
                        let along = horizontal ? v.translation.width : v.translation.height
                        let speed = horizontal ? v.velocity.width : v.velocity.height
                        if let side = TouchLayout.flick(translation: along, velocity: speed) { flicked(side) } else { released(ratio) }
                    })
                .accessibilityLabel(L10n.t(horizontal ? "plate.resizeColumns" : "plate.resizeRows"))
        }
    }
}

extension CGRect {
    init(_ r: PaneGeometry.Rect) { self.init(x: r.x, y: r.y, width: r.width, height: r.height) }
}

/// One pane: a Liquid Glass plate (`RoundedRectangle(16)`, 9% hairline)
/// with its header and the content drawn transparently over the glass; a
/// folded pane is its header line alone (a tap opens it).
struct PanePlate: View {
    let model: AppModel
    let tab: TabInfo
    let paneId: String
    let session: TabTerminalSession?
    let surfaces: SurfaceRegistry
    let maximized: Bool
    var width: Double = .infinity
    /// The plate's drawn height (over a docked keyboard, `TouchLayout.keyboardPlates`): its content is laid
    /// out in what is left under the header (`PlateRoom`).
    var height: Double = .infinity
    let drag: PaneDragHandler
    var folded = false
    var metrics: PlateMetrics = .pointer
    /// Over a docked keyboard: the points of a terminal clipped off its top, the newest
    /// lines in view, its size unchanged (`TouchLayout.keyboardPlates`; its host clips, so
    /// the part above takes no touches). A chat or a placeholder is laid out in what is
    /// left instead.
    var keyboardClip: Double = 0
    var badge: PlateBadge?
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
                        focused: focused, hovered: hovered, width: width, folded: folded, metrics: metrics, drag: drag,
                        tapped: { tapped() })
                // Over its content: a focused plate's content taller than its room reaches up under the header.
                .zIndex(1)
            if !folded {
                contentView
                    // A terminal's text starts on the header icon's leading line (`terminalInset`).
                    .padding(.horizontal, isTerminal ? PaneGrid.terminalInset : PaneGrid.contentInset)
                    .padding(.bottom, PaneGrid.contentInset)
                    .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
                    .modifier(PlateRoom(room: contentRoom, focused: focused))
                    .opacity(badge == .folds ? DesignTokens.Opacity.foldPreview : 1)
                    .overlay { if let badge { BadgeView(badge: badge, terminal: isTerminal) } }
                    .overlay { if let linkHover { LinkPill(hover: linkHover, model: model, machineId: machineId, maxWidth: width * 0.6) } }
                    .contentShape(Rectangle())
                    .simultaneousGesture(TapGesture().onEnded { tapped() })
            }
        }
        .clipShape(shape)
        .contentShape(shape)
        .onHover { h in
            hovered = h
            if h { DebugFrames.shared.event("hover plate \(paneId)") }
        }
    }

    /// A tap on the plate: on its content, or on its header but for the touch ••• (which opens the pane's menu
    /// and leaves the focus where it is: `PlateHeader`).
    private func tapped() {
        // A folded plate opens: a selection tick, as for every fold by touch.
        if folded { PlateMotion.tick() }
        focus()
    }

    private var isTerminal: Bool {
        switch content {
        case .terminal, .newTerminal: true
        default: false
        }
    }

    /// The link under the pointer in the plate's terminal (its pill), while the plate shows one.
    private var linkHover: TerminalLinkHover? {
        if case .terminal(let tid) = content { surfaces.surface(tid)?.linkHover } else { nil }
    }

    /// The room under the header for the content, its bottom inset included. Nil on the Mac: no keyboard
    /// covers its plates, which keep their layout.
    private var contentRoom: Double? {
        Platform.isMac || !height.isFinite ? nil : max(0, height - Double(metrics.header))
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

    #if os(iOS)
    /// Asked when a touch lands in the terminal: the first tap in an unfocused
    /// plate only focuses it (no keyboard, nothing reaches the program); with
    /// the keyboard up, or a pointer, it raises the keyboard at once.
    private var tapFocusesOnly: @MainActor () -> Bool {
        { [stillWants] in
            guard !PointerInput.shared.attached else { return false }
            return !TouchLayout.tapRaisesKeyboard(plateFocused: stillWants(), keyboardUp: SoftwareKeyboard.shared.up)
        }
    }
    #endif

    #if os(macOS)
    /// The pane's context menu for a right-click in its content (built when it opens).
    private var paneMenuItems: @MainActor () -> [NSMenuItem] {
        { [model, machineId, paneId] in PaneContextMenu.items(model: model, machineId: machineId, paneId: paneId) }
    }
    /// A terminal's: with the link under the right-click, if any.
    private var paneMenu: @MainActor (PaneMenuLink?) -> NSMenu? {
        { [model, machineId, paneId] link in PaneContextMenu.menu(model: model, machineId: machineId, paneId: paneId, link: link) }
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
            return .placeholder(symbol: "network.slash", title: L10n.t("plate.unreachable", model.machineName(m.id)),
                                message: L10n.t("plate.unreachableMessage"), progress: false, retry: false)
        }
        if let m = model.selectedMachine, m.readOnly {
            return .placeholder(symbol: "eye", title: L10n.t("plate.readOnly"), message: L10n.t("plate.readOnlyMessage", model.machineName(m.id)),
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
            chat.chatZoom(model.preferences.chatZoomPercent)
                .debugFrame("chat:\(paneId)")
                .accessibilityLabel(L10n.t("plate.chat"))
        case .terminal(let tid):
            // The focused pane's terminal takes the keyboard only while the panes
            // have the focus: a click on a sidebar row keeps it there (Return renames
            // the row, ⌘T reaches the menu), and a later click in the terminal moves it.
            #if os(iOS)
            TerminalPaneContent(surface: surfaces.surface(tid), focused: focused && model.focusArea == .panes,
                                stillWants: stillWants, contextMenu: paneMenu, tapFocusesOnly: tapFocusesOnly, onFocusTap: { focus() },
                                clipTop: keyboardClip, linkOwner: TerminalLinkOwner(model: model, machineId: machineId))
                .debugFrame("terminal:\(paneId)")
            #else
            TerminalPaneContent(surface: surfaces.surface(tid), focused: focused && model.focusArea == .panes,
                                stillWants: stillWants, contextMenu: paneMenu)
                .debugFrame("terminal:\(paneId)")
            #endif
        case .newTerminal:
            // The terminal draws on the plate's glass (no background of its own).
            Color.clear.frame(maxWidth: .infinity, maxHeight: .infinity)
                .debugFrame("new-terminal:\(paneId)")
        case let .placeholder(symbol, title, message, progress, retry):
            #if os(iOS)
            // The iPhone terminal pane's placeholders (`TerminalPaneParts`).
            if progress {
                TerminalProgress(title)
            } else if retry {
                TerminalEnded(message: message) { session?.retry() }
            } else {
                TerminalPlaceholder(symbol: symbol, title: title, message: message)
            }
            #else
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
            #endif
        }
    }
}

/// A plate's content in the room under its header (`TouchLayout.ContentRoom`), whatever the content is: laid
/// out there and clipped to it. Content that does not fit is not drawn, takes no touches and is left out of
/// accessibility, but stays in place with its state (a draft, a reading position) until it fits again; the
/// focused plate's content shows its bottom part. Nil room: as the plate makes it (the Mac).
private struct PlateRoom: ViewModifier {
    let room: Double?
    let focused: Bool
    @State private var fit = TouchLayout.ContentRoom()

    func body(content: Content) -> some View {
        if let room {
            let shown = fit.shown(in: room, focused: focused)
            content
                // Laid out in `room`, the content comes out taller only when it does not fit there.
                .onGeometryChange(for: Double.self) { Double($0.size.height) } action: { h in
                    var f = fit
                    f.measured(h, in: room)
                    if f != fit { fit = f }
                }
                .frame(height: room, alignment: focused ? .bottom : .top)
                .clipped()
                .opacity(shown ? 1 : 0)
                .allowsHitTesting(shown)
                .accessibilityHidden(!shown)
        } else {
            content.clipped()
        }
    }
}

/// What a held gap would do to a plate: a terminal's columns × rows, or Folds.
private struct BadgeView: View {
    let badge: PlateBadge
    let terminal: Bool

    var body: some View {
        let text: String? = switch badge {
        case .folds: L10n.t("plate.folds")
        // Chat plates reflow live: no size.
        case let .cells(c, r): terminal ? L10n.t("plate.cells", c, r) : nil
        }
        if let text {
            Text(text)
                .font(.yahui(.macCaption).monospacedDigit())
                .plateCapsule()
        }
    }
}

/// One plate's ground (`plateSurface`): on the Mac `.plate` or `.plateFocused`
/// (glass, or the canvas with a flat pane background); on a touch screen
/// opaque. A deeper shadow when focused, outlined by a 1pt hairline (the old
/// WorkspacePlate).
struct PlateGlass: View {
    let focused: Bool
    @Environment(\.theme) private var theme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        let _ = PerfProbe.count("PlateGlass")
        let shape = RoundedRectangle(cornerRadius: DesignTokens.Radius.plate, style: .circular)
        Color.clear.animation(reduceMotion ? nil : .timingCurve(DesignTokens.Easing.easeStandard, duration: DesignTokens.Motion.durFast)) { content in
            content
                .plateSurface(focused: focused, in: shape)
                .overlay(shape.strokeBorder(theme.color(.nativeSeparator), lineWidth: DesignTokens.Layout.macSeparator))
                .yahuiShadow(focused ? .plateFocused : .plate)
        }
    }
}

