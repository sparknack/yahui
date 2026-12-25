#if os(macOS)
import AppKit
import AppState
import ChatHost
import DesignSystem
import PaneLayout
import SwiftUI

private struct SidebarShownKey: EnvironmentKey {
    static let defaultValue = true
}
extension EnvironmentValues {
    /// The sidebar is on screen (its column shown, or the peek's panel): the agents' working rings turn only then.
    var sidebarShown: Bool {
        get { self[SidebarShownKey.self] }
        set { self[SidebarShownKey.self] = newValue }
    }
}

/// The agents a Mac sidebar row shows at its end (`SidebarRow.marks`, ordered and cut by the library): each agent's
/// round mark, a coin: stacked like avatars, each coin lying directly on its neighbour to the left and covering about a
/// third of it, the first on top at the trailing edge. While the pointer is over them they spread to the left into a
/// row, the mark under the pointer grows a little and lights (it can be clicked), and its pane is named at once (the
/// hover tip); a click on a mark shows its pane. Working: a loading ring on the coin's edge; blocked and error: a still
/// ring in the state's colour; done: the mark alone.
enum SidebarAgentStack {
    static let limit = 3

    enum Look: String, Equatable, Sendable { case blocked, error, done, working }

    struct Item: Equatable, Identifiable, Sendable {
        /// The terminal's id.
        let id: String
        let kind: String?
        let look: Look
        /// The hover tip: the pane's name, Untitled without one.
        let label: String
    }

    /// The marks a row draws from its list: a state without a mark is left out, at most `limit`.
    static func items(_ marks: [SidebarRowAgent]) -> [Item] {
        let all = marks.compactMap { m in
            Look(rawValue: m.state).map {
                Item(id: m.terminalId, kind: m.kind, look: $0, label: m.title.isEmpty ? L10n.t("common.untitled") : m.title)
            }
        }
        return Array(all.prefix(limit))
    }

    /// The stack's geometry from the disc's diameter.
    struct Metrics: Equatable, Sendable {
        /// The agent's disc: the row's status slot, the height of its text line.
        let diameter: CGFloat
        /// The ring's width; its stroke is centred on the disc's edge (no gap between them).
        static let ring: CGFloat = 1.5
        /// Stacked, from one coin's centre to the next, as a share of the diameter: each coin covers about a third of
        /// the one below it, logo included.
        static let overlap: CGFloat = 0.68
        /// Between spread coins with their rings.
        static let spacing: CGFloat = 3
        /// The mark under the pointer, spread or alone.
        static let grow: CGFloat = 1.15

        /// A coin with its ring: the ring adds its own width and nothing else.
        var outer: CGFloat { diameter + Self.ring }
        /// Stacked, to the half point: 11 at 16.
        var stackStep: CGFloat { (diameter * Self.overlap * 2).rounded() / 2 }
        /// Spread, the coins a few points apart.
        var spreadStep: CGFloat { outer + Self.spacing }
        /// From one disc's centre to the next at `progress` (0 stacked, 1 spread).
        func step(_ progress: CGFloat) -> CGFloat { stackStep + (spreadStep - stackStep) * progress }
        func width(_ n: Int, progress: CGFloat) -> CGFloat { n == 0 ? 0 : outer + CGFloat(n - 1) * step(progress) }
        /// Kept for the stack whatever it holds (three stacked), so the name does not move when a mark comes or goes.
        var reserved: CGFloat { width(SidebarAgentStack.limit, progress: 0) }
        /// The row's room for `n` marks: the reserved width, more while a spread row needs it (it grows over the name).
        func slot(_ n: Int, progress: CGFloat, reserve: Bool = true) -> CGFloat {
            max(reserve || n > 0 ? reserved : 0, width(n, progress: progress))
        }
        /// Disc `i`'s centre from the trailing edge.
        func centre(_ i: Int, progress: CGFloat) -> CGFloat { outer / 2 + CGFloat(i) * step(progress) }
        /// The middle of the ring's stroke: the disc's edge.
        var ringRadius: CGFloat { diameter / 2 }
        /// The mark of `n` whose region is at `x` from the trailing edge: the nearest disc's (the first on the halfway
        /// line), up to half a spread step from its centre. The pointer's tip and a click both go by it.
        func mark(at x: CGFloat, of n: Int, progress: CGFloat) -> Int? {
            let gap = { (i: Int) in abs(x - centre(i, progress: progress)) }
            return (0..<n).min { gap($0) < gap($1) }.flatMap { gap($0) <= spreadStep / 2 ? $0 : nil }
        }
    }

    /// The disc follows the sidebar's body text: 16 pt at its 13 pt.
    static var metrics: Metrics {
        Metrics(diameter: ((TypeToken.macBody.style.size ?? 13) * 16 / 13).rounded())
    }

    #if DEBUG
    /// Pictures: the terminal whose mark is drawn as if the pointer were over it.
    @MainActor static var pinnedHover: String? {
        get { SidebarAgentPin.shared.id }
        set { SidebarAgentPin.shared.id = newValue }
    }
    #endif
}

#if DEBUG
/// `SidebarAgentStack.pinnedHover`, observed: the rows draw again when it changes.
@MainActor @Observable final class SidebarAgentPin {
    static let shared = SidebarAgentPin()
    var id: String?
}
#endif

/// A row's agent marks (`SidebarAgentStack`). `reserve`: the row keeps the stack's width also without marks (a
/// machine's header gives it to its hairline). `pointerOver`: whether the pointer is over a mark, as it changes (the
/// row's help tag gives way to the mark's tip). `open`: a click on a mark, with its terminal's id (the row's click
/// elsewhere).
struct SidebarAgentStackView: View {
    let marks: [SidebarRowAgent]
    let rowId: String
    var reserve = true
    var pointerOver: (Bool) -> Void = { _ in }
    var open: (String) -> Void = { _ in }
    @State private var hovered: String?
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    /// Written out: the private states would make the memberwise one private to this file.
    init(marks: [SidebarRowAgent], rowId: String, reserve: Bool = true, pointerOver: @escaping (Bool) -> Void = { _ in },
         open: @escaping (String) -> Void = { _ in }) {
        self.marks = marks; self.rowId = rowId; self.reserve = reserve; self.pointerOver = pointerOver; self.open = open
    }

    var body: some View {
        let items = SidebarAgentStack.items(marks)
        let pointer = shownHover(items)
        let spread = pointer != nil && items.count > 1
        SidebarAgentStackLayout(items: items, progress: spread ? 1 : 0, hovered: pointer, reserve: reserve,
                                hover: { hovered = $0 }, open: open)
        // The sidebar's spring; Reduce Motion: the spread without motion.
        .animation(reduceMotion ? nil : SidebarSelectionMotion.travelAnimation, value: spread)
        .onChange(of: hovered != nil) { _, over in pointerOver(over) }
        .accessibilityHidden(true)
        .debugFrame("agent-stack:\(rowId)")
    }

    private func shownHover(_ items: [SidebarAgentStack.Item]) -> String? {
        var id = hovered
        #if DEBUG
        id = id ?? SidebarAgentStack.pinnedHover
        #endif
        return id.flatMap { id in items.contains { $0.id == id } ? id : nil }
    }
}

/// The stack at one point of its spread (`progress`, animated by SwiftUI frame by frame): its slot, the layers that
/// draw it, and the marks' regions (`Metrics.mark(at:)`), which follow the pointer, carry each mark's tip and take a
/// click on a mark; the rest of the slot is the row's.
private struct SidebarAgentStackLayout: View, Animatable {
    let items: [SidebarAgentStack.Item]
    var progress: CGFloat
    let hovered: String?
    let reserve: Bool
    let hover: (String?) -> Void
    let open: (String) -> Void
    @Environment(\.sidebarShown) private var shown
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.theme) private var theme
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.displayScale) private var displayScale

    /// SwiftUI reads and writes it on the main thread, frame by frame.
    nonisolated var animatableData: CGFloat {
        get { progress }
        set { progress = newValue }
    }

    var body: some View {
        let m = SidebarAgentStack.metrics
        let width = m.slot(items.count, progress: progress, reserve: reserve)
        let at = { (p: CGPoint) in m.mark(at: width - p.x, of: items.count, progress: progress).map { items[$0].id } }
        ZStack(alignment: .trailing) {
            SidebarAgentStackLayers(items: items, progress: progress, hovered: hovered, metrics: m,
                                    palette: .of(theme, dark: colorScheme == .dark, scale: displayScale),
                                    reduceMotion: reduceMotion, shown: shown)
                .frame(width: m.width(SidebarAgentStack.limit, progress: 1), height: m.outer)
            // Each mark's tip, at its region.
            ForEach(Array(items.enumerated()), id: \.element.id) { i, item in
                Color.clear
                    .frame(width: m.spreadStep, height: m.outer)
                    .hoverTip(item.label, shown: hovered == item.id)
                    .offset(x: m.spreadStep / 2 - m.centre(i, progress: progress))
            }
            .allowsHitTesting(false)
        }
        .frame(width: width, height: m.outer, alignment: .trailing)
        // The marks' regions only: the slot's empty rest takes the row's pointer and click.
        .contentShape(SidebarAgentRegions(metrics: m, count: items.count, progress: progress))
        .onContinuousHover { phase in
            switch phase {
            case .active(let p): hover(at(p))
            case .ended: hover(nil)
            }
        }
        .onTapGesture(coordinateSpace: .local) { p in if let id = at(p) { open(id) } }
    }
}

/// The marks' regions in the stack's slot (`Metrics.mark(at:)`), from its trailing edge.
private struct SidebarAgentRegions: Shape {
    let metrics: SidebarAgentStack.Metrics
    let count: Int
    let progress: CGFloat

    func path(in rect: CGRect) -> Path {
        var p = Path()
        for i in 0..<count {
            let c = rect.maxX - metrics.centre(i, progress: progress)
            p.addRect(CGRect(x: c - metrics.spreadStep / 2, y: rect.minY, width: metrics.spreadStep, height: rect.height))
        }
        return p
    }
}

/// The colours and disc images the layers draw with, for one theme and appearance. `lift` and `edge`: the ground
/// and the edge laid over the mark under the pointer.
struct SidebarAgentPalette: Equatable {
    let working, blocked, error, done: CGColor
    let lift, edge: CGColor
    let theme: Theme
    let dark: Bool
    let scale: CGFloat

    @MainActor static func of(_ theme: Theme, dark: Bool, scale: CGFloat) -> SidebarAgentPalette {
        let appearance = NSAppearance(named: dark ? .darkAqua : .aqua)
        func cg(_ token: ColorToken) -> CGColor {
            var c = CGColor(gray: 0.5, alpha: 1)
            (appearance ?? NSAppearance.currentDrawing()).performAsCurrentDrawingAppearance { c = NSColor(theme.color(token)).cgColor }
            return c
        }
        return SidebarAgentPalette(working: cg(.nativeAccent), blocked: cg(.attention), error: cg(.danger), done: cg(.attention),
                                   // Light: the edge only (a lighter ground would wash a light disc's logo out).
                                   lift: CGColor(gray: 1, alpha: dark ? 0.14 : 0),
                                   edge: cg(.nativeText).copy(alpha: dark ? 0.6 : 0.4) ?? cg(.nativeText),
                                   theme: theme, dark: dark, scale: max(scale, 1))
    }

    func color(_ look: SidebarAgentStack.Look) -> CGColor {
        switch look {
        case .working: working
        case .blocked: blocked
        case .error: error
        case .done: done
        }
    }

    /// The agent's disc as an image (drawn once per kind, size and look).
    @MainActor func disc(_ kind: String?, diameter: CGFloat) -> CGImage? {
        let key = "\(kind ?? "-")|\(diameter)|\(theme.id)|\(dark)|\(scale)"
        if let image = Self.discs[key] { return image }
        let r = ImageRenderer(content: SidebarAgentDisc(kind: kind, diameter: diameter)
            .environment(\.theme, theme)
            .environment(\.colorScheme, dark ? .dark : .light))
        r.scale = scale
        let image = r.cgImage
        Self.discs[key] = image
        return image
    }
    @MainActor private static var discs: [String: CGImage?] = [:]
}

/// An agent's round mark: its brand mark on a disc of the canvas colour (an app icon on its own plate: the plate
/// fills the disc, cut by its circle); an agent without one its first letter on the generic agent colour (the tab
/// strip's monogram, round); a terminal without an agent the terminal symbol.
struct SidebarAgentDisc: View {
    let kind: String?
    let diameter: CGFloat
    @Environment(\.theme) private var theme

    var body: some View {
        ZStack {
            if let kind, AgentBrandIcon.isPlate(kind) {
                AgentBrandIcon(kind: kind, size: diameter)
                    .clipShape(Circle())
                    .overlay(Circle().strokeBorder(theme.color(.nativeSeparator), lineWidth: 0.5))
            } else if let kind, AgentBrandIcon.hasMark(kind) {
                plain
                AgentBrandIcon(kind: kind, size: diameter * 0.62)
            } else if let letter = kind.flatMap(AgentMonogram.letter) {
                Circle().fill(theme.color(.agentGeneric))
                    .overlay(Circle().strokeBorder(theme.color(.nativeSeparator), lineWidth: 0.5))
                Text(letter)
                    .font(.system(size: diameter * 0.56, weight: .bold))
                    .foregroundStyle(theme.color(.nativeCanvas))
            } else {
                plain
                Image(systemName: "terminal")
                    .font(.system(size: diameter * 0.5))
                    .foregroundStyle(theme.color(.nativeSecondary))
            }
        }
        .frame(width: diameter, height: diameter)
    }

    private var plain: some View {
        Circle().fill(theme.color(.nativeCanvas))
            .overlay(Circle().strokeBorder(theme.color(.nativeSeparator), lineWidth: 0.5))
    }
}

/// The layers of one row's stack. Updated by SwiftUI at each frame of a spread; between them nothing is evaluated.
private struct SidebarAgentStackLayers: NSViewRepresentable {
    let items: [SidebarAgentStack.Item]
    let progress: CGFloat
    let hovered: String?
    let metrics: SidebarAgentStack.Metrics
    let palette: SidebarAgentPalette
    let reduceMotion: Bool
    let shown: Bool

    func makeNSView(context: Context) -> SidebarAgentStackLayerView { SidebarAgentStackLayerView() }

    func updateNSView(_ view: SidebarAgentStackLayerView, context: Context) {
        view.update(items: items, progress: progress, hovered: hovered, metrics: metrics, palette: palette,
                    reduceMotion: reduceMotion, shown: shown)
    }
}

/// The coins of one row's stack, drawn by Core Animation. Each coin is one layer holding its disc, its ring on the
/// disc's edge and its light: a coin above covers the one below with its ring, the first on top (`Metrics.stackStep`).
/// A working ring is a shape layer whose stroke end and start run on key frames in the render server: from 12
/// o'clock it grows clockwise to a full circle, holds, then its tail catches up clockwise, eased in and out. No view
/// is evaluated or drawn for it per frame. It runs only while the view is in a window that shows it and the sidebar is
/// on screen; Reduce Motion: a full ring pulsing slowly in opacity. The coin under the pointer grows with the sidebar's
/// spring and lights; Reduce Motion: it lights only.
final class SidebarAgentStackLayerView: NSView {
    static let ringKey = "yahui.ring"
    static let pulseKey = "yahui.pulse"
    /// One grow, hold and shrink.
    static let period: CFTimeInterval = 1.6
    /// The working ring between its frames' runs (a still picture): most of a circle from the top.
    static let stillEnd: CGFloat = 0.7

    final class Disc {
        /// The coin: the disc's image, the light over it, the ring on its edge.
        let container = CALayer()
        let image = CALayer()
        /// Shown on the coin under the pointer: a lighter ground and a brighter edge.
        let light = CAShapeLayer()
        let ring = CAShapeLayer()
        var look: SidebarAgentStack.Look?
        var kind: String??

        init() {
            for l in [container, image, light, ring] as [CALayer] { l.actions = Self.still }
            container.addSublayer(image)
            container.addSublayer(light)
            container.addSublayer(ring)
            light.opacity = 0
            ring.fillColor = nil
            ring.lineCap = .round
        }

        /// No implicit animation: the stack moves only as its frames and spring say.
        static var still: [String: CAAction] { ["position": NSNull(), "bounds": NSNull(), "path": NSNull(), "contents": NSNull(),
                                                "strokeColor": NSNull(), "fillColor": NSNull(), "strokeEnd": NSNull(),
                                                "strokeStart": NSNull(), "hidden": NSNull(), "opacity": NSNull(), "frame": NSNull(),
                                                "transform": NSNull(), "lineWidth": NSNull()] }
    }

    private(set) var discs: [String: Disc] = [:]
    private(set) var order: [String] = []
    private var items: [SidebarAgentStack.Item] = []
    private var progress: CGFloat = 0
    /// The terminal whose coin is under the pointer.
    private(set) var hovered: String?
    private var metrics = SidebarAgentStack.metrics
    private var palette: SidebarAgentPalette?
    private var reduceMotion = false
    private var shown = true
    /// The window said it is not visible (minimized, covered, on another space).
    private var occluded = false
    private weak var watched: NSWindow?

    init() {
        super.init(frame: .zero)
        wantsLayer = true
        layer?.masksToBounds = false
        setAccessibilityElement(false)
    }

    required init?(coder: NSCoder) { fatalError("init(coder:) is not used") }

    /// Clicks and the pointer go to the row under it.
    override func hitTest(_ point: NSPoint) -> NSView? { nil }

    /// The rings turn now: in a window that shows it, not hidden, the sidebar on screen, Reduce Motion off or on (it
    /// pulses then).
    var active: Bool {
        guard let w = window, w.isVisible, !occluded, !isHiddenOrHasHiddenAncestor else { return false }
        return shown
    }

    func update(items: [SidebarAgentStack.Item], progress: CGFloat, hovered: String? = nil, metrics: SidebarAgentStack.Metrics,
                palette: SidebarAgentPalette, reduceMotion: Bool, shown: Bool) {
        let restyle = palette != self.palette || metrics != self.metrics
        let moved = items.map(\.id) != order
        // Any change of the marks, also a state changing under the same agent (working to done: its ring stops).
        let changed = items != self.items
        let motion = reduceMotion != self.reduceMotion || shown != self.shown
        self.items = items
        self.progress = progress
        self.metrics = metrics
        self.palette = palette
        self.reduceMotion = reduceMotion
        self.shown = shown
        if changed || restyle { arrange(animated: moved && !reduceMotion && window != nil, restyle: restyle) }
        place(slide: [])
        if changed || restyle || motion || hovered != self.hovered {
            self.hovered = hovered
            point(animated: !reduceMotion && window != nil)
        }
        if changed || restyle || motion { refreshMotion() }
    }

    override func layout() {
        super.layout()
        place(slide: [])
    }

    // MARK: Discs

    /// Makes, keeps and drops the discs for `items`: new ones fade in and slide in from the trailing side, gone ones
    /// fade out, kept ones that change place slide there.
    private func arrange(animated: Bool, restyle: Bool) {
        guard let root = layer, let palette else { return }
        let ids = items.map(\.id)
        for (id, disc) in discs where !ids.contains(id) {
            discs[id] = nil
            let l = disc.container
            if animated {
                CATransaction.begin()
                nonisolated(unsafe) let gone = l
                CATransaction.setCompletionBlock { gone.removeFromSuperlayer() }
                let fade = CABasicAnimation(keyPath: "opacity")
                fade.fromValue = l.presentation()?.opacity ?? 1
                fade.toValue = 0
                fade.duration = DesignTokens.Motion.durFast
                l.opacity = 0
                l.add(fade, forKey: "yahui.leave")
                CATransaction.commit()
            } else {
                l.removeFromSuperlayer()
            }
        }
        var slide: Set<String> = []
        var fresh: Set<String> = []
        for item in items {
            let disc: Disc
            if let d = discs[item.id] {
                disc = d
                if animated, order.firstIndex(of: item.id) != ids.firstIndex(of: item.id) { slide.insert(item.id) }
            } else {
                disc = Disc()
                discs[item.id] = disc
                root.addSublayer(disc.container)
                if animated { fresh.insert(item.id) }
            }
            style(disc, item, palette: palette, restyle: restyle)
        }
        // The first on top, with its ring: the coins' order among the sublayers, the last drawn last (on screen and
        // in a picture alike; a picture does not honour `zPosition`).
        let stacked = ids.reversed().compactMap { discs[$0]?.container }
        if !(root.sublayers ?? []).filter({ l in stacked.contains { $0 === l } }).elementsEqual(stacked, by: ===) {
            stacked.forEach(root.addSublayer)
        }
        order = ids
        place(slide: slide)
        for c in fresh.compactMap({ discs[$0]?.container }) {
            let fade = CABasicAnimation(keyPath: "opacity")
            fade.fromValue = 0
            fade.toValue = 1
            fade.duration = DesignTokens.Motion.durFast
            c.add(fade, forKey: "yahui.arrive")
            let from = CABasicAnimation(keyPath: "position.x")
            from.fromValue = c.position.x + metrics.stackStep / 2
            from.toValue = c.position.x
            from.duration = DesignTokens.Motion.durBase
            from.timingFunction = CAMediaTimingFunction(name: .easeOut)
            c.add(from, forKey: "yahui.arriveSlide")
        }
    }

    private func style(_ disc: Disc, _ item: SidebarAgentStack.Item, palette: SidebarAgentPalette, restyle: Bool) {
        let m = metrics
        let side = CGRect(x: 0, y: 0, width: m.outer, height: m.outer)
        let centre = CGPoint(x: side.midX, y: side.midY)
        disc.container.bounds = side
        disc.image.frame = CGRect(x: centre.x - m.diameter / 2, y: centre.y - m.diameter / 2, width: m.diameter, height: m.diameter)
        disc.image.contentsScale = palette.scale
        if restyle || disc.kind != .some(item.kind) {
            disc.image.contents = palette.disc(item.kind, diameter: m.diameter)
            disc.kind = .some(item.kind)
        }
        // The light: the ground inside the disc's edge, the edge itself one point wide.
        disc.light.frame = side
        disc.light.path = CGPath(ellipseIn: disc.image.frame.insetBy(dx: 0.5, dy: 0.5), transform: nil)
        disc.light.lineWidth = 1
        disc.light.fillColor = palette.lift
        disc.light.strokeColor = palette.edge
        disc.ring.frame = side
        disc.ring.path = Self.ringPath(centre: centre, radius: m.ringRadius)
        disc.ring.lineWidth = SidebarAgentStack.Metrics.ring
        disc.ring.strokeColor = palette.color(item.look)
        disc.ring.isHidden = item.look == .done
        disc.ring.strokeStart = 0
        disc.ring.strokeEnd = item.look == .working && !reduceMotion ? Self.stillEnd : 1
        disc.look = item.look
    }

    /// A circle from 12 o'clock, clockwise (the layer's y axis points up).
    static func ringPath(centre: CGPoint, radius: CGFloat) -> CGPath {
        let p = CGMutablePath()
        p.addArc(center: centre, radius: radius, startAngle: .pi / 2, endAngle: .pi / 2 - 2 * .pi, clockwise: true)
        return p
    }

    /// Each coin at `progress` from the trailing edge. `slide`: coins that changed place, sliding there with the
    /// sidebar's spring.
    private func place(slide: Set<String>) {
        let m = metrics
        for (i, id) in order.enumerated() {
            guard let l = discs[id]?.container else { continue }
            let to = CGPoint(x: bounds.maxX - m.centre(i, progress: progress), y: bounds.midY)
            let from = l.position
            l.position = to
            if slide.contains(id), from != to {
                let s = CASpringAnimation(perceptualDuration: DesignTokens.Motion.durBase, bounce: 0.15)
                s.keyPath = "position"
                s.fromValue = NSValue(point: from)
                s.toValue = NSValue(point: to)
                l.add(s, forKey: "yahui.slide")
            }
        }
    }

    /// The coin under the pointer grows (`Metrics.grow`, the sidebar's spring) and lights; the others are at rest.
    /// Reduce Motion: the light only.
    private func point(animated: Bool) {
        for (id, disc) in discs {
            let on = id == hovered
            let scale = on && !reduceMotion ? SidebarAgentStack.Metrics.grow : 1
            let to = CATransform3DMakeScale(scale, scale, 1)
            let c = disc.container
            if !CATransform3DEqualToTransform(c.transform, to) {
                let from = c.presentation()?.transform ?? c.transform
                c.transform = to
                if animated {
                    let s = CASpringAnimation(perceptualDuration: SidebarSelectionMotion.travel.duration, bounce: 0.15)
                    s.keyPath = "transform"
                    s.fromValue = NSValue(caTransform3D: from)
                    s.toValue = NSValue(caTransform3D: to)
                    c.add(s, forKey: "yahui.grow")
                }
            }
            let shown: Float = on ? 1 : 0
            if disc.light.opacity != shown {
                let fade = CABasicAnimation(keyPath: "opacity")
                fade.fromValue = disc.light.presentation()?.opacity ?? disc.light.opacity
                fade.toValue = shown
                fade.duration = DesignTokens.Motion.durFast
                disc.light.opacity = shown
                if window != nil { disc.light.add(fade, forKey: "yahui.light") }
            }
        }
    }

    // MARK: Motion

    /// Starts or stops each ring's frames by `active` and Reduce Motion.
    func refreshMotion() {
        let on = active
        for disc in discs.values {
            disc.ring.removeAnimation(forKey: Self.ringKey)
            disc.ring.removeAnimation(forKey: Self.pulseKey)
            guard on, disc.look == .working else { continue }
            if reduceMotion {
                disc.ring.add(Self.pulse(), forKey: Self.pulseKey)
            } else {
                disc.ring.add(Self.turn(), forKey: Self.ringKey)
            }
        }
    }

    /// The loading ring: the stroke's end grows from the top clockwise to the full circle, holds, then its start
    /// follows it round; every working ring in step with the others (one clock).
    static func turn() -> CAAnimationGroup {
        let ease = CAMediaTimingFunction(name: .easeInEaseOut), linear = CAMediaTimingFunction(name: .linear)
        let end = CAKeyframeAnimation(keyPath: "strokeEnd")
        end.values = [0.0, 1.0, 1.0]
        end.keyTimes = [0, 0.45, 1]
        end.timingFunctions = [ease, linear]
        let start = CAKeyframeAnimation(keyPath: "strokeStart")
        start.values = [0.0, 0.0, 1.0]
        start.keyTimes = [0, 0.55, 1]
        start.timingFunctions = [linear, ease]
        let group = CAAnimationGroup()
        group.animations = [end, start]
        group.duration = period
        group.repeatCount = .infinity
        group.isRemovedOnCompletion = false
        group.timeOffset = CACurrentMediaTime().truncatingRemainder(dividingBy: period)
        return group
    }

    /// Reduce Motion: the full ring fading slowly down and back.
    static func pulse() -> CABasicAnimation {
        let p = CABasicAnimation(keyPath: "opacity")
        p.fromValue = 1
        p.toValue = 0.35
        p.duration = 1.2
        p.autoreverses = true
        p.repeatCount = .infinity
        p.timingFunction = CAMediaTimingFunction(name: .easeInEaseOut)
        p.isRemovedOnCompletion = false
        return p
    }

    /// A row the list takes away or reuses leaves its window: the rings stop, and start again in a window.
    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        if let w = watched { NotificationCenter.default.removeObserver(self, name: NSWindow.didChangeOcclusionStateNotification, object: w) }
        watched = window
        occluded = false
        if let w = window {
            NotificationCenter.default.addObserver(self, selector: #selector(occlusionChanged), name: NSWindow.didChangeOcclusionStateNotification,
                                                   object: w)
        }
        refreshMotion()
    }

    @objc func occlusionChanged() {
        occluded = !(window.map { $0.isVisible && $0.occlusionState.contains(.visible) } ?? false)
        refreshMotion()
    }

    override func viewDidHide() {
        super.viewDidHide()
        refreshMotion()
    }

    override func viewDidUnhide() {
        super.viewDidUnhide()
        refreshMotion()
    }
}
#endif
