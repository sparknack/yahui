import SwiftUI
#if os(iOS)
import AppState
import DesignSystem
import SharedUI
import UIKit
#endif

// Touch (iPad at regular width, the iPhone Duo laid flat): the window's sidebar is a glass card Yahui
// draws at the window's left edge (`TouchSidebarColumns`), holding the app's own Home
// (`MainWindow(shell:touchSidebar:)`), not the Mac sidebar. Beside the plates or over them by the
// window's width (`SidebarFit`); its button is at the start of the tab row.

private struct SidebarOverlaysKey: EnvironmentKey { static let defaultValue = false }

extension EnvironmentValues {
    /// The sidebar lies over the plates (a window too narrow for a plate beside it) instead of
    /// beside them: a workspace picked in it closes it.
    public var sidebarOverlays: Bool {
        get { self[SidebarOverlaysKey.self] }
        set { self[SidebarOverlaysKey.self] = newValue }
    }
}

#if os(iOS)
/// Touch: where a panel at one of the window's side edges is on screen: `PanelMotion` run on a
/// display link (a touch that catches the spring needs the position on screen, which a SwiftUI
/// animation does not tell). The views read `shown` only in small modifiers, so a frame moves them
/// without asking for new bodies.
@MainActor @Observable final class EdgePanelSlide {
    /// The window edge the panel comes from.
    let edge: HorizontalEdge
    /// How far the panel moves between hidden and in place: its width and its inset from the edge.
    private(set) var travel: CGFloat

    /// How much of the panel is on screen: 0 hidden, 1 in place (a little more while pulled past it).
    private(set) var shown: CGFloat = 0
    /// The panel is in the window: some of it shows, a finger moves it, or the spring runs.
    private(set) var present = false
    /// A finger moves it, or the spring runs.
    private(set) var moving = false

    @ObservationIgnored private var motion: PanelMotion
    @ObservationIgnored private var link: CADisplayLink?
    @ObservationIgnored private var lastFrame: CFTimeInterval = 0

    init(edge: HorizontalEdge, travel: CGFloat) {
        self.edge = edge
        self.travel = travel
        motion = PanelMotion(travel: Double(travel))
    }

    var dragging: Bool { motion.dragging }

    /// The panel has another width (the sidebar card beside a fold that divides the window): it stays as far in.
    func travels(_ t: CGFloat) {
        guard t != travel else { return }
        travel = t
        motion.travels(Double(t))
        publish()
    }
    /// Reduce Motion: the panel fades instead of sliding and goes to rest at once.
    var reduceMotion: Bool {
        get { motion.reduceMotion }
        set { motion.reduceMotion = newValue }
    }

    /// A finger came down: a running spring stops where it is.
    func begin() {
        stopLink()
        motion.begin()
        publish()
    }

    /// The finger moved `dx` points since it came down (negative: to the left).
    func change(_ dx: CGFloat) {
        motion.change(Double(edge == .trailing ? dx : -dx))
        publish()
    }

    /// The finger lifted at `velocity` (points per second, negative to the left); returns whether
    /// the panel settles in place.
    func end(velocity: CGFloat) -> Bool {
        let open = motion.end(velocity: Double(edge == .trailing ? velocity : -velocity))
        run()
        return open
    }

    /// The model's visibility changed (a button, the menu, a shortcut, a commit): to rest there.
    func set(open: Bool, animated: Bool) {
        motion.set(open: open, animated: animated)
        run()
    }

    private func run() {
        if motion.settling {
            publish()
            startLink()
        } else if motion.reduceMotion {
            withAnimation(.easeInOut(duration: DesignTokens.Motion.durBase)) { publish() }
        } else {
            publish()
        }
    }

    private func publish() {
        let s = CGFloat(motion.shown)
        if shown != s { shown = s }
        let p = motion.shown > 0 || motion.dragging || motion.settling
        if present != p { present = p }
        let m = motion.dragging || motion.settling
        if moving != m { moving = m }
    }

    private func startLink() {
        stopLink()
        lastFrame = CACurrentMediaTime()
        let l = CADisplayLink(target: Proxy(self), selector: #selector(Proxy.frame(_:)))
        l.preferredFrameRateRange = CAFrameRateRange(minimum: 60, maximum: 120, preferred: 120)
        l.add(to: .main, forMode: .common)
        link = l
    }

    private func stopLink() {
        link?.invalidate()
        link = nil
    }

    fileprivate func frame(_ l: CADisplayLink) {
        let now = l.timestamp
        let dt = min(max(now - lastFrame, 1.0 / 240), 1.0 / 20)
        lastFrame = now
        if motion.step(dt: dt) { stopLink() }
        publish()
    }

    /// The display link holds its target strongly.
    @MainActor private final class Proxy: NSObject {
        weak var slide: EdgePanelSlide?
        init(_ s: EdgePanelSlide) { slide = s }
        @objc func frame(_ l: CADisplayLink) { slide?.frame(l) }
    }
}

/// Touch: the sidebar card's size.
enum TouchSidebar {
    static var width: CGFloat { DesignTokens.Layout.touchSidebarWidth }
    /// The room the card takes beside the plates: its width and its gap to the window's edge.
    static var travel: CGFloat { width + DesignTokens.Layout.macSidebarInset }
}

/// Touch: the window's detail (tab row, plates, inspector) and the sidebar card at its left edge.
///
/// The card is the plates' glass at their radius, `touch-sidebar-width` wide, the gap from the
/// window's top, left and bottom edges, so it ends where the plates and the inspector end. Beside
/// the plates (`SidebarPlacement.beside`) the detail gives up its room and follows the card as it
/// comes and goes; its size is reported once the card rests (`SidebarRoom`). Over the
/// plates the detail stays where it is, and the card has the deeper shadow and its transient exits:
/// a tap outside it, a swipe to the left that follows the finger, Esc and ⌘. with a hardware
/// keyboard, and a workspace picked in it (`sidebarOverlays`). While hidden, a swipe from the
/// window's left edge brings it in with the finger (`SidebarEdgeSwipe`).
struct TouchSidebarColumns<Detail: View>: View {
    let shell: Shell
    let sidebar: AnyView
    let slide: EdgePanelSlide
    let placement: SidebarPlacement?
    /// The card's width and the room it takes beside the plates: the usual ones, or a half of a window its fold
    /// divides (`SidebarHalves`).
    var cardWidth = TouchSidebar.width
    var room = TouchSidebar.travel
    @ViewBuilder let detail: () -> Detail
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        let model = shell.model
        let over = placement != .beside
        ZStack(alignment: .topLeading) {
            detail()
                .modifier(SidebarRoom(slide: slide, room: over ? 0 : room))
                .overlay {
                    if over && model.window.sidebarVisible {
                        // Not a second Hide Sidebar for VoiceOver: the card has the escape gesture.
                        Color.clear
                            .contentShape(Rectangle())
                            .onTapGesture { model.window.sidebarVisible = false }
                            .gesture(SidebarPan(opening: false, slide: slide) { open in
                                if !open { model.window.sidebarVisible = false }
                            })
                            .accessibilityHidden(true)
                            .debugFrame("sidebar-outside")
                    }
                }
            if slide.present {
                SidebarCard(shell: shell, sidebar: sidebar, slide: slide, over: over, width: cardWidth)
            }
        }
        .onChange(of: cardWidth, initial: true) { _, w in slide.travels(w + DesignTokens.Layout.macSidebarInset) }
        .onChange(of: reduceMotion, initial: true) { _, r in slide.reduceMotion = r }
        .onChange(of: model.window.sidebarVisible, initial: true) { old, v in slide.set(open: v, animated: old != v) }
    }
}

/// The detail beside the card: its room times how much of the card is in (`SidebarFit.inset`). Over
/// the plates the room is 0: nothing moves. While the card moves beside the plates (a finger, the
/// spring) the layout is held: the pane area's size is reported once the card is at rest.
private struct SidebarRoom: ViewModifier {
    let slide: EdgePanelSlide
    let room: CGFloat

    func body(content: Content) -> some View {
        content
            .padding(.leading, SidebarFit.inset(room: Double(room), shown: Double(slide.shown)))
            .holdsLayout(room > 0 && slide.moving)
    }
}

private struct SidebarCard: View {
    let shell: Shell
    let sidebar: AnyView
    let slide: EdgePanelSlide
    let over: Bool
    let width: CGFloat

    private typealias Layout = DesignTokens.Layout
    private var model: AppModel { shell.model }

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: DesignTokens.Radius.plate, style: .continuous)
        sidebar
            .environment(\.sidebarOverlays, over)
            .frame(width: width)
            .frame(maxHeight: .infinity)
            .clipShape(shape)
            .background { Color.clear.yahuiSurface(.plate, in: shape).yahuiShadow(over ? .toast : .plate) }
            // Esc and ⌘. (it holds the keyboard while it is open over the plates), and VoiceOver's escape gesture.
            .background {
                if over && model.window.sidebarVisible {
                    KeyHolder(title: L10n.t("menu.hideSidebar")) { model.window.sidebarVisible = false }
                        .frame(width: 1, height: 1)
                        .allowsHitTesting(false)
                        .accessibilityHidden(true)
                }
            }
            .gesture(SidebarPan(opening: false, enabled: over, slide: slide) { open in
                if !open { model.window.sidebarVisible = false }
            })
            .accessibilityElement(children: .contain)
            .accessibilityAction(.escape) { if over { model.window.sidebarVisible = false } }
            .accessibilityIdentifier(over ? "sidebar.over" : "sidebar.beside")
            .debugFrame("sidebar-card")
            .padding([.leading, .top, .bottom], Layout.macSidebarInset)
            // The card's frame from the window's edges; its content keeps the safe area (the window
            // controls and the status bar at the top, the home indicator at the bottom).
            .ignoresSafeArea(.container, edges: [.top, .bottom, .leading])
            .modifier(CardSlot(slide: slide))
    }
}

/// The card at its place less the part not yet in (or, with Reduce Motion, faded by that part).
private struct CardSlot: ViewModifier {
    let slide: EdgePanelSlide
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    func body(content: Content) -> some View {
        let s = slide.shown
        content
            .offset(x: reduceMotion ? 0 : -(1 - s) * slide.travel)
            .opacity(reduceMotion ? min(1, s) : 1)
    }
}

/// Touch: the strip at the pane area's left edge that brings the hidden sidebar in with the finger.
struct SidebarEdgeSwipe: ViewModifier {
    let shell: Shell
    let slide: EdgePanelSlide?

    /// The plates' outer gap and their content inset, short of the plate header's controls.
    static let edge: CGFloat = 16

    func body(content: Content) -> some View {
        let model = shell.model
        content.overlay(alignment: .leading) {
            if let slide, !model.window.sidebarVisible {
                Color.clear
                    .frame(width: Self.edge)
                    .contentShape(Rectangle())
                    .gesture(SidebarPan(opening: true, slide: slide) { open in
                        if open { model.window.sidebarVisible = true }
                    })
                    .accessibilityHidden(true)
                    .debugFrame("sidebar-edge")
            }
        }
    }
}

/// A horizontal swipe that moves the sidebar card with the finger: to the right from the window's
/// edge (opening), to the left on the card or beside it (closing). Its first movement decides
/// whether it is one (a scroll is not); it can turn back midway, and a release settles by position
/// or speed, `settled` hearing where it went. A list row's own swipe (its actions) keeps a swipe
/// that starts on the row. A UIKit recognizer for that last rule: a SwiftUI drag cannot wait for the
/// list's swipe to fail.
private struct SidebarPan: UIGestureRecognizerRepresentable {
    let opening: Bool
    var enabled = true
    let slide: EdgePanelSlide
    let settled: (Bool) -> Void

    func makeCoordinator(converter: CoordinateSpaceConverter) -> Coordinator { Coordinator() }

    func makeUIGestureRecognizer(context: Context) -> UIPanGestureRecognizer {
        let r = UIPanGestureRecognizer()
        r.maximumNumberOfTouches = 1
        r.delegate = context.coordinator
        updateUIGestureRecognizer(r, context: context)
        return r
    }

    func updateUIGestureRecognizer(_ r: UIPanGestureRecognizer, context: Context) {
        context.coordinator.opening = opening
        context.coordinator.enabled = enabled
    }

    func handleUIGestureRecognizerAction(_ r: UIPanGestureRecognizer, context: Context) {
        let dx = r.translation(in: r.view).x
        switch r.state {
        case .began:
            slide.begin()
            slide.change(dx)
        case .changed:
            slide.change(dx)
        case .ended:
            settled(slide.end(velocity: r.velocity(in: r.view).x))
        case .cancelled, .failed:
            if slide.dragging { settled(slide.end(velocity: 0)) }
        default:
            break
        }
    }

    final class Coordinator: NSObject, UIGestureRecognizerDelegate {
        var opening = false
        var enabled = true

        func gestureRecognizerShouldBegin(_ g: UIGestureRecognizer) -> Bool {
            guard enabled, let pan = g as? UIPanGestureRecognizer else { return false }
            let t = pan.translation(in: pan.view)
            let d = t == .zero ? pan.velocity(in: pan.view) : t
            return abs(d.x) > abs(d.y) && (opening ? d.x > 0 : d.x < 0)
        }

        func gestureRecognizer(_ g: UIGestureRecognizer, shouldRecognizeSimultaneouslyWith other: UIGestureRecognizer) -> Bool {
            true
        }

        func gestureRecognizer(_ g: UIGestureRecognizer, shouldRequireFailureOf other: UIGestureRecognizer) -> Bool {
            String(describing: type(of: other)).contains("SwipeAction")
        }
    }
}
#endif
