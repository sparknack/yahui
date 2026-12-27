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
    /// the frames the app itself reads (`tab:` and `new-tab`, dropping a pane on a tab or ＋;
    /// `plate:`, dropping an unplaced terminal beside a plate). Set before the window's views are made.
    public nonisolated(unsafe) static var recordsAll = false
    static func records(_ id: String, all: Bool = recordsAll) -> Bool {
        all || id.hasPrefix("tab:") || id.hasPrefix("plate:") || id == "new-tab"
    }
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
/// line shows its header alone); a chat drawn by ZeroKit that reaches the
/// keyboard keeps its height, the keyboard over its bottom and its box on the
/// keyboard's edge; the grid keeps its size, no terminal is resized and
/// nothing folds for it.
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
            if let layout = drawnLayout {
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
                let creaseX = crease.map { $0.from(x: gridFrame.minX, y: gridFrame.minY) }
                // While a gap is held (pointer or finger) the fit stays as it was decided at rest, so the gap
                // stays (by touch the plates that would fold say so); the release decides it again (`RatioDrag.fit`).
                let fit = ratioDrag.fit(tabId: tab.id) {
                    fitting(layout, size: size, focused: focusedId, crease: creaseX) { path, r in
                        ratioDrag.ratio(tabId: tab.id, path: path, catalog: r)
                    }
                }
                let sizeFit = sizeZoom == nil ? fit : .none
                // A maximize or restore is a size change too: the pane shown alone gets its plate's size.
                let sizeKey = SizeKey(layout: sizeLayout, size: size, fit: sizeFit, header: metrics.header, crease: creaseX,
                                      terminals: Self.paneTerminals(sizeLayout, model.displayedCatalog), maximized: shown)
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
                // resized for it): the focused one in view, every other one's header where there is room. A chat
                // drawn on a canvas keeps its height there, the keyboard over its bottom.
                let overlaid = overlaidPlates(plates.panes)
                let overKeyboard = TouchLayout.keyboardPlates(plates.panes, focused: focusedId, keyboardTop: keyboardTop, gap: gap,
                                                              header: Double(metrics.header), overlaid: overlaid)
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
                // Maximize, restore, fold and unfold by touch move the plates with the iPhone's spring; on the Mac a
                // maximize and a restore move them with the same spring.
                let motion = shownTab == tab.id ? PlateMotion.arrangement(reduceMotion: reduceMotion) : nil
                let arrangement = PlateMotion.follows(Arrangement(maximized: shown, folded: fit.folded, stacked: fit.stacked))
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
                                PlateGlass(focused: focusedId == plate.id, underCanvas: drawsCanvas(plate.id))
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
                        PinchedPlate(tabId: tab.id, paneId: plate.id,
                                     frame: CGRect(x: plate.rect.x, y: d.y, width: plate.rect.width, height: d.height),
                                     focused: focusedId == plate.id, live: laysOutLive(plate.id)) { laid in
                            PanePlate(model: model, tab: tab, paneId: plate.id, session: session, surfaces: surfaces,
                                      maximized: shown == plate.id, width: laid.width, height: laid.height, drag: drag,
                                      folded: plate.folded, metrics: metrics, keyboardClip: d.clipTop, keyboardUnder: d.under,
                                      badge: badges[plate.id])
                                .opacity(drag.dragging == plate.id ? 0.55 : 1)
                        }
                            .opacity(d.hidden || landing.contains(plate.id) ? 0 : 1)
                            .allowsHitTesting(!d.hidden && !landing.contains(plate.id))
                            // A canvas under it draws nothing while the plate is not drawn.
                            .environment(\.canvasDrawn, !d.hidden && !landing.contains(plate.id))
                    }
                    // A gap on a screen's fold is Yahui's own: drawn, never dragged; none while the keyboard or a pinch moves the plates.
                    ForEach(moved || pinching ? [] : plates.gaps.filter { !$0.fixed }, id: \.path) { g in
                        // A gap of a line of three or more moves only the two parts beside it.
                        let line = lineGap(layout, g.path)
                        // Read when a drag or a double-click starts: inside the ratios the runtime keeps, so a
                        // release is not moved by it afterwards, and short of the ratio at which the fit would
                        // draw a split stacked that is side by side now.
                        let limits = {
                            g.limits(in: plates.gaps, line: line != nil, gapWidth: Double(Layout.macSidebarInset),
                                     kept: model.displayedCatalog?.runtime(tab.runtimeId)?.ratioRange) { r in
                                let probe = fitting(layout, size: size, focused: focusedId, crease: creaseX) { path, c in
                                    if path == g.path { return r }
                                    if let line, path == g.path + [.second] { return line.next(at: r) }
                                    return ratioDrag.ratio(tabId: tab.id, path: path, catalog: c)
                                }
                                return !probe.stacked.isSubset(of: fit.stacked)
                            }
                        }
                        // The panes it takes under the threshold fold by the fit, at the new ratio: on the side that
                        // shrinks, the focused pane too (the focus goes to the side that grows).
                        let release = { (ratio: Double) in
                            let next = releaseFocus(layout, path: g.path, ratio: ratio, line: line, size: size, focused: focusedId,
                                                    crease: creaseX, before: fit)
                            if let next, next != focusedId { model.window.focusPane(next, in: tab.id) }
                            ratioDrag.ended(tabId: tab.id, path: g.path, ratio: ratio, catalog: catalogRatio(layout, g.path), line: line)
                        }
                        GapHandle(gap: g, enabled: model.canSetRatio, gapWidth: gap, touch: metrics.touch,
                                  limits: limits) { ratio, ended in
                            if ended { release(ratio) }
                            else { ratioDrag.preview(tabId: tab.id, path: g.path, ratio: ratio, line: line) }
                        } held: { ratio in
                            if heldGap != g.path { heldGap = g.path }
                            ratioDrag.preview(tabId: tab.id, path: g.path, ratio: ratio, line: line)
                        } released: { ratio in
                            heldGap = nil
                            release(ratio)
                        } flicked: { side in
                            heldGap = nil
                            ratioDrag.cancel()
                            flickFold(g.path + [side], layout: layout, folded: fit.folded, focused: focusedId)
                        } halved: {
                            // A double tap: half and half, the plates moving there with the spring.
                            heldGap = nil
                            PlateMotion.holdLayout(reduceMotion: reduceMotion)
                            withAnimation(PlateMotion.spring(reduceMotion: reduceMotion)) { release(limits().half) }
                        } abandoned: {
                            heldGap = nil
                            ratioDrag.abandon(tabId: tab.id, path: g.path)
                        }
                    }
                    // A left/right split drawn stacked: a double-click (a double tap) on the gap between its parts
                    // gives them the same width side by side, so a part too narrow to be drawn beside the other
                    // comes back; it is not dragged.
                    ForEach(moved || pinching ? [] : plates.gaps.filter { $0.fixed && fit.stacked.contains($0.path) }, id: \.path) { g in
                        let line = lineGap(layout, g.path)
                        DoubleClickGap(gap: g, frameName: "stacked-gap", label: "plate.resizeColumns", enabled: model.canSetRatio,
                                       gapWidth: gap, touch: metrics.touch) {
                            guard let r = catalogRatio(layout, g.path) else { return }
                            let half = g.sideBySideHalf(ratio: ratioDrag.ratio(tabId: tab.id, path: g.path, catalog: r), line: line,
                                                        gapWidth: Double(Layout.macSidebarInset),
                                                        kept: model.displayedCatalog?.runtime(tab.runtimeId)?.ratioRange)
                            PlateMotion.holdLayout(reduceMotion: reduceMotion)
                            withAnimation(PlateMotion.spring(reduceMotion: reduceMotion)) {
                                ratioDrag.ended(tabId: tab.id, path: g.path, ratio: half, catalog: r, line: line)
                            }
                        }
                    }
                    // A side folded by the fit (its share under the threshold): a double-click (a double tap) on the gap
                    // between its header and the other side gives the two parts beside the gap half each, as a
                    // double-click on a gap does; a side folded by hand stays as it is.
                    ForEach(moved || pinching ? [] : PaneGeometry.foldedGaps(layout, plates: plates.panes, folded: fit.folded,
                                                                             pinned: model.window.pinnedFolds(in: tab)), id: \.path) { g in
                        let line = lineGap(layout, g.path)
                        DoubleClickGap(gap: g, frameName: "folded-gap", label: g.axis == .horizontal ? "plate.resizeColumns" : "plate.resizeRows",
                                       enabled: model.canSetRatio, gapWidth: gap, touch: metrics.touch) {
                            guard let r = catalogRatio(layout, g.path) else { return }
                            // The split as drawn with nothing folded: its gap's half, or for a split drawn stacked the
                            // stacked gap's.
                            let open = PaneGeometry.layout(layout, width: size.width, height: size.height, gap: gap, stacked: fit.stacked,
                                                           crease: creaseX) { p, c in ratioDrag.ratio(tabId: tab.id, path: p, catalog: c) }.gaps
                            guard let u = open.first(where: { $0.path == g.path }) else { return }
                            let kept = model.displayedCatalog?.runtime(tab.runtimeId)?.ratioRange
                            let half = fit.stacked.contains(g.path)
                                ? u.sideBySideHalf(ratio: ratioDrag.ratio(tabId: tab.id, path: g.path, catalog: r), line: line, gapWidth: gap, kept: kept)
                                : u.limits(in: open, line: line != nil, gapWidth: gap, kept: kept).half
                            PlateMotion.holdLayout(reduceMotion: reduceMotion)
                            withAnimation(PlateMotion.spring(reduceMotion: reduceMotion)) {
                                ratioDrag.ended(tabId: tab.id, path: g.path, ratio: half, catalog: r, line: line)
                            }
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
                        } else if p.row == nil {
                            // A sidebar row draws its own (`DropTargetMark`), over the sidebar.
                            DropTargetMark()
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
                .animation(motion, value: arrangement)
                // The spring holds the layout until the plates are at rest; so does a pane dragged or carried
                // (a tab it springs open, a drop landing).
                .onChange(of: arrangement) { _, _ in
                    if motion != nil { PlateMotion.holdArrangement(reduceMotion: reduceMotion) }
                }
                .modifier(PaneDragHold(drag: drag))
                .frame(width: size.width, height: size.height, alignment: .topLeading)
                .modifier(TouchPlateDrops(model: model, tab: tab, plates: plates.panes, gap: gap, header: Double(metrics.header),
                                          cell: surfaces.runtime.cellSize, touch: metrics.touch))
                // iPad: two fingers on a plate pinch it to maximize or restore it (`PlatePinch`).
                .platePinchGrid(PlatePinch.Grid(model: model, tab: tab, plates: plates.panes, lifted: overKeyboard,
                                                layout: shown == nil ? plates.panes : arrange(nil).panes, area: area,
                                                keyboardTop: keyboardTop, gap: gap, header: Double(metrics.header),
                                                overlaid: overlaid, live: Set(plates.panes.map(\.id).filter(laysOutLive))))
                .coordinateSpace(name: PaneGrid.space)
                .swipeDownTakesKeyboard(content: focusedContent)
                .onGeometryChange(for: CGRect.self) { $0.frame(in: .global) } action: { f in
                    drag.gridFrame = f
                    if f != gridFrame { gridFrame = f }
                }
                .onChange(of: plates.panes, initial: true) { _, p in
                    drag.show(tab, plates: Dictionary(p.map { ($0.id, CGRect($0.rect)) }, uniquingKeysWith: { a, _ in a }), model: model)
                }
                // The next fit starts from this one (hysteresis); the shell sizes a session it shows by it. Keyed
                // by the tab as well: the grid stays when the window shows another tab, whose fit may be equal.
                .onChange(of: TabFit(tabId: tab.id, fit: fit), initial: true) { _, r in model.window.setPaneFit(r.fit, in: r.tabId) }
                .onChange(of: tab.id, initial: true) { _, t in shownTab = t }
                // A new grid size reports once it has stayed (the frames of a motion that sends no end).
                .onChange(of: size) { _, _ in LayoutRest.shared.areaChanged() }
                .onChange(of: sizeKey, initial: true) { _, key in
                    onArea?(key.size); report(key)
                }
                .onChange(of: session?.phase) { _, _ in report(sizeKey) }
                // The tab's session may be created after the grid got its size.
                .onChange(of: session.map { ObjectIdentifier($0) }) { _, _ in report(sizeKey) }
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

    /// The pane's content is a canvas that redraws as a whole: its chat drawn by ZeroKit (alone or beside the page).
    private func drawsCanvas(_ paneId: String) -> Bool {
        let machineId = model.window.selectedWorkspace?.machineId ?? ""
        return model.drawsChat(machineId, paneId) && model.chatRenderer(machineId, paneId) != .web
    }

    /// The pane's content lays out for its plate's size in every frame of a motion, at no cost worth holding it back
    /// for: its chat drawn by ZeroKit alone. A pinch lays such a plate out at its rect; other content keeps the size
    /// it is laid out at (`PlatePinch`).
    private func laysOutLive(_ paneId: String) -> Bool {
        let machineId = model.window.selectedWorkspace?.machineId ?? ""
        return model.drawsChat(machineId, paneId) && model.chatRenderer(machineId, paneId) == .zerokit
    }

    /// The plates whose content insets itself for a keyboard over its bottom: the open ones with a chat drawn on a
    /// canvas (`ZeroKitTouchChatPane`), which keep their size under the keyboard (`TouchLayout.keyboardPlates`).
    private func overlaidPlates(_ plates: [PaneGeometry.Plate]) -> Set<String> {
        #if os(iOS)
        return Set(plates.filter { !$0.folded && drawsCanvas($0.id) }.map(\.id))
        #else
        return []
        #endif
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
    private func fitting(_ layout: LayoutTree, size: CGSize, focused: String?, crease: PaneGeometry.Crease?,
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
        let creaseX = crease.map { $0.from(x: gridFrame.minX, y: gridFrame.minY) }
        // With the focus the release leaves (`releaseFocus`), so the plates named are the ones that fold.
        let focus = releaseFocus(layout, path: path, ratio: g.ratio, line: lineGap(layout, path), size: area, focused: focused,
                                 crease: creaseX, before: model.window.paneFit(in: tab.id) ?? .none)
        let after = fitting(layout, size: area, focused: focus, crease: creaseX) { p, r in
            p == path ? g.ratio : ratioDrag.ratio(tabId: tab.id, path: p, catalog: r)
        }
        // A gap of a line moves the split after it too (`LineGap`).
        let tree = ratioDrag.previewLayout(tabId: tab.id, layout.setting(ratio: g.ratio, at: path))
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

    /// The pane focused once the gap at `path` is let go at `ratio` (`PaneFit.focusAfterDrag`, from the catalog's
    /// ratio and `before`, the fit at the drag's start): the focus moves to the side that grows when the fit
    /// would otherwise fold a pane there.
    private func releaseFocus(_ layout: LayoutTree, path: [SplitStep], ratio: Double, line: LineGap?, size: CGSize,
                              focused: String?, crease: PaneGeometry.Crease?, before: PaneFit) -> String? {
        guard let from = catalogRatio(layout, path) else { return focused }
        return PaneFit.focusAfterDrag(layout, path: path, from: from, to: ratio, focused: focused,
                                      recent: model.window.recentPanes(in: tab.id), before: before) { f in
            fitting(layout, size: size, focused: f, crease: crease) { p, c in
                if p == path { return ratio }
                if let line, p == path + [.second] { return line.next(at: ratio) }
                return ratioDrag.ratio(tabId: tab.id, path: p, catalog: c)
            }
        }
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
        /// A foldable screen's fold in the grid's space (a split it crosses is drawn on it).
        var crease: PaneGeometry.Crease?
        /// Each pane's terminal (pane id → terminal id): a new terminal in a pane is sized too.
        var terminals: [String: String] = [:]
        /// The pane shown alone (`AppModel.shownAlone`).
        var maximized: String?
    }

    /// What the plates' spring follows: a pane maximized or restored, folded or unfolded, a split stacked.
    struct Arrangement: Equatable {
        var maximized: String?
        var folded: Set<String>
        var stacked: Set<[SplitStep]>
    }

    /// The fit drawn and the tab it is drawn for (`WindowState.paneFits`).
    struct TabFit: Equatable {
        var tabId: String
        var fit: PaneFit
    }

    /// The whole tab area in cells: the largest size whose layout fits every plate.
    private func report(_ key: SizeKey) {
        guard let session else { return }
        Self.size(session, layout: key.layout, area: key.size, cell: surfaces.runtime.cellSize, fit: key.fit, crease: key.crease,
                  terminals: key.terminals, maximized: key.maximized)
    }

    /// The ratio Herdr has for the split at `path`.
    private func catalogRatio(_ layout: LayoutTree, _ path: [SplitStep]) -> Double? {
        if case .split(_, let ratio, _, _)? = layout.node(at: path) { return ratio }
        return nil
    }

    /// The gap at `path` when its split's `second` is the rest of the same line (`TabInfo.continuing`).
    private func lineGap(_ layout: LayoutTree, _ path: [SplitStep]) -> LineGap? {
        guard tab.continuing.contains(path + [.second]), let r = catalogRatio(layout, path),
              let next = catalogRatio(layout, path + [.second]) else { return nil }
        return LineGap(ratio: r, next: next)
    }

    /// The layout drawn: the catalog's; while a drop by touch on this tab lands, the drop's from the drop on, until the
    /// catalog shows a change or the runtime refuses it (`TouchLift.Landing.after`).
    private var drawnLayout: LayoutTree? {
        #if os(iOS)
        if let l = TouchLift.shared.landing, l.tabId == tab.id, let after = l.after, !l.refused, tab.layout == l.before { return after }
        #endif
        return tab.layout
    }

    /// The plates not drawn while a drop on this tab lands (`TouchLift.Landing.hides`): their pictures slide over
    /// the grid until they are in their places and start to fade (`settled`).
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

    /// The terminal of each pane of `layout` (pane id → terminal id).
    static func paneTerminals(_ layout: LayoutTree, _ catalog: CatalogSnapshot?) -> [String: String] {
        var out: [String: String] = [:]
        for id in layout.paneIds { if let t = catalog?.pane(id)?.terminalId { out[id] = t } }
        return out
    }

    /// Opens an idle session at the tab's size in cells (`PaneGeometry.viewSize`:
    /// the largest size at which every shown terminal fits the plate `fit` and
    /// the `crease` draw it in; folded panes keep theirs), or sends an open one
    /// that size; with each shown terminal's own size, its plate's content
    /// (`PaneGeometry.paneCells`; `terminals`: pane id → terminal id), for a
    /// view that sizes each terminal: a `maximized` pane's as large as the
    /// plate area, the panes hidden behind it not listed.
    static func size(_ session: TabTerminalSession, layout: LayoutTree, area: CGSize, cell: CGSize, fit: PaneFit = .none,
                     crease: PaneGeometry.Crease? = nil, terminals: [String: String] = [:], maximized: String? = nil) {
        // Transient layouts (a window or column animating in) are not a size to send.
        guard area.width > 200, area.height > 120 else { return }
        let s = PaneGeometry.viewSize(layout, areaWidth: area.width, areaHeight: area.height,
                                      gap: Double(Layout.macSidebarInset), header: Double(PlateMetrics.current.header),
                                      inset: Self.contentInset, side: Self.terminalInset, cellWidth: cell.width, cellHeight: cell.height,
                                      folded: fit.folded, stacked: fit.stacked, crease: crease)
        let plates = PaneGeometry.paneCells(layout, areaWidth: area.width, areaHeight: area.height,
                                            gap: Double(Layout.macSidebarInset), header: Double(PlateMetrics.current.header),
                                            inset: Self.contentInset, side: Self.terminalInset, cellWidth: cell.width,
                                            cellHeight: cell.height, folded: fit.folded, stacked: fit.stacked, crease: crease,
                                            maximized: maximized)
        var own: [String: TerminalCells] = [:]
        for (pane, c) in plates { if let t = terminals[pane] { own[t] = c } }
        switch session.phase {
        case .idle: session.open(cols: s.cols, rows: s.rows, terminals: own)
        case .open, .opening: session.resize(cols: s.cols, rows: s.rows, terminals: own)
        case .ended: break
        }
    }

    /// Holds the layout for the plates' spring of a maximize or restore the model makes, before the grid draws it
    /// (`ZoomChanges.platesMove`; nothing with Reduce Motion).
    public static func holdForChange() {
        #if os(iOS)
        PlateMotion.holdArrangement(reduceMotion: UIAccessibility.isReduceMotionEnabled)
        #else
        PlateMotion.holdArrangement(reduceMotion: NSWorkspace.shared.accessibilityDisplayShouldReduceMotion)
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
        let sized = sizeLayout(zoom, ratioDrag.sizeLayout(tabId: tab.id, layout))
        size(session, layout: sized, area: area, cell: cell,
             fit: zoom == nil ? model.window.paneFit(in: tab.id) ?? .none : .none,
             terminals: paneTerminals(sized, model.displayedCatalog), maximized: model.shownAlone(in: tab))
    }
}

/// How the plates' arrangement changes by touch: maximize and restore, fold
/// and unfold, a flick, a gap set to half and half move the plates with the
/// iPhone's spring and end with a selection tick. On the Mac a maximize and a
/// restore move them with the same spring (the pane's plate from its place to
/// the whole area and back), the rest at once and without haptics. With Reduce
/// Motion they move at once.
enum PlateMotion {
    @MainActor private static let plates = Spring(duration: 0.35, bounce: 0.15)

    /// The spring of a change made by touch (a gap set to half, a fold): none on the Mac.
    @MainActor static func spring(reduceMotion: Bool) -> Animation? {
        Platform.isMac ? nil : arrangement(reduceMotion: reduceMotion)
    }

    /// The spring of a change of the arrangement the grid follows (`follows`): on every platform.
    @MainActor static func arrangement(reduceMotion: Bool) -> Animation? {
        reduceMotion ? nil : .spring(plates)
    }

    /// What of the arrangement moves with the spring: everything by touch, a maximize or restore on the Mac.
    @MainActor static func follows(_ a: PaneGrid.Arrangement) -> PaneGrid.Arrangement {
        Platform.isMac ? PaneGrid.Arrangement(maximized: a.maximized, folded: [], stacked: []) : a
    }

    /// Holds the layout while the spring moves the plates for a change made by touch (`LayoutRest`): their
    /// terminals' size is reported once they are at rest.
    @MainActor static func holdLayout(reduceMotion: Bool) {
        if !Platform.isMac { holdArrangement(reduceMotion: reduceMotion) }
    }

    /// The same for a change of the arrangement the grid follows (`follows`), on every platform.
    @MainActor static func holdArrangement(reduceMotion: Bool) {
        if !reduceMotion { LayoutRest.shared.hold(.plates, settling: plates) }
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
    /// The ratios the drag may reach, and the half-and-half one (`PaneGeometry.Gap.limits`): read once
    /// when a drag or a double-click starts, kept until the drag ends.
    let limits: () -> (range: ClosedRange<Double>, half: Double)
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
                changed(limits().half, true)
            }
            // In the window's space (the gap moves with the drag): the ratio follows the
            // pointer from where it was grabbed, and the release commits the last ratio shown.
            .gesture(DragGesture(minimumDistance: 1, coordinateSpace: .global)
                .updating($pressing) { _, p, _ in p = true }
                .onChanged { v in
                    guard enabled else { return }
                    let horizontal = gap.axis == .horizontal
                    var d = dragging ?? gap.drag(from: horizontal ? v.startLocation.x : v.startLocation.y, gap: gapWidth, range: limits().range)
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
                        var d = dragging ?? gap.drag(from: horizontal ? v.startLocation.x : v.startLocation.y, gap: gapWidth, range: limits().range)
                        let range = d.range
                        var s = snap ?? TouchLayout.GapSnap(catchDistance: Double(Layout.touchSnapCatch))
                        let raw = d.move(to: horizontal ? v.location.x : v.location.y)
                        let caughtBefore = s.caught
                        let extent = (horizontal ? gap.frame.width : gap.frame.height) - gapWidth
                        // A snap stays inside the range too.
                        let ratio = min(range.upperBound, max(range.lowerBound, s.apply(raw, extent: extent, time: v.time.timeIntervalSinceReferenceDate)))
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

/// A gap drawn top/bottom that only takes a double-click (a double tap): between the two parts of a
/// left/right split drawn stacked, or beside a folded side (`PaneGeometry.foldedGaps`); `action` sets
/// the split's ratio that gives the two parts beside it the same length. Nothing else: no drag, no
/// resize cursor, no grabber.
private struct DoubleClickGap: View {
    let gap: PaneGeometry.Gap
    /// The debug frame's name (`<frameName>:<path>`) and the accessibility label's key.
    let frameName: String
    let label: String
    let enabled: Bool
    let gapWidth: Double
    let touch: Bool
    let action: () -> Void

    private typealias Layout = DesignTokens.Layout

    var body: some View {
        let r = gap.rect
        let grow = (Double(touch ? Layout.touchGapHit : Layout.macGapHit) - gapWidth) / 2
        Color.clear
            .contentShape(Rectangle())
            .frame(width: r.width, height: r.height + 2 * max(0, grow))
            .debugFrame("\(frameName):\(gap.path.map(\.rawValue).joined(separator: "/"))")
            .offset(x: r.x, y: r.y - max(0, grow))
            .onTapGesture(count: 2) {
                guard enabled else { return }
                if touch { PlateMotion.tick() }
                action()
            }
            .accessibilityLabel(L10n.t(label))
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
    /// Over a docked keyboard: the points of the plate's bottom under it, for content that insets itself and keeps
    /// its size (a chat drawn on a canvas; `TouchLayout.keyboardPlates`).
    var keyboardUnder: Double = 0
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
            // A terminal peeked over the panes has the keyboard.
            return model.focusArea == .panes && model.peek == nil && model.window.focusedPane(in: model.displayedTab ?? tab) == paneId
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
                    .overlay { if let copies { TerminalCopyPill(copies: copies) } }
                    .onChange(of: model.paneCopy) { _, copy in
                        if let copy, copy.machineId == machineId, copy.paneId == paneId { showCopy(copy.text) }
                    }
                    .contentShape(Rectangle())
                    // By touch the view under the tap decides the keyboard (`focus(inContent:)`); a click's focus is
                    // followed by the keyboard as any other.
                    .simultaneousGesture(TapGesture().onEnded { tapped(inContent: !Platform.isMac) })
            }
        }
        .clipShape(shape)
        .contentShape(shape)
        .onHover { h in
            hovered = h
            if h { DebugFrames.shared.event("hover plate \(paneId)") }
        }
    }

    /// A tap on the plate: on its content (`inContent`), or on its header but for the touch ••• (which opens the
    /// pane's menu and leaves the focus where it is: `PlateHeader`).
    private func tapped(inContent: Bool = false) {
        // A folded plate opens: a selection tick, as for every fold by touch.
        if folded { PlateMotion.tick() }
        focus(inContent: inContent)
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

    /// A command's copy for this pane (`AppModel.paneCopy`) in the copy pill of what the plate draws: the chat's when
    /// ZeroKit draws its chat, the terminal's; none for other content.
    private func showCopy(_ text: String) {
        switch content {
        case .chat:
            ZeroKitChatRegistry.shared.existing(machineId: machineId, paneId: paneId, model: model)?.announceCopy(text: text)
        case .terminal(let tid):
            surfaces.surface(tid)?.copies.announce(text)
        default:
            break
        }
    }

    /// The user's copies of the plate's terminal's selection (its copy pill).
    private var copies: TerminalCopies? {
        if case .terminal(let tid) = content { surfaces.surface(tid)?.copies } else { nil }
    }

    /// The room under the header for the content, its bottom inset included. Nil on the Mac: no keyboard
    /// covers its plates, which keep their layout.
    private var contentRoom: Double? {
        Platform.isMac || !height.isFinite ? nil : max(0, height - Double(metrics.header))
    }

    /// Focuses the plate. `inContent`: a click or tap in its content, whose view takes the keyboard or puts it away
    /// itself; the keyboard follows a focus moved by anything else, such as a tap on the header
    /// (`Shell.keyboardFollowsFocus`).
    private func focus(inContent: Bool = false) {
        model.window.focusPane(paneId, in: tab.id, inPane: inContent)
        model.focusArea = .panes

        session?.setFocused(true)
        #if os(macOS)
        switch content {
        case .chat:
            let renderer = model.chatRenderer(machineId, paneId)
            if renderer == .web,
               let c = ChatViewRegistry.shared.existing(machineId: machineId, paneId: paneId, model: model),
               let w = c.webView.window {
                w.makeFirstResponder(c.webView)
            } else if renderer != .web,
                      let zk = ZeroKitChatRegistry.shared.existing(machineId: machineId, paneId: paneId, model: model) {
                zk.restoreFocusIfOutsidePane()
            }
        case .terminal(let tid):
            if let s = surfaces.surface(tid), let w = s.view.window {
                w.makeFirstResponder(s.view)
            }
        default:
            break
        }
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
        // The chat: a bound conversation shown in chat mode (read devices may watch it); while its machine can't
        // be reached, what the client holds of it.
        if model.drawsChat(machineId, paneId) {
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
            #if os(macOS)
            switch model.chatRenderer(machineId, paneId) {
            case .zerokit:
                zeroKitChatView
                    .debugFrame("chat:\(paneId)")
                    .accessibilityLabel(L10n.t("plate.chat"))
            case .web:
                webChatView
                    .debugFrame("chat:\(paneId)")
                    .accessibilityLabel(L10n.t("plate.chat"))
            case .split:
                HStack(spacing: 0) {
                    webChatView
                        .frame(maxWidth: .infinity, maxHeight: .infinity)
                    Rectangle()
                        .fill(theme.color(.line))
                        .frame(width: 1)
                    zeroKitChatView
                        .frame(maxWidth: .infinity, maxHeight: .infinity)
                }
                .debugFrame("chat:\(paneId)")
                .accessibilityLabel(L10n.t("plate.chat"))
            }
            #else
            if model.chatRenderer(machineId, paneId) == .zerokit {
                // The iPhone's chat drawn by ZeroKit, its box under it; of several plates only the focused one's box
                // holds the keyboard. Over a docked keyboard the box rides on its edge (the grid lets no keyboard
                // push the plates' content).
                ZeroKitTouchChatPane(model: model, machineId: machineId, paneId: paneId, focused: focused && model.focusArea == .panes,
                                     keyboardLift: max(0, keyboardUnder - PaneGrid.contentInset),
                                     automaticallyHideComposer: automaticallyHideChatInput)
                    .debugFrame("chat:\(paneId)")
                    .accessibilityLabel(L10n.t("plate.chat"))
            } else {
                webChatView
            }
            #endif
        case .terminal(let tid):
            // The focused pane's terminal takes the keyboard only while the panes
            // have the focus: a click on a sidebar row keeps it there (Return renames
            // the row, ⌘T reaches the menu), and a later click in the terminal moves it.
            #if os(iOS)
            TerminalPaneContent(surface: surfaces.surface(tid), focused: focused && model.focusArea == .panes,
                                stillWants: stillWants, contextMenu: paneMenu, tapFocusesOnly: tapFocusesOnly, onFocusTap: { focus(inContent: true) },
                                clipTop: keyboardClip, linkOwner: TerminalLinkOwner(model: model, machineId: machineId))
                .debugFrame("terminal:\(paneId)")
            #else
            TerminalPaneContent(surface: surfaces.surface(tid), focused: focused && model.focusArea == .panes && model.peek == nil,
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

    #if os(macOS)
    private var automaticallyHideChatInput: Bool {
        model.preferences.automaticallyHidesInput(
            paneMuted: model.isPaneMuted(machineId, paneId), tabMuted: tab.muted,
            multiPaneOnTouch: false, focused: focused)
    }

    private var webChatView: some View {
        let chat = ChatPaneContent(controller: ChatViewRegistry.shared.controller(machineId: machineId, paneId: paneId, model: model),
                                   session: model.chatSession(machineId, paneId),
                                   launchJSON: model.paneLaunch(machineId, paneId)?.json,
                                   metaJSON: ChatMeta.json(model: model, machineId: machineId, paneId: paneId),
                                   themeId: theme.id, focused: focused && model.focusArea == .panes,
                                   automaticallyHideComposer: automaticallyHideChatInput,
                                   terminalId: pane?.terminalId, contextMenu: paneMenuItems, stillWants: stillWants)
        return chat.chatZoom(model.preferences.chatZoomPercent)
    }

    private var zeroKitChatView: some View {
        ZeroKitChatPaneContent(
            model: model,
            machineId: machineId,
            paneId: paneId,
            session: model.chatSession(machineId, paneId),
            launchJSON: model.paneLaunch(machineId, paneId)?.json,
            focused: focused && model.focusArea == .panes,
            automaticallyHideComposer: automaticallyHideChatInput,
            contextMenu: paneMenuItems,
            onActivatePane: { focus() }
        )
    }
    #else
    private var automaticallyHideChatInput: Bool {
        model.preferences.automaticallyHidesInput(
            paneMuted: model.isPaneMuted(machineId, paneId), tabMuted: tab.muted,
            multiPaneOnTouch: tab.paneIds.count > 1 && !maximized, focused: focused)
    }

    /// The chat page by touch, the native box under it.
    private var webChatView: some View {
        ChatPaneContent(controller: ChatViewRegistry.shared.controller(machineId: machineId, paneId: paneId, model: model),
                        session: model.chatSession(machineId, paneId),
                        launchJSON: model.paneLaunch(machineId, paneId)?.json,
                        metaJSON: ChatMeta.json(model: model, machineId: machineId, paneId: paneId),
                        themeId: theme.id, focused: focused && model.focusArea == .panes,
                        automaticallyHideComposer: automaticallyHideChatInput,
                        terminalId: pane?.terminalId, contextMenu: paneMenuItems, stillWants: stillWants)
            .chatZoom(model.preferences.chatZoomPercent)
            .debugFrame("chat:\(paneId)")
            .accessibilityLabel(L10n.t("plate.chat"))
    }
    #endif
}

/// A plate's content in the room under its header (`TouchLayout.ContentRoom`), whatever the content is: laid
/// out there and clipped to it. Content that does not fit is not drawn, takes no touches and is left out of
/// accessibility, but stays in place with its state (a draft, a reading position) until it fits again; the
/// focused plate's content shows its bottom part. Nil room: as the plate makes it (the Mac).
private struct PlateRoom: ViewModifier {
    let room: Double?
    let focused: Bool
    @State private var fit = TouchLayout.ContentRoom()
    @Environment(\.canvasDrawn) private var drawn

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
                .environment(\.canvasDrawn, drawn && shown)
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
/// (glass, or the canvas with a flat pane background or under a canvas that
/// redraws as a whole); on a touch screen opaque. A deeper shadow when focused,
/// outlined by a 1pt hairline (the old WorkspacePlate).
struct PlateGlass: View {
    let focused: Bool
    var underCanvas = false
    @Environment(\.theme) private var theme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        let _ = PerfProbe.count("PlateGlass")
        let shape = RoundedRectangle(cornerRadius: DesignTokens.Radius.plate, style: .circular)
        Color.clear.animation(reduceMotion ? nil : .timingCurve(DesignTokens.Easing.easeStandard, duration: DesignTokens.Motion.durFast)) { content in
            content
                .plateSurface(focused: focused, underCanvas: underCanvas, in: shape)
                .overlay(shape.strokeBorder(theme.color(.nativeSeparator), lineWidth: DesignTokens.Layout.macSeparator))
                .yahuiShadow(focused ? .plateFocused : .plate)
        }
    }
}

/// What an accepted drop target shows while a pane is dragged over it: a translucent accent plate with an
/// accent border (a plate's half, a tab, ＋, a sidebar row).
public struct DropTargetMark: View {
    @Environment(\.theme) private var theme
    public init() {}
    public var body: some View {
        RoundedRectangle(cornerRadius: DesignTokens.Radius.plate)
            .fill(theme.color(.nativeAccent).opacity(0.18))
            .overlay(RoundedRectangle(cornerRadius: DesignTokens.Radius.plate)
                .strokeBorder(theme.color(.nativeAccent), lineWidth: 2))
            .allowsHitTesting(false)
    }
}
