import AppState
import ChatHost
import DesignSystem
import Observation
import PaneLayout
import SharedUI
import SwiftUI
#if os(iOS)
import UIKit
#endif

// Touch (the iPad, the iPhone Duo laid flat; design: Touch › Tabs): the tab
// row's motion in one window. A pull down on the tab capsule brings the tab
// overview with the finger while the plates step back (`Recede`); a push up
// takes it away. The motion is AppState's, unit tested (`PullMotion`,
// `TabOverviewGrid`); nothing here runs on the Mac, where the tab row is
// worked by the pointer.

/// One window's tab overview and pane thumbnails.
@MainActor @Observable final class TabMotion {
    let overview = PullPresence(travel: TabMotion.pullTravel)
    let thumbnails = PaneThumbnails()
    /// What a release (after the pull) would pick: drawn highlighted.
    var hover: TabOverviewGrid.Target?
    /// Tab changes made here (a pick), and the slots a tab carried along the strip passes: a selection tick each.
    private(set) var ticks = 0
    /// The overview's cards and tiles in the global space (the capsule's drag reports the finger there), as last laid out.
    @ObservationIgnored var targets: [TabOverviewGrid.Target: PaneGeometry.Rect] = [:]
    @ObservationIgnored weak var shell: Shell?

    /// How far down the finger travels for the overview to be fully open (the iPhone's tab list too).
    static let pullTravel: CGFloat = 110

    /// What lies under `p` (window space) in the open overview.
    func target(at p: CGPoint) -> TabOverviewGrid.Target? {
        TabOverviewGrid.target(at: Double(p.x), Double(p.y), in: targets)
    }

    /// Picks a tile (its tab, focused on its pane), a card (its tab) or New Tab, and closes the overview.
    /// Nothing picked: it only closes.
    func pick(_ target: TabOverviewGrid.Target?) {
        hover = nil
        if let shell, let target {
            let model = shell.model
            switch target {
            case let .tile(tabId, paneId):
                if let tab = model.tabs.first(where: { $0.id == tabId }) {
                    model.window.pick(pane: paneId, in: tab)
                    // The keyboard follows the focused pane where it already is up (the panes' own rule).
                    model.focusArea = .panes
                }
            case .card(let tabId):
                if let tab = model.tabs.first(where: { $0.id == tabId }) { model.selectTab(tab) }
            case .newTab:
                if let ws = model.window.selectedWorkspace { Task { await model.newTab(in: ws) } }
            }
            ticks += 1
        }
        overview.set(open: false)
    }

    func close() {
        hover = nil
        overview.set(open: false)
    }

    /// The tab carried along the strip took another slot: a selection tick.
    func ticked() { ticks += 1 }

    /// The displayed tab's panes as they look now (before the tab is left, or the overview opens).
    func captureShown() {
        #if os(iOS)
        if let shell { thumbnails.capture(shell) }
        #endif
    }
}

/// The panes' last looks on screen, for the tab overview's tiles: one small
/// image per pane, taken while its plate
/// is on screen (when the overview starts to open, when its tab is left, and
/// a moment after a tab is shown). In memory only, bounded
/// (`RecentStore`), dropped when the pane goes away; never written or logged.
@MainActor @Observable final class PaneThumbnails {
    private var store = RecentStore<CGImage>(limit: 24)
    /// The longest side of a thumbnail (pixels).
    static let longest: CGFloat = 512

    static func key(_ machineId: String, _ paneId: String) -> String { machineId + "\u{1}" + paneId }

    func image(machineId: String, paneId: String) -> Image? {
        store[Self.key(machineId, paneId)].map { Image(decorative: $0, scale: 1) }
    }

    #if os(iOS)
    /// Takes the displayed tab's panes that are on screen now.
    func capture(_ shell: Shell) {
        let model = shell.model
        guard let tab = model.displayedTab, let m = model.window.selectedWorkspace?.machineId,
              let c = model.displayedCatalog else { return }
        for paneId in tab.paneIds {
            guard let view = contentView(shell, machineId: m, paneId: paneId, catalog: c),
                  let image = Self.snapshot(view) else { continue }
            store.put(Self.key(m, paneId), image)
        }
        // Panes gone from every catalog: their images go.
        store.keep { key in
            let parts = key.split(separator: "\u{1}", maxSplits: 1).map(String.init)
            guard parts.count == 2 else { return false }
            return model.catalog.catalog(parts[0])?.pane(parts[1]) != nil
        }
    }

    /// The view drawing the pane's content: its chat page, or its terminal while it is placed in a plate.
    private func contentView(_ shell: Shell, machineId m: String, paneId: String, catalog c: CatalogSnapshot) -> UIView? {
        if shell.model.paneMode(m, paneId) == .chat {
            return ChatViewRegistry.shared.existing(machineId: m, paneId: paneId, model: shell.model)?.webView
        }
        guard let tid = c.pane(paneId)?.terminalId, let s = shell.surfaces.surface(tid), !s.hidden,
              s.view.superview !== shell.surfaces.parking else { return nil }
        return s.view
    }

    /// The view as drawn on screen, scaled down; nil when it is not on screen.
    static func snapshot(_ v: UIView) -> CGImage? {
        guard let w = v.window, !v.isHidden, v.alpha > 0.01, v.bounds.width >= 8, v.bounds.height >= 8,
              v.convert(v.bounds, to: w).intersects(w.bounds) else { return nil }
        let k = min(1, longest / max(v.bounds.width, v.bounds.height))
        let size = CGSize(width: (v.bounds.width * k).rounded(), height: (v.bounds.height * k).rounded())
        let format = UIGraphicsImageRendererFormat()
        format.scale = 1
        // Not opaque: a page drawn on a clear ground (the chat) keeps it clear, and the tile's plate shows through.
        format.opaque = false
        return UIGraphicsImageRenderer(size: size, format: format).image { _ in
            _ = v.drawHierarchy(in: CGRect(origin: .zero, size: size), afterScreenUpdates: false)
        }.cgImage
    }
    #endif
}

/// Touch: the pane area under the tab row steps back while the overview comes
/// down, and carries the overview. The Mac: as is.
struct TabMotionArea: ViewModifier {
    let shell: Shell
    let motion: TabMotion
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    func body(content: Content) -> some View {
        #if os(iOS)
        let model = shell.model
        content
            .modifier(OverviewRecede(presence: motion.overview, reduceMotion: reduceMotion))
            // The plates stay inside the pane area (a rectangle clip, no offscreen pass).
            .clipped()
            .overlay { OverviewHost(shell: shell, motion: motion) }
            .onAppear {
                motion.shell = shell
                motion.overview.reduceMotion = reduceMotion
            }
            .onChange(of: reduceMotion) { _, r in motion.overview.reduceMotion = r }
            .onChange(of: model.window.selectedWorkspace) { _, _ in motion.close() }
            // A selection tick when the overview picks or opens, and as a carried tab takes another slot.
            .sensoryFeedback(.selection, trigger: motion.ticks)
            .sensoryFeedback(.selection, trigger: motion.overview.opens)
            // A tab shown for a moment: its panes' looks for the overview.
            .task(id: model.displayedTab?.id) {
                try? await Task.sleep(for: .seconds(1.5))
                guard !Task.isCancelled, !motion.overview.shown else { return }
                motion.captureShown()
            }
        #else
        content
        #endif
    }
}

/// The plates stepping back while the overview comes down (only this reads its progress).
private struct OverviewRecede: ViewModifier {
    let presence: PullPresence
    let reduceMotion: Bool

    func body(content: Content) -> some View {
        content.modifier(Recede(progress: presence.progress, reduceMotion: reduceMotion))
    }
}

/// The overview over the pane area while it is shown at all.
private struct OverviewHost: View {
    let shell: Shell
    let motion: TabMotion

    var body: some View {
        if motion.overview.shown {
            TabOverview(shell: shell, motion: motion)
        }
    }
}

/// A pane as a tile: its last look on screen with its agent's icon, name
/// and state over it; a pane never shown: those on the plate's own ground.
struct PaneThumbnailTile: View {
    let model: AppModel
    let image: Image?
    let machineId: String
    let paneId: String
    var radius: CGFloat = 8
    @Environment(\.theme) private var theme

    var body: some View {
        let c = model.displayedCatalog
        let terminal = c?.pane(paneId)?.terminalId.flatMap { c?.terminal($0) }.map { model.withRequests($0, machineId: machineId) }
        // A muted pane: the muted glyph, its state's words kept.
        let mark = StatusMark.pane(terminal)
        let shape = RoundedRectangle(cornerRadius: radius, style: .continuous)
        ZStack(alignment: .top) {
            if let image {
                Color.clear.plateSurface(in: shape)
                    .overlay(alignment: .topLeading) {
                        image.resizable().aspectRatio(contentMode: .fill)
                    }
                    .clipped()
            } else {
                Color.clear.plateSurface(in: shape)
                    .overlay { AgentMark(kind: terminal?.agentKind, size: 28, tint: .nativeSecondary).opacity(0.7) }
            }
            HStack(spacing: 5) {
                AgentMark(kind: terminal?.agentKind, size: 13, tint: .nativeText)
                Text(model.paneName(paneId, machineId: machineId))
                    .font(.yahui(.macPaneSubtitle)).foregroundStyle(theme.color(.nativeText)).lineLimit(1)
                Spacer(minLength: 2)
                StatusMarkView(mark)
                Text(mark?.text ?? L10n.t("status.idle"))
                    .font(.yahui(.macTabSubtitle)).foregroundStyle(theme.color(.nativeSecondary)).lineLimit(1)
                    .layoutPriority(-1)
            }
            .padding(.horizontal, 7)
            .frame(height: 24)
            .background(.regularMaterial)
        }
        .clipShape(shape)
        .overlay(shape.strokeBorder(theme.color(.nativeSeparator), lineWidth: DesignTokens.Layout.macSeparator))
    }
}

#if os(iOS)
/// A sideways pan that starts only when the finger moves more across than
/// down (a card in the overview's vertical scroll: the scroll keeps vertical
/// drags).
struct SidePan: UIGestureRecognizerRepresentable {
    let changed: (CGFloat) -> Void
    let ended: (_ translation: CGFloat, _ velocity: CGFloat) -> Void

    func makeCoordinator(converter: CoordinateSpaceConverter) -> Coordinator { Coordinator() }

    func makeUIGestureRecognizer(context: Context) -> UIPanGestureRecognizer {
        let r = UIPanGestureRecognizer()
        r.delegate = context.coordinator
        return r
    }

    func handleUIGestureRecognizerAction(_ r: UIPanGestureRecognizer, context: Context) {
        switch r.state {
        case .began, .changed: changed(r.translation(in: r.view).x)
        case .ended: ended(r.translation(in: r.view).x, r.velocity(in: r.view).x)
        case .cancelled, .failed: ended(0, 0)
        default: break
        }
    }

    final class Coordinator: NSObject, UIGestureRecognizerDelegate {
        func gestureRecognizerShouldBegin(_ g: UIGestureRecognizer) -> Bool {
            guard let p = g as? UIPanGestureRecognizer else { return false }
            let v = p.velocity(in: p.view)
            return abs(v.x) > abs(v.y) * 1.2
        }
    }
}
#endif
