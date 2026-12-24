#if os(iOS)
import UIKit
import UIKit.UIGestureRecognizerSubclass
#endif
import AppState
import DesignSystem
import Observation
import SharedUI
import SwiftUI

/// The pinch on a plate (iPad, by touch): two fingers that come down on one plate of the grid, or on
/// the file viewer, and spread take it toward the whole pane area while the other plates fade back.
/// Let go past half way, or still spreading fast, and it is maximized (what the header's double tap
/// and Maximize Pane do; the viewer's own Maximize for the viewer); let go before and it goes back. A
/// pinch in on a maximized plate takes it back to its place the same way. The plate follows the
/// fingers from their first movement and can be turned back on the way; a pinch during the spring
/// catches it. Where Maximize is hidden (a one-pane tab) nothing happens; where it is disabled the
/// plate gives a little and comes back with its reason at the plate (a refused drop's capsule) and the
/// error haptic. Herdr's zoom (a pane showing its terminal) shows at once as well: Herdr gets it once
/// the plates are at rest, and a refusal takes the plates back (`AppModel.toggleMaximize`; the
/// command's own toast says why). With Reduce Motion nothing follows the fingers: a pinch that
/// completes cross-fades.
///
/// Content that lays out live (a chat drawn by ZeroKit) is laid out at the plate's rect in every frame,
/// under the fingers and in the spring: it is never scaled, and the change made when the spring arrives
/// draws it at the rect it is at. Other content is never relaid out under the fingers (a terminal keeps
/// its size): its ground goes from one rect to the other and its content stays where it is, scaled down
/// to fit while it shrinks; the change is made, with a short cross-fade, when the spring arrives.
///
/// One pinch recognizer on the window (`PlatePinchRecognizer`), recognized together with every other
/// gesture. It begins only for two fingers that came down on the same plate (on a plate of the grid
/// away from its edges, where the gaps' grab bands reach), the first finger still when the second came down (a
/// scroll, a selection or a drag under way is left alone), with no passing panel over the plates,
/// nothing carried and no sheet or menu under the fingers. When it begins it takes the two touches:
/// the views under them have them cancelled and their pans (a page's or a terminal's scroll) stop.
/// The motion is `AppState.PinchMotion`; the grid and the viewer area draw from `pinched` and
/// `progress` (`PinchedPlate`, `PinchedGlass`, `pinchedViewer`).
@MainActor @Observable public final class PlatePinch {
    public static let shared = PlatePinch()

    /// What a pinch moves.
    public enum Target: Hashable, Sendable {
        case pane(tab: String, pane: String)
        case viewer

        /// Drawn in the same area as `other`: a plate of the same tab, or the viewer.
        func shares(_ other: Target) -> Bool {
            switch (self, other) {
            case let (.pane(a, _), .pane(b, _)): return a == b
            case (.viewer, .viewer): return true
            default: return false
            }
        }
    }

    /// The plate a pinch moves, from the pinch's start until it is back or the change is shown.
    public struct Pinched: Equatable {
        public let target: Target
        /// Where it was drawn when the pinch began: where it stays laid out meanwhile.
        public let start: PinchMotion.Side
        /// The plate at its place and alone, as drawn, in its area's space (the grid's, the viewer area's).
        public let layout: CGRect
        public let alone: CGRect

        /// The plate's rect at `progress` (0 at its place, 1 alone; past either end in the spring).
        func rect(at progress: Double) -> CGRect {
            let t = CGFloat(progress)
            return CGRect(x: layout.minX + (alone.minX - layout.minX) * t, y: layout.minY + (alone.minY - layout.minY) * t,
                          width: max(0, layout.width + (alone.width - layout.width) * t),
                          height: max(0, layout.height + (alone.height - layout.height) * t))
        }

        /// The point that stays where it is as the plate goes from one rect to the other (its content is
        /// scaled about it); on a side that does not change, its leading or top edge.
        var fixedPoint: CGPoint {
            func axis(_ a: CGFloat, _ aw: CGFloat, _ b: CGFloat, _ bw: CGFloat) -> CGFloat {
                let d = bw - aw
                guard abs(d) > 0.5 else { return a }
                return a + aw * (a - b) / d
            }
            return CGPoint(x: axis(layout.minX, layout.width, alone.minX, alone.width),
                           y: axis(layout.minY, layout.height, alone.minY, alone.height))
        }
    }

    /// Why a plate under a pinch cannot change, shown at the plate.
    public struct Refusal: Equatable {
        public let target: Target
        public let text: String
    }

    /// Observed by the grid and the viewer area: set when a pinch begins, cleared when it is over.
    public private(set) var pinched: Pinched? {
        didSet { holdsLayout(pinched != nil) }
    }
    /// Observed only by the plates' effects: every frame of a pinch.
    public private(set) var progress: Double = 0
    /// Shown at the plate while the fingers are on it and a moment after.
    public private(set) var refusal: Refusal?

    /// How long a refusal stays after the fingers lift (seconds).
    static let refusalLinger = 1.2
    /// The cross-fade of the change made when the spring arrives (seconds); with Reduce Motion, the
    /// whole change (the iPhone's tab pager cross-fades for as long).
    static let changeFade = 0.18
    static let reduceMotionFade = 0.25
    /// How much a plate fading back shrinks (at the end of the pinch).
    static let recede = 0.03

    @ObservationIgnored private var motion = PinchMotion()
    @ObservationIgnored private let link = FrameLink()
    @ObservationIgnored private var refusalTask: Task<Void, Never>?
    @ObservationIgnored private var layoutHold: LayoutHold?
    #if os(iOS)
    @ObservationIgnored private var current: Candidate?
    @ObservationIgnored private var pending: Candidate?
    @ObservationIgnored private var areas: [ObjectIdentifier: AreaBox] = [:]
    @ObservationIgnored private let windows = NSHashTable<UIWindow>.weakObjects()
    @ObservationIgnored private let covers = NSHashTable<UIView>.weakObjects()
    #endif

    private init() {}

    /// The layout is held from a pinch's start until the change shows and its cross-fade ends, or the
    /// plate is back (`LayoutRest`): no terminal size is reported meanwhile. With Reduce Motion the
    /// size goes when the change shows.
    private func holdsLayout(_ on: Bool) {
        if !on, layoutHold != nil, !motion.reduceMotion {
            LayoutRest.shared.hold(.pinch, for: .seconds(Self.changeFade))
        }
        layoutHold = LayoutRest.shared.held(layoutHold, while: on)
    }

    /// A pinch moves a plate of this tab: the grid draws the layout under it.
    func pinches(tab tabId: String) -> Bool {
        guard case .pane(tabId, _)? = pinched?.target else { return false }
        return true
    }

    /// The plates a grid draws for `tabId`: while a pinch that began with a plate alone moves it, the
    /// layout's plates with that one kept over the whole area (`area`) where it began, so nothing is
    /// relaid out under the fingers, and no gaps; otherwise `plates`.
    func keep(_ plates: (panes: [PaneGeometry.Plate], gaps: [PaneGeometry.Gap]), tab tabId: String,
              area: PaneGeometry.Rect) -> (panes: [PaneGeometry.Plate], gaps: [PaneGeometry.Gap]) {
        guard let p = pinched, p.start == .alone, case .pane(tabId, let id) = p.target else { return plates }
        return (plates.panes.map { $0.id == id ? PaneGeometry.Plate(id: id, rect: area) : $0 }, [])
    }

    /// How a plate (or the viewer) is drawn now.
    struct Look: Equatable {
        /// Where the view is laid out, in its area's space: its frame, or the pinch's rect for content that lays out live.
        var frame: CGRect
        var scale: CGFloat = 1
        var anchor: UnitPoint = .center
        /// The pinched plate's ground, relative to the view's frame.
        var ground: CGRect?
        var opacity: Double = 1
        var z: Double = 0
        var refusal: String?
    }

    /// `target`'s look: `frame` is its view's frame in its area's space, `plate` the plate's inside it; `live`: its
    /// content lays out for any size at once, and is laid out at the pinch's rect. Reads the progress only while a
    /// pinch moves a plate of the same area.
    func look(of target: Target, frame: CGRect, plate: CGRect? = nil, live: Bool = false) -> Look {
        var l = Look(frame: frame)
        if let r = refusal, r.target == target { l.refusal = r.text }
        guard let p = pinched, p.target.shares(target) else { return l }
        Self.move(&l, of: target, plate: plate, live: live, by: p, at: progress)
        return l
    }

    /// `target`'s look `l` (laid out at its frame) while the pinch `p` of its area is at `q`.
    static func move(_ l: inout Look, of target: Target, plate: CGRect?, live: Bool, by p: Pinched, at q: Double) {
        let frame = l.frame
        guard p.target == target else {
            let t = min(max(q, 0), 1)
            l.opacity = 1 - t
            l.scale = 1 - CGFloat(Self.recede * t)
            return
        }
        let r = p.rect(at: q)
        l.z = 1
        if live {
            l.frame = r
            l.ground = CGRect(origin: .zero, size: r.size)
            return
        }
        let plate = plate ?? frame
        l.ground = r.offsetBy(dx: -frame.minX, dy: -frame.minY)
        // Never larger than laid out (no blur); scaled down to fit a rect smaller than where it is laid out.
        l.scale = min(1, r.width / max(plate.width, 1), r.height / max(plate.height, 1))
        let x = p.fixedPoint
        l.anchor = UnitPoint(x: frame.width > 0 ? (x.x - frame.minX) / frame.width : 0,
                             y: frame.height > 0 ? (x.y - frame.minY) / frame.height : 0)
    }

    /// The panes under the viewer while a pinch moves it: they fade back as it covers them.
    func fadeUnderViewer() -> Double {
        guard pinched?.target == .viewer else { return 1 }
        return 1 - min(max(progress, 0), 1)
    }
}

// MARK: - The grid and the viewer register their plates

extension PlatePinch {
    /// The grid of a tab, as a pinch finds its plates.
    @MainActor struct Grid {
        weak var model: AppModel?
        let tabId: String
        let machineId: String
        /// The plates as drawn (over a docked keyboard what is left of them; one not drawn is folded), in
        /// the grid's space.
        let drawn: [PaneGeometry.Plate]
        /// The layout's plates, also while one is shown alone.
        let layout: [PaneGeometry.Plate]
        /// The plate area: a plate alone.
        let area: PaneGeometry.Rect
        let keyboardTop: Double?
        let gap: Double
        let header: Double
        /// The plates that keep their height over the keyboard (`TouchLayout.keyboardPlates`).
        let overlaid: Set<String>
        /// The plates whose content lays out live (`PinchedPlate`).
        let live: Set<String>

        init(model: AppModel, tab: TabInfo, plates: [PaneGeometry.Plate], lifted: [String: TouchLayout.LiftedPlate],
             layout: [PaneGeometry.Plate], area: PaneGeometry.Rect, keyboardTop: Double?, gap: Double, header: Double,
             overlaid: Set<String>, live: Set<String>) {
            self.model = model
            tabId = tab.id
            machineId = model.window.selectedWorkspace?.machineId ?? ""
            drawn = plates.map { p in
                guard let d = lifted[p.id] else { return p }
                return PaneGeometry.Plate(id: p.id, rect: .init(x: p.rect.x, y: d.y, width: p.rect.width, height: d.height),
                                          folded: p.folded || d.hidden)
            }
            self.layout = layout
            self.area = area
            self.keyboardTop = keyboardTop
            self.gap = gap
            self.header = header
            self.overlaid = overlaid
            self.live = live
        }

        /// Plate `id` among `plates` as drawn with it focused (`TouchLayout.keyboardPlates`).
        func drawnRect(_ id: String, among plates: [PaneGeometry.Plate]) -> CGRect? {
            guard let plate = plates.first(where: { $0.id == id }) else { return nil }
            let d = TouchLayout.keyboardPlates(plates, focused: id, keyboardTop: keyboardTop, gap: gap, header: header,
                                               overlaid: overlaid)[id]
            return CGRect(x: plate.rect.x, y: d?.y ?? plate.rect.y, width: plate.rect.width, height: d?.height ?? plate.rect.height)
        }
    }

    /// The file viewer, as a pinch finds it.
    public struct Viewer {
        /// Where it is drawn: beside the panes (its place) or over them (alone); nil: not drawn.
        public var shown: PinchMotion.Side?
        /// Its plate beside the panes and over them, in the viewer area's space.
        public var beside: CGRect
        public var over: CGRect
        public var start: PinchStart
        /// Its Maximize (over the panes and back).
        public var toggle: @MainActor () -> Void

        public init(shown: PinchMotion.Side?, beside: CGRect, over: CGRect, start: PinchStart,
                    toggle: @escaping @MainActor () -> Void) {
            self.shown = shown; self.beside = beside; self.over = over; self.start = start; self.toggle = toggle
        }

        /// Where both fingers must come down for a pinch to take it, in the viewer area's space: its whole plate where it
        /// is drawn (no grab band reaches into it: its divider lies in the gap beside it); nil while it is not drawn.
        var pinchable: CGRect? { shown.map { $0 == .alone ? over : beside } }
    }

    /// A grid plate's rect less its edges, where both fingers must come down for a pinch to take it: a finger at an
    /// edge may be on the grab band of the gap beside it (`touchTarget` wide, centred on a gap `gap` wide).
    nonisolated static func inner(_ r: CGRect, gap: Double) -> CGRect {
        let edge = max(0, (Double(DesignTokens.Layout.touchTarget) - gap) / 2)
        return r.insetBy(dx: edge, dy: edge)
    }

    enum Area {
        case grid(Grid)
        case viewer(Viewer)
    }
}

extension View {
    /// The grid's plates for a pinch to find (`PlatePinch`; iPad).
    @MainActor func platePinchGrid(_ grid: @autoclosure () -> PlatePinch.Grid) -> some View {
        #if os(iOS)
        return background(PinchAreaProbe(area: .grid(grid())))
        #else
        return self
        #endif
    }

    /// Where the file viewer is, for a pinch to find it (`PlatePinch`; iPad).
    @MainActor public func viewerPinchArea(_ viewer: @autoclosure () -> PlatePinch.Viewer) -> some View {
        #if os(iOS)
        return background(PinchAreaProbe(area: .viewer(viewer())))
        #else
        return self
        #endif
    }

    /// The file viewer's plate while a pinch moves it: `frame` is this view's frame in the viewer area,
    /// `plate` the plate's inside it (inset by its padding over the panes).
    public func pinchedViewer(frame: CGRect, plate: CGRect) -> some View {
        modifier(PinchedViewer(frame: frame, plate: plate))
    }

    /// The panes beside the file viewer: they fade back while a pinch takes the viewer over them.
    public func fadesUnderPinchedViewer() -> some View {
        modifier(ViewerPinchFade())
    }
}

// MARK: - Effects

/// A plate of the grid, laid out at `frame` (in the grid's space) or, while a pinch moves it and its content
/// lays out live, at the pinch's rect: `content` is the plate at the size it is laid out at. While a pinch
/// moves a plate of its tab: the pinched one over the others, its ground at the pinch's rect and content
/// that does not lay out live where it is laid out (scaled down to fit while it shrinks); the others
/// fading back. Applied to every plate whatever happens, so no plate's content is ever made anew by a
/// pinch (a terminal keeps the keyboard).
struct PinchedPlate<Content: View>: View {
    let tabId: String
    let paneId: String
    /// Where the plate is laid out (as drawn), in the grid's space.
    let frame: CGRect
    let focused: Bool
    /// Its content lays out for any size at once (a chat drawn by ZeroKit).
    let live: Bool
    @ViewBuilder let content: (CGSize) -> Content

    var body: some View {
        let look = PlatePinch.shared.look(of: .pane(tab: tabId, pane: paneId), frame: frame, live: live)
        let r = look.frame
        content(r.size)
            .frame(width: max(0, r.width), height: max(0, r.height))
            .scaleEffect(look.scale, anchor: look.anchor)
            .background(alignment: .topLeading) {
                if let g = look.ground {
                    PlateGlass(focused: focused)
                        .frame(width: g.width, height: g.height)
                        .offset(x: g.minX, y: g.minY)
                }
            }
            .overlay { if let t = look.refusal { RefusalCapsule(text: t).fixedSize() } }
            .opacity(look.opacity)
            // Inside the offset: the recorded frame includes it.
            .debugFrame("plate:\(paneId)")
            .offset(x: r.minX, y: r.minY)
            .zIndex(look.z)
    }
}

/// A plate's glass under the content layer while a pinch moves a plate of its tab: the pinched one's
/// is drawn with it (`PinchedPlate`), the others' fade back.
struct PinchedGlass: ViewModifier {
    let tabId: String
    let paneId: String

    func body(content: Content) -> some View {
        let look = PlatePinch.shared.look(of: .pane(tab: tabId, pane: paneId), frame: .zero)
        content
            .scaleEffect(look.ground == nil ? look.scale : 1)
            .opacity(look.ground == nil ? look.opacity : 0)
    }
}

/// The file viewer while a pinch moves it (`pinchedViewer`): its ground and outline at the pinch's
/// rect, its page where it is laid out (scaled down to fit while it shrinks).
private struct PinchedViewer: ViewModifier {
    let frame: CGRect
    let plate: CGRect
    @Environment(\.theme) private var theme

    func body(content: Content) -> some View {
        let look = PlatePinch.shared.look(of: .viewer, frame: frame, plate: plate)
        let shape = RoundedRectangle(cornerRadius: DesignTokens.Radius.plate)
        content
            .scaleEffect(look.scale, anchor: look.anchor)
            .background(alignment: .topLeading) {
                if let g = look.ground {
                    shape.fill(theme.color(.nativeCanvas)).frame(width: g.width, height: g.height).offset(x: g.minX, y: g.minY)
                }
            }
            .overlay(alignment: .topLeading) {
                if let g = look.ground {
                    shape.strokeBorder(theme.color(.nativeSeparator), lineWidth: DesignTokens.Layout.macSeparator)
                        .frame(width: g.width, height: g.height).offset(x: g.minX, y: g.minY)
                        .allowsHitTesting(false)
                }
            }
            .overlay { if let r = look.refusal { RefusalCapsule(text: r).fixedSize() } }
            .zIndex(look.z)
    }
}

private struct ViewerPinchFade: ViewModifier {
    func body(content: Content) -> some View {
        content.opacity(PlatePinch.shared.fadeUnderViewer())
    }
}

#if os(iOS)
// MARK: - The recognizer

extension PlatePinch {
    /// What a pinch acts on, found when two fingers begin to pinch.
    struct Candidate {
        let pinched: Pinched
        let resists: String?
        /// Its content lays out live: it is drawn at the pinch's rect, and the change needs no cross-fade.
        var live = false
        /// Makes the change.
        let commit: @MainActor () -> Commit
        /// The plate's area (the grid, the viewer area): its picture cross-fades into the change.
        weak var area: UIView?
    }

    enum Commit {
        /// Shown at once (Herdr's zoom too: `AppModel.toggleMaximize`).
        case done
        /// It can no longer be made (Maximize became disabled meanwhile).
        case refused
    }

    final class AreaBox {
        weak var view: UIView?
        var area: Area
        init(view: UIView, area: Area) { self.view = view; self.area = area }
    }

    func register(_ area: Area, on view: UIView) {
        if let box = areas[ObjectIdentifier(view)] { box.area = area } else { areas[ObjectIdentifier(view)] = AreaBox(view: view, area: area) }
    }

    func unregister(_ view: UIView) {
        areas[ObjectIdentifier(view)] = nil
        areas = areas.filter { $0.value.view != nil }
    }

    /// A passing panel over the plates (it holds a `KeyHolder`): no pinch reaches a plate while it is in a window.
    public func cover(_ view: UIView) { covers.add(view) }

    private var covered: Bool { covers.allObjects.contains { $0.window != nil } }

    func install(on window: UIWindow) {
        guard !windows.contains(window) else { return }
        let g = PlatePinchRecognizer(target: PinchHandler.shared, action: #selector(PinchHandler.pinched(_:)))
        g.allowedTouchTypes = [NSNumber(value: UITouch.TouchType.direct.rawValue)]
        g.cancelsTouchesInView = true
        g.delaysTouchesBegan = false
        g.delaysTouchesEnded = false
        g.delegate = PinchHandler.shared
        window.addGestureRecognizer(g)
        windows.add(window)
    }

    /// Two fingers began to pinch: whether they are on one plate that takes it (kept for `.began`).
    func shouldBegin(_ g: UIGestureRecognizer) -> Bool {
        pending = nil
        guard let g = g as? PlatePinchRecognizer, let window = g.view as? UIWindow, g.numberOfTouches == 2, g.downs.count == 2,
              Double(g.firstMoved) <= CapsuleSwipe.lockDistance, TouchLift.shared.carried == nil, !covered,
              let c = candidate(g.downs, in: window)
        else { return false }
        // One pinch at a time: another plate's spring or hold first ends; this plate's hold is not caught.
        if case .holding = motion.phase { return false }
        if !motion.isIdle, current?.pinched.target != c.pinched.target { return false }
        pending = c
        return true
    }

    func handle(_ g: PlatePinchRecognizer) {
        switch g.state {
        case .began:
            begin(g)
        case .changed:
            guard motion.phase == .tracking else { return }
            motion.change(scale: Double(g.scale))
            publish()
        case .ended:
            guard motion.phase == .tracking, let c = current else { return }
            let to = motion.end(scale: Double(g.scale), scaleVelocity: Double(g.velocity))
            if to != c.pinched.start { PlateMotion.tick() }
            refusalEnds()
            run()
        case .cancelled, .failed:
            guard motion.phase == .tracking else { return }
            motion.cancel()
            refusalEnds()
            run()
        default:
            break
        }
    }

    private func begin(_ g: PlatePinchRecognizer) {
        guard let c = pending else { return }
        pending = nil
        stopOthers(g)
        link.stop()
        // A pinch on the plate whose spring runs catches it: the pinch's start and rects stay.
        if !(motion.settling && current?.pinched.target == c.pinched.target) { current = c }
        guard let c = current else { return }
        let p = c.pinched
        motion.reduceMotion = UIAccessibility.isReduceMotionEnabled
        motion.begin(start: p.start,
                     travel: PinchMotion.travel(from: (Double(p.layout.width), Double(p.layout.height)),
                                                to: (Double(p.alone.width), Double(p.alone.height))),
                     resists: c.resists != nil)
        motion.change(scale: Double(g.scale))
        var t = Transaction()
        t.disablesAnimations = true
        withTransaction(t) {
            if pinched != p { pinched = p }
            if let r = c.resists {
                refusalTask?.cancel()
                refusal = Refusal(target: p.target, text: r)
            }
            publish()
        }
        if c.resists != nil { UINotificationFeedbackGenerator().notificationOccurred(.error) }
    }

    private func publish() {
        let p = motion.progress
        if progress != p { progress = p }
    }

    /// The spring to where the release sent the plate (with Reduce Motion: there at once).
    private func run() {
        if motion.reduceMotion {
            var n = 0
            while motion.settling, n < 4 {
                if let side = motion.step(dt: 0) { arrived(side) }
                n += 1
            }
            publish()
            return
        }
        publish()
        link.start { [weak self] dt in self?.frame(dt) ?? true }
    }

    private func frame(_ dt: Double) -> Bool {
        if let side = motion.step(dt: dt) { arrived(side) }
        publish()
        // A change refused at arrival sends the plate back on the same link.
        return !motion.settling
    }

    /// The spring arrived at `side`: back where the pinch began (nothing changes), or at the other side,
    /// where the change is made in the same update that draws the plates from it.
    private func arrived(_ side: PinchMotion.Side) {
        guard let c = current, side != c.pinched.start else { return clear() }
        // Content laid out at the pinch's rect is drawn where the change draws it: nothing to fade from.
        let fade = c.live && !motion.reduceMotion ? nil : Self.picture(of: c.area)
        var outcome = Commit.done
        var t = Transaction()
        t.disablesAnimations = true
        withTransaction(t) {
            outcome = c.commit()
            switch outcome {
            case .done:
                pinched = nil
            case .refused:
                motion.hold(at: side)
            }
        }
        switch outcome {
        case .done:
            Self.fade(fade, duration: motion.reduceMotion ? Self.reduceMotionFade : Self.changeFade)
            current = nil
        case .refused:
            fade?.removeFromSuperview()
            motion.fail()
        }
    }

    private func clear() {
        current = nil
        if !motion.isIdle { motion.reset() }
        var t = Transaction()
        t.disablesAnimations = true
        withTransaction(t) { if pinched != nil { pinched = nil } }
    }

    private func refusalEnds() {
        guard refusal != nil else { return }
        refusalTask?.cancel()
        refusalTask = Task { [weak self] in
            try? await Task.sleep(for: .seconds(Self.refusalLinger))
            guard let self, !Task.isCancelled else { return }
            self.refusal = nil
        }
    }

    /// The area as it looks now, laid over it in the window (it fades into the change).
    private static func picture(of area: UIView?) -> UIView? {
        guard let area, let window = area.window else { return nil }
        var root: UIView = area
        while let up = root.superview, !(up is UIWindow) { root = up }
        let rect = area.convert(area.bounds, to: root)
        guard let snap = root.resizableSnapshotView(from: rect, afterScreenUpdates: false, withCapInsets: .zero) else { return nil }
        snap.frame = root.convert(rect, to: window)
        snap.isUserInteractionEnabled = false
        window.addSubview(snap)
        return snap
    }

    private static func fade(_ view: UIView?, duration: Double) {
        guard let view else { return }
        UIView.animate(withDuration: duration, delay: 0, options: [.curveEaseOut, .allowUserInteraction]) {
            view.alpha = 0
        } completion: { _ in
            view.removeFromSuperview()
        }
    }

    /// The pans under the two fingers (a page's or a terminal's scroll, the window's own) stop: the
    /// pinch has the touches now.
    private func stopOthers(_ g: PlatePinchRecognizer) {
        var seen = Set<ObjectIdentifier>()
        for down in g.downs {
            for v in down.views {
                for r in v.gestureRecognizers ?? [] where r !== g && r is UIPanGestureRecognizer && seen.insert(ObjectIdentifier(r)).inserted {
                    r.isEnabled = false
                    r.isEnabled = true
                }
            }
        }
    }

    // MARK: Finding the plate

    /// The plate both fingers came down on, if a pinch acts on it.
    private func candidate(_ downs: [PlatePinchRecognizer.Down], in window: UIWindow) -> Candidate? {
        // During the spring the plate it moves is drawn over the others where the spring has it: a pinch there catches it.
        if motion.settling, let c = current, let area = c.area, area.window === window, holds(downs, area) {
            let r = c.pinched.rect(at: motion.progress)
            if downs.allSatisfy({ r.contains(area.convert($0.at, from: nil)) }) { return c }
        }
        let boxes = areas.values.filter { $0.view?.window === window }
        // The viewer first: over the panes it covers them, and beside them it is a plate of its own.
        let viewerOver = boxes.contains { if case .viewer(let v) = $0.area { return v.shown == .alone }; return false }
        for box in boxes {
            guard case .viewer(let v) = box.area, let view = box.view, holds(downs, view) else { continue }
            if let c = viewerCandidate(v, view: view, downs: downs) { return c }
        }
        guard !viewerOver else { return nil }
        for box in boxes {
            guard case .grid(let g) = box.area, let view = box.view, holds(downs, view) else { continue }
            if let c = gridCandidate(g, view: view, downs: downs) { return c }
        }
        return nil
    }


    /// Both fingers came down on views of the window's content that holds `area` (not a sheet, a popover
    /// or a menu over it).
    private func holds(_ downs: [PlatePinchRecognizer.Down], _ area: UIView) -> Bool {
        var root: UIView = area
        while let up = root.superview, !(up is UIWindow) { root = up }
        return downs.allSatisfy { $0.views.contains { $0 === root } }
    }

    private func gridCandidate(_ g: Grid, view: UIView, downs: [PlatePinchRecognizer.Down]) -> Candidate? {
        let points = downs.map { view.convert($0.at, from: nil) }
        guard let model = g.model,
              let plate = g.drawn.first(where: { p in
                  let r = Self.inner(CGRect(p.rect), gap: g.gap)
                  return !p.folded && points.allSatisfy { r.contains($0) }
              }),
              let tab = model.catalog.catalog(g.machineId)?.tab(g.tabId)
        else { return nil }
        let m = g.machineId, id = plate.id, tabId = g.tabId
        let how = PinchStart(model.canMaximize(m, id))
        guard how != .ignored else { return nil }
        let start: PinchMotion.Side = model.shownAlone(in: tab) == id ? .alone : .layout
        let drawn = CGRect(plate.rect)
        // The far end as it will be drawn: the plate focused (the change focuses it, as the double tap does).
        let layout = start == .layout ? drawn : (g.drawnRect(id, among: g.layout) ?? drawn)
        let alone = start == .alone ? drawn : (g.drawnRect(id, among: [PaneGeometry.Plate(id: id, rect: g.area)]) ?? CGRect(g.area))
        var resists: String?
        if case .resists(let r) = how { resists = r }
        return Candidate(
            pinched: Pinched(target: .pane(tab: tabId, pane: id), start: start, layout: layout, alone: alone),
            resists: resists,
            live: g.live.contains(id),
            commit: { [weak model] in
                guard let model, model.canMaximize(m, id).isEnabled else { return .refused }
                model.window.focusPane(id, in: tabId)
                model.focusArea = .panes
                model.toggleMaximize(m, id)
                return .done
            },
            area: view)
    }

    private func viewerCandidate(_ v: Viewer, view: UIView, downs: [PlatePinchRecognizer.Down]) -> Candidate? {
        guard let start = v.shown, v.start != .ignored, let r = v.pinchable else { return nil }
        let points = downs.map { view.convert($0.at, from: nil) }
        guard points.allSatisfy({ r.contains($0) }) else { return nil }
        var resists: String?
        if case .resists(let text) = v.start { resists = text }
        let toggle = v.toggle
        return Candidate(
            pinched: Pinched(target: .viewer, start: start, layout: v.beside, alone: v.over),
            resists: resists,
            commit: { toggle(); return .done },
            area: view)
    }
}

/// A pinch that remembers where each finger came down (the window's space), on which views, and how far
/// the first one moved before the second came down.
final class PlatePinchRecognizer: UIPinchGestureRecognizer {
    struct Down {
        let touch: UITouch
        let at: CGPoint
        /// The view under the finger when it came down and its superviews, the window left out. Found by
        /// hit-testing the window: a view that takes one touch at a time (`isMultipleTouchEnabled` false,
        /// a page's content, a terminal) is not the view of a second finger on it, which then has none.
        let views: [UIView]
    }

    private(set) var downs: [Down] = []
    private(set) var firstMoved: CGFloat = 0

    override func touchesBegan(_ touches: Set<UITouch>, with event: UIEvent) {
        for t in touches {
            var views: [UIView] = []
            var v = t.view ?? view?.hitTest(t.location(in: view), with: event)
            while let x = v, !(x is UIWindow) { views.append(x); v = x.superview }
            downs.append(Down(touch: t, at: t.location(in: nil), views: views))
        }
        super.touchesBegan(touches, with: event)
    }



    override func touchesMoved(_ touches: Set<UITouch>, with event: UIEvent) {
        if downs.count == 1, let first = downs.first, touches.contains(first.touch) {
            let p = first.touch.location(in: nil)
            firstMoved = max(firstMoved, hypot(p.x - first.at.x, p.y - first.at.y))
        }
        super.touchesMoved(touches, with: event)
    }

    override func reset() {
        super.reset()
        downs = []
        firstMoved = 0
    }
}

/// The recognizer's target and delegate (`PlatePinch` itself is not an NSObject).
@MainActor private final class PinchHandler: NSObject, UIGestureRecognizerDelegate {
    static let shared = PinchHandler()

    @objc func pinched(_ g: PlatePinchRecognizer) { PlatePinch.shared.handle(g) }

    func gestureRecognizerShouldBegin(_ g: UIGestureRecognizer) -> Bool { PlatePinch.shared.shouldBegin(g) }

    func gestureRecognizer(_ g: UIGestureRecognizer, shouldRecognizeSimultaneouslyWith other: UIGestureRecognizer) -> Bool { true }
}

/// Registers its area with `PlatePinch` and puts the recognizer on its window.
private struct PinchAreaProbe: UIViewRepresentable {
    let area: PlatePinch.Area

    final class Probe: UIView {
        override func didMoveToWindow() {
            super.didMoveToWindow()
            if let window { PlatePinch.shared.install(on: window) }
        }
    }

    func makeUIView(context: Context) -> Probe {
        let v = Probe()
        v.isUserInteractionEnabled = false
        return v
    }

    func updateUIView(_ v: Probe, context: Context) { PlatePinch.shared.register(area, on: v) }

    static func dismantleUIView(_ v: Probe, coordinator: ()) { PlatePinch.shared.unregister(v) }
}
#endif
