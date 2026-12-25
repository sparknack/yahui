import DesignSystem
import SwiftUI

/// The selection capsule (01.08 › Selection capsule): one Liquid Glass capsule laid in the
/// sidebar list's scroll content under the selected row, tinted with the selection colour. It is
/// one view with one `glassEffectID` inside a `GlassEffectContainer`; when the selection moves
/// to another row of the same list the capsule lifts, travels on a spring and settles there.
/// With Reduce Motion it fades out at the old row and in at the new. A list change (filter,
/// search) or a row that comes back into view places it without travel. Mac and iPad alike.
///
/// The hover capsule (01.08 › Hover capsule): the same shape, lighter, under the line the pointer
/// is over, laid under the selection capsule. One per line: it fades in and out where it is and
/// never travels.

/// The selected row's bounds, published by the row for the capsule (`anchorPreference`).
struct SidebarSelectionAnchor {
    let rowId: String
    let bounds: Anchor<CGRect>
    var pressed = false
}

struct SidebarSelectionAnchorKey: PreferenceKey {
    static var defaultValue: SidebarSelectionAnchor? { nil }
    static func reduce(value: inout SidebarSelectionAnchor?, nextValue: () -> SidebarSelectionAnchor?) {
        if value?.pressed == true { return }
        if let next = nextValue(), value == nil || next.pressed { value = next }
    }
}

/// Where the capsule is: the selected row and the capsule's frame in the list's space.
struct SidebarSelectionTarget: Equatable {
    var rowId: String
    var frame: CGRect
}

enum SidebarSelectionGeometry {
    /// The capsule's frame for a row whose frame is `row`, in a list `listWidth` wide: the list's
    /// width minus `inset` on both sides at every depth (the indent moves the row's content, not
    /// the capsule), the row's own top and height.
    static func frame(row: CGRect, listWidth: CGFloat, inset: CGFloat = SidebarMetrics.listInset) -> CGRect {
        CGRect(x: inset, y: row.minY, width: max(0, listWidth - 2 * inset), height: row.height)
    }
}

/// The capsule's scale and shadow at one moment (keyframe values).
struct SidebarSelectionPose: Equatable, Sendable {
    var scale: CGFloat
    var shadowRadius: CGFloat
    var shadowY: CGFloat

    init(scale: CGFloat, shadow: ShadowToken) {
        self.scale = scale
        shadowRadius = shadow.style.radius
        shadowY = shadow.style.y
    }

    static let rest = SidebarSelectionPose(scale: 1, shadow: .sidebarSelection)
}

/// How the capsule follows a change of the selected row and its motion.
enum SidebarSelectionMotion {
    enum Move: Equatable, Sendable {
        /// Nothing to redraw.
        case none
        /// No selected row in the list (or it is out of the lazy list's loaded rows): no capsule.
        case hide
        /// Straight to the new frame, no animation.
        case place
        /// Lift, travel on a spring, settle.
        case travel
        /// Reduce Motion: fade out at the old row, in at the new.
        case fade
        /// Held lifted (a pending workspace switch): to the new frame on the travel's spring, no lift or settle of its own.
        case glide
    }

    /// The capsule drawn at `shown` and the selected row now at `target`. `sameList` is false when
    /// the list itself changed (filter, search) since the capsule was placed. `held`: the capsule is held lifted, or
    /// was until now (a pending workspace switch, `WorkspaceStepping`): it glides, and with Reduce Motion it is simply
    /// on the new row.
    static func move(from shown: SidebarSelectionTarget?, to target: SidebarSelectionTarget?,
                     sameList: Bool, reduceMotion: Bool, held: Bool = false) -> Move {
        guard let target else { return shown == nil ? .none : .hide }
        guard let shown else { return .place }
        if shown == target { return .none }
        guard shown.rowId != target.rowId, sameList else { return .place }
        if held { return reduceMotion ? .place : .glide }
        return reduceMotion ? .fade : .travel
    }

    struct Phase: Equatable, Sendable {
        enum Kind: Equatable, Sendable { case lift, travel, settle, fadeOut, fadeIn }
        let kind: Kind
        let duration: TimeInterval
        /// The pose and opacity at the phase's end.
        let pose: SidebarSelectionPose
        let opacity: Double
    }

    /// Scale 1.03 and the deeper shadow.
    static let lift = Phase(kind: .lift, duration: DesignTokens.Motion.selectionLift,
                            pose: SidebarSelectionPose(scale: 1.03, shadow: .sidebarSelectionLifted), opacity: 1)
    /// The spring from the old row to the new; the lift is held while it runs.
    static let travel = Phase(kind: .travel, duration: DesignTokens.Motion.selectionTravel,
                              pose: SidebarSelectionPose(scale: 1.03, shadow: .sidebarSelectionLifted), opacity: 1)
    /// Back to scale 1 and the rest shadow.
    static let settle = Phase(kind: .settle, duration: DesignTokens.Motion.selectionSettle, pose: .rest, opacity: 1)
    static let fadeOut = Phase(kind: .fadeOut, duration: DesignTokens.Motion.selectionFade, pose: .rest, opacity: 0)
    static let fadeIn = Phase(kind: .fadeIn, duration: DesignTokens.Motion.selectionFade, pose: .rest, opacity: 1)

    /// The phases a move runs, in order.
    static func phases(_ move: Move) -> [Phase] {
        switch move {
        case .travel: [lift, travel, settle]
        case .fade: [fadeOut, fadeIn]
        case .none, .hide, .place, .glide: []
        }
    }

    /// On Mac, start moving as the capsule lifts so a click gets immediate feedback.
    static var travelAnimation: Animation {
        #if os(macOS)
        .spring(duration: travel.duration, bounce: 0.15)
        #else
        .spring(duration: travel.duration, bounce: 0.15).delay(lift.duration)
        #endif
    }
}

/// The capsule itself, laid under the list's rows (`backgroundPreferenceValue`) in the list's
/// space. `listKey` names the list shown (filter and search): a change of it places the capsule
/// without travel. `lifted`: a workspace switch is pending (`WorkspaceStepping`): the capsule is held raised (the
/// lift's scale and shadow) on the pending row and comes down when the switch is made or cancelled.
struct SidebarSelectionCapsule: View {
    let target: SidebarSelectionTarget?
    let listKey: String
    var lifted = false

    private struct Input: Equatable {
        var target: SidebarSelectionTarget?
        var listKey: String
        var lifted: Bool
    }

    /// Where the capsule is drawn (it trails `target` while it moves).
    @State private var shown: SidebarSelectionTarget?
    /// The latest target, for the second half of a fade.
    @State private var latest: SidebarSelectionTarget?
    @State private var opacity: Double = 1
    /// Bumped once per travel: runs the lift and settle keyframes.
    @State private var travels = 0
    /// Bumped once per Reduce Motion fade: a fade's second half runs only if no later one began.
    @State private var fades = 0
    /// Held raised (`lifted`), drawn over the keyframes' rest pose.
    @State private var held = false
    @Namespace private var glass
    @Environment(\.theme) private var theme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    static let glassID = "sidebar-selection"

    var body: some View {
        let shadowColor = theme.color(ShadowToken.sidebarSelection.style.color)
        ZStack(alignment: .topLeading) {
            if let shown {
                GlassEffectContainer {
                    Color.clear
                        .frame(width: shown.frame.width, height: shown.frame.height)
                        .yahuiSurface(.sidebarSelection, in: Capsule())
                        .glassEffectID(Self.glassID, in: glass)
                }
                .keyframeAnimator(initialValue: SidebarSelectionPose.rest, trigger: travels) { content, pose in
                    content
                        .scaleEffect(pose.scale)
                        .shadow(color: shadowColor, radius: pose.shadowRadius, x: 0, y: pose.shadowY)
                } keyframes: { _ in
                    let (lift, travel, settle) = (SidebarSelectionMotion.lift, SidebarSelectionMotion.travel, SidebarSelectionMotion.settle)
                    KeyframeTrack(\.scale) {
                        CubicKeyframe(lift.pose.scale, duration: lift.duration)
                        LinearKeyframe(travel.pose.scale, duration: travel.duration)
                        CubicKeyframe(settle.pose.scale, duration: settle.duration)
                    }
                    KeyframeTrack(\.shadowRadius) {
                        CubicKeyframe(lift.pose.shadowRadius, duration: lift.duration)
                        LinearKeyframe(travel.pose.shadowRadius, duration: travel.duration)
                        CubicKeyframe(settle.pose.shadowRadius, duration: settle.duration)
                    }
                    KeyframeTrack(\.shadowY) {
                        CubicKeyframe(lift.pose.shadowY, duration: lift.duration)
                        LinearKeyframe(travel.pose.shadowY, duration: travel.duration)
                        CubicKeyframe(settle.pose.shadowY, duration: settle.duration)
                    }
                }
                .scaleEffect(held ? SidebarSelectionMotion.lift.pose.scale : 1)
                .shadow(color: held ? shadowColor : .clear, radius: SidebarSelectionMotion.lift.pose.shadowRadius, x: 0,
                        y: SidebarSelectionMotion.lift.pose.shadowY)
                // Inside the offset: the frame recorded is where the capsule is drawn.
                .debugFrame("sidebar-selection-capsule")
                .opacity(opacity)
                .offset(x: shown.frame.minX, y: shown.frame.minY)
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .allowsHitTesting(false)
        .accessibilityHidden(true)
        .onChange(of: Input(target: target, listKey: listKey, lifted: lifted), initial: true) { old, new in
            follow(new.target, sameList: old.listKey == new.listKey, lifted: new.lifted)
        }
    }

    private func follow(_ target: SidebarSelectionTarget?, sameList: Bool, lifted: Bool) {
        latest = target
        let move = SidebarSelectionMotion.move(from: shown, to: target, sameList: sameList, reduceMotion: reduceMotion,
                                               held: lifted || held)
        if lifted != held {
            let phase = lifted ? SidebarSelectionMotion.lift : SidebarSelectionMotion.settle
            if reduceMotion { withoutAnimation { held = lifted } } else {
                withAnimation(.timingCurve(DesignTokens.Easing.easeStandard, duration: phase.duration)) { held = lifted }
            }
        }
        switch move {
        case .none:
            break
        case .glide:
            opacity = 1
            withAnimation(SidebarSelectionMotion.travelAnimation) { shown = target }
        case .hide, .place:
            withoutAnimation { shown = target; opacity = 1 }
        case .travel:
            opacity = 1
            travels &+= 1
            withAnimation(SidebarSelectionMotion.travelAnimation) { shown = target }
        case .fade:
            let (out, back) = (SidebarSelectionMotion.fadeOut, SidebarSelectionMotion.fadeIn)
            fades &+= 1
            let fade = fades
            withAnimation(.timingCurve(DesignTokens.Easing.easeExit, duration: out.duration)) { opacity = out.opacity }
            Task { @MainActor in
                try? await Task.sleep(for: .seconds(out.duration))
                // A later fade (or a placement) took over.
                guard fade == fades, opacity == out.opacity else { return }
                withoutAnimation { shown = latest }
                withAnimation(.timingCurve(DesignTokens.Easing.easeEnter, duration: back.duration)) { opacity = back.opacity }
            }
        }
    }

    private func withoutAnimation(_ body: () -> Void) {
        var t = Transaction()
        t.disablesAnimations = true
        withTransaction(t, body)
    }
}

// MARK: - Hover capsule

/// The line the pointer is over, published by the line for the hover capsule (`anchorPreference`).
struct SidebarHoverAnchor {
    /// The line's id in the list (`SidebarItem.id`).
    let lineId: String
    let bounds: Anchor<CGRect>
    /// The line shows the selected row: the selection capsule is under it.
    let selected: Bool
}

struct SidebarHoverAnchorKey: PreferenceKey {
    static var defaultValue: SidebarHoverAnchor? { nil }
    static func reduce(value: inout SidebarHoverAnchor?, nextValue: () -> SidebarHoverAnchor?) {
        value = value ?? nextValue()
    }
}

enum SidebarHoverRule {
    /// The hover capsule under the line the pointer is over: the selection capsule's frame for its
    /// row (`SidebarSelectionGeometry`), keyed by the line. None on the selected row, none while
    /// `held` (a drag in flight, a menu open).
    static func target(line: String, row: CGRect, listWidth: CGFloat, selected: Bool, held: Bool) -> SidebarSelectionTarget? {
        guard !selected, !held else { return nil }
        return SidebarSelectionTarget(rowId: line, frame: SidebarSelectionGeometry.frame(row: row, listWidth: listWidth))
    }

    /// Its fade in and out: `dur-fast`; none with Reduce Motion.
    static func fade(reduceMotion: Bool) -> Animation? {
        reduceMotion ? nil : .timingCurve(DesignTokens.Easing.easeStandard, duration: DesignTokens.Motion.durFast)
    }
}

/// A pointer drag as the application's mouse events show it (the Mac): a press, then moves with
/// the button held past `slop` (a click that shakes is no drag), until the release or a move with
/// no button held (a system drag, a row dragged, takes its release from the app's events).
struct SidebarPointerDrag: Equatable, Sendable {
    enum Event: Equatable, Sendable {
        /// The button went down at the point (the window's space).
        case down(CGPoint)
        /// The pointer moved with the button held.
        case dragged(CGPoint)
        /// The button went up.
        case up
        /// The pointer moved with no button held.
        case moved
    }

    static let slop: CGFloat = 3

    private(set) var dragging = false
    private var downAt: CGPoint?

    mutating func take(_ event: Event) {
        switch event {
        case .down(let p):
            downAt = p
            dragging = false
        case .dragged(let p):
            guard !dragging else { return }
            // Pressed before the events were watched: a drag already.
            guard let start = downAt else { dragging = true; return }
            let (dx, dy) = (p.x - start.x, p.y - start.y)
            dragging = dx * dx + dy * dy >= Self.slop * Self.slop
        case .up, .moved:
            downAt = nil
            dragging = false
        }
    }
}

/// The hover capsule, laid under the list's rows and the selection capsule, in the list's space.
/// Its identity is the line's: moving to another line fades this one out where it is and the
/// next one in (each in its own `GlassEffectContainer`, so two side by side never merge).
struct SidebarHoverCapsule: View {
    /// The line the pointer is over, its row's frame in the list.
    struct Line: Equatable {
        var id: String
        var row: CGRect
        var selected: Bool
    }

    let line: Line?
    let listWidth: CGFloat
    let hover: SidebarHover
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        let target = line.flatMap {
            SidebarHoverRule.target(line: $0.id, row: $0.row, listWidth: listWidth, selected: $0.selected, held: hover.held)
        }
        ZStack(alignment: .topLeading) {
            if let target {
                GlassEffectContainer {
                    Color.clear
                        .frame(width: target.frame.width, height: target.frame.height)
                        .yahuiSurface(.sidebarHover, in: Capsule())
                }
                .offset(x: target.frame.minX, y: target.frame.minY)
                .debugFrame("sidebar-hover-capsule")
                .id(target.rowId)
                .transition(.opacity)
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .animation(SidebarHoverRule.fade(reduceMotion: reduceMotion), value: target?.rowId)
        .allowsHitTesting(false)
        .accessibilityHidden(true)
    }
}
