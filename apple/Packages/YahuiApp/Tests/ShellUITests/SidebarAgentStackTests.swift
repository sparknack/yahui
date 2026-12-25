#if os(macOS)
import AppKit
import AppState
import DesignSystem
import SwiftUI
import Testing
@testable import ShellUI

/// The Mac sidebar's agent marks (`SidebarAgentStack`): what a row draws from its list, the room it keeps, and the
/// layers that draw the rings.
@Suite("Sidebar agent marks") @MainActor
struct SidebarAgentStackTests {
    static func agent(_ t: String, _ state: String, _ title: String = "", kind: String? = "claude") -> SidebarRowAgent {
        SidebarRowAgent(terminalId: t, kind: kind, state: state, title: title)
    }

    static func item(_ t: String, _ look: SidebarAgentStack.Look) -> SidebarAgentStack.Item {
        SidebarAgentStack.Item(id: t, kind: "claude", look: look, label: t)
    }

    /// The row's marks are its list's, in its order, at most three; the hover tip names the pane (Untitled without a
    /// name); a state that draws no mark is left out.
    @Test func aRowsMarksAndTheirTipsComeFromItsList() {
        let items = SidebarAgentStack.items([Self.agent("t1", "blocked", "Fix tests"), Self.agent("t2", "done"),
                                             Self.agent("t3", "working", "build", kind: nil), Self.agent("t4", "working")])
        #expect(items.map(\.id) == ["t1", "t2", "t3"])
        #expect(items.map(\.look) == [.blocked, .done, .working])
        #expect(items.map(\.label) == ["Fix tests", L10n.t("common.untitled"), "build"])
        #expect(items[0].kind == "claude" && items[2].kind == nil)
        #expect(SidebarAgentStack.items([Self.agent("t9", "idle")]).isEmpty)
    }

    /// Discs of the body text's line height, the ring outside them, stacked so that only empty parts overlap; the row
    /// keeps three stacked discs' width whatever it holds (names do not move as marks come and go); spread, only three
    /// need more, taken from the name. The first mark stays at the trailing edge.
    @Test func theStacksWidthIsReserved() {
        let m = SidebarAgentStack.Metrics(diameter: 16)
        #expect(SidebarAgentStack.metrics.diameter == 16)
        #expect(m.outer == 21)
        #expect(m.stackStep == 17.5)
        #expect(m.reserved == 21 + 2 * 17.5)
        for n in 0...3 { #expect(m.slot(n, progress: 0) == m.reserved, "\(n) stacked") }
        #expect(m.slot(2, progress: 1) == m.reserved)
        #expect(abs(m.slot(3, progress: 1) - (21 + 2 * 24)) < 0.001)
        #expect(m.slot(0, progress: 0, reserve: false) == 0, "a machine's header gives the room to its hairline")
        #expect(m.slot(1, progress: 0, reserve: false) == m.reserved)
        #expect(m.centre(0, progress: 1) == m.centre(0, progress: 0))
        #expect(m.centre(2, progress: 1) - m.centre(1, progress: 1) == m.spreadStep)
    }

    private func layers(_ items: [SidebarAgentStack.Item], reduceMotion: Bool = false, in window: NSWindow,
                        progress: CGFloat = 0) -> SidebarAgentStackLayerView {
        let v = SidebarAgentStackLayerView()
        v.frame = NSRect(x: 0, y: 0, width: 80, height: 21)
        window.contentView?.addSubview(v)
        v.update(items: items, progress: progress, metrics: SidebarAgentStack.Metrics(diameter: 16),
                 palette: .of(Theme.system(for: .light), dark: false, scale: 2), reduceMotion: reduceMotion, shown: true)
        return v
    }

    private func window() -> NSWindow {
        let w = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 120, height: 40), styleMask: [.titled], backing: .buffered, defer: false)
        w.isReleasedWhenClosed = false
        w.orderFront(nil)
        return w
    }

    private func curve(_ f: CAMediaTimingFunction) -> [Float] {
        var out: [Float] = []
        for i in 1...2 {
            var v: [Float] = [0, 0]
            f.getControlPoint(at: i, values: &v)
            out += v
        }
        return out
    }

    private func points(_ path: CGPath?) -> [CGPoint] {
        var out: [CGPoint] = []
        path?.applyWithBlock { e in
            let el = e.pointee
            switch el.type {
            case .moveToPoint, .addLineToPoint: out.append(el.points[0])
            case .addQuadCurveToPoint: out.append(el.points[1])
            case .addCurveToPoint: out.append(el.points[2])
            default: break
            }
        }
        return out
    }

    /// A working ring: a shape layer whose stroke end grows from 12 o'clock clockwise to the full circle, holds, and
    /// whose start then follows it round, eased, without end; run by Core Animation.
    @Test func aWorkingRingGrowsFromTheTopClockwiseHoldsAndShrinksClockwise() throws {
        let w = window()
        defer { w.close() }
        let v = layers([Self.item("t1", .working)], in: w)
        let ring = try #require(v.discs["t1"]?.ring)
        let group = try #require(ring.animation(forKey: SidebarAgentStackLayerView.ringKey) as? CAAnimationGroup)
        let frames = (group.animations ?? []).compactMap { $0 as? CAKeyframeAnimation }
        let end = try #require(frames.first { $0.keyPath == "strokeEnd" })
        let start = try #require(frames.first { $0.keyPath == "strokeStart" })
        #expect(end.values as? [Double] == [0, 1, 1] && end.keyTimes == [0, 0.45, 1], "grows, then holds")
        #expect(start.values as? [Double] == [0, 0, 1] && start.keyTimes == [0, 0.55, 1], "holds, then the tail follows")
        let eased = curve(CAMediaTimingFunction(name: .easeInEaseOut))
        #expect(end.timingFunctions.map { $0.map(curve) }?.first == eased, "eased as it grows")
        #expect(start.timingFunctions.map { $0.map(curve) }?.last == eased, "eased as it shrinks")
        #expect(group.repeatCount == .infinity && group.duration == SidebarAgentStackLayerView.period)
        // The path: from the top, its first quarter ends at 3 o'clock (clockwise; the layer's y axis points up).
        let p = points(ring.path)
        let c = 10.5, r = SidebarAgentStack.Metrics(diameter: 16).ringRadius
        try #require(p.count >= 2)
        #expect(abs(p[0].x - c) < 0.01 && abs(p[0].y - (c + r)) < 0.01, "\(p[0])")
        #expect(abs(p[1].x - (c + r)) < 0.01 && abs(p[1].y - c) < 0.01, "\(p[1])")
        #expect(ring.lineWidth == SidebarAgentStack.Metrics.ring)
    }

    /// The ring stops when the row leaves its window (the list drops or reuses it), when the window is not shown and
    /// when the sidebar is hidden; it turns again in a window.
    @Test func theRingStopsWhenTheRowLeavesOrTheWindowHides() throws {
        let w = window()
        defer { w.close() }
        let v = layers([Self.item("t1", .working)], in: w)
        let ring = try #require(v.discs["t1"]?.ring)
        let turning = { ring.animation(forKey: SidebarAgentStackLayerView.ringKey) != nil }
        #expect(turning())
        v.removeFromSuperview()
        #expect(!turning(), "the row left")
        w.contentView?.addSubview(v)
        #expect(turning(), "back in a window")
        w.orderOut(nil)
        NotificationCenter.default.post(name: NSWindow.didChangeOcclusionStateNotification, object: w)
        #expect(!turning(), "the window is not shown")
        w.orderFront(nil)
        v.update(items: [Self.item("t1", .working)], progress: 0, metrics: SidebarAgentStack.Metrics(diameter: 16),
                 palette: .of(Theme.system(for: .light), dark: false, scale: 2), reduceMotion: false, shown: false)
        #expect(!turning(), "the sidebar is hidden")
    }

    /// Reduce Motion: a working ring is still and full, pulsing slowly in opacity. Asking: a still ring in its
    /// state's colour; done: the agent's mark alone, whole, with no ring and nothing on it.
    @Test func reduceMotionAndTheStillMarks() throws {
        let w = window()
        defer { w.close() }
        let v = layers([Self.item("t1", .working), Self.item("t2", .blocked), Self.item("t3", .done)], reduceMotion: true, in: w)
        let working = try #require(v.discs["t1"]), blocked = try #require(v.discs["t2"]), done = try #require(v.discs["t3"])
        #expect(working.ring.animation(forKey: SidebarAgentStackLayerView.ringKey) == nil)
        let pulse = try #require(working.ring.animation(forKey: SidebarAgentStackLayerView.pulseKey) as? CABasicAnimation)
        #expect(pulse.keyPath == "opacity" && pulse.autoreverses && pulse.duration >= 1)
        #expect(working.ring.strokeStart == 0 && working.ring.strokeEnd == 1)
        #expect(blocked.ring.animationKeys() == nil && !blocked.ring.isHidden && blocked.ring.strokeEnd == 1)
        let palette = SidebarAgentPalette.of(Theme.system(for: .light), dark: false, scale: 2)
        #expect(blocked.ring.strokeColor == palette.blocked)
        #expect(done.ring.isHidden)
        let shown = (done.container.sublayers ?? []).filter { !$0.isHidden }
        #expect(shown.count == 1 && shown.first === done.image, "the mark only: \(shown.count) layers shown")
        #expect(done.image.mask == nil, "the mark is whole")
    }

    /// An agent's state changes under its mark (working, done, asking, working): the same disc is drawn again in its
    /// place; the ring stops when the turn ends and comes back still in the asking colour.
    @Test func aMarkIsRedrawnWhenItsStateChanges() throws {
        let w = window()
        defer { w.close() }
        let v = layers([Self.item("t1", .working)], in: w)
        let disc = try #require(v.discs["t1"])
        let palette = SidebarAgentPalette.of(Theme.system(for: .light), dark: false, scale: 2)
        func show(_ look: SidebarAgentStack.Look) {
            v.update(items: [Self.item("t1", look)], progress: 0, metrics: SidebarAgentStack.Metrics(diameter: 16),
                     palette: palette, reduceMotion: false, shown: true)
        }
        #expect(disc.ring.animation(forKey: SidebarAgentStackLayerView.ringKey) != nil)
        show(.done)
        #expect(v.discs["t1"] === disc)
        #expect(disc.ring.isHidden && disc.ring.animationKeys() == nil, "done: the mark alone")
        show(.blocked)
        #expect(!disc.ring.isHidden && disc.ring.animationKeys() == nil && disc.ring.strokeEnd == 1)
        #expect(disc.ring.strokeColor == palette.blocked)
        show(.working)
        #expect(disc.ring.animation(forKey: SidebarAgentStackLayerView.ringKey) != nil && disc.ring.strokeColor == palette.working)
    }

    /// Stacked, for every pair of a stack of two and of three, the disc above (with its ring, drawn or not) stays clear
    /// of the ink circle of the one below, and a ring below (drawn over the discs) of the ink above; at the largest
    /// overlap that allows (to the half point). The marks still overlap, and the stack is narrower than the spread row.
    @Test func aStackedLogoIsClearOfTheMarksAboveIt() {
        for diameter in [13, 16, 20] as [CGFloat] {
            let m = SidebarAgentStack.Metrics(diameter: diameter)
            for n in 2...3 {
                for i in 0..<(n - 1) {
                    let d = m.centre(i + 1, progress: 0) - m.centre(i, progress: 0)
                    #expect(d - m.inkRadius >= m.outer / 2, "\(diameter) \(n) \(i): the upper ring \(m.outer / 2) reaches the ink at \(d - m.inkRadius)")
                    #expect(d - m.inkRadius >= m.ringRadius + SidebarAgentStack.Metrics.ring / 2)
                    #expect(d - m.inkRadius - m.outer / 2 < 0.5, "\(diameter): no more room than the rule needs")
                    #expect(d < m.outer, "\(diameter): they still overlap")
                }
                #expect(m.width(n, progress: 0) < m.width(n, progress: 1))
            }
        }
    }

    /// The ink of every mark a disc draws (each bundled brand mark, a monogram, the terminal symbol; light and dark),
    /// read from its picture, lies inside the ink circle; the widest reaches it.
    @Test func everyMarksInkIsInsideItsCircle() throws {
        let m = SidebarAgentStack.Metrics(diameter: 16)
        var widest: CGFloat = 0
        for dark in [false, true] {
            let theme = Theme.system(for: dark ? .dark : .light)
            for kind in ["codex", "claude", "pi", "opencode", "omp", "agy", "aider", nil] as [String?] {
                let r = ImageRenderer(content: SidebarAgentDisc(kind: kind, diameter: m.diameter).environment(\.theme, theme)
                    .environment(\.colorScheme, dark ? .dark : .light))
                r.scale = 8
                let ink = try Self.inkRadius(try #require(r.cgImage), scale: 8)
                #expect(ink <= m.inkRadius + 0.05, "\(kind ?? "terminal") \(dark ? "dark" : "light"): \(ink) of \(m.inkRadius)")
                widest = max(widest, ink)
            }
        }
        #expect(widest >= m.inkRadius - 0.3, "the widest decides: \(widest)")
    }

    /// How far from the disc's centre its picture differs from the disc's own ground, inside its edge's stroke, in
    /// points. The ground is read on each line at the line's edge just inside the stroke, outside the measured
    /// circle: an app icon's plate that fills the disc shades from top to bottom, and the plate is the ground its
    /// logo sits on.
    static func inkRadius(_ image: CGImage, scale: CGFloat) throws -> CGFloat {
        let w = image.width, h = image.height
        var px = [UInt8](repeating: 0, count: w * h * 4)
        let ctx = try #require(CGContext(data: &px, width: w, height: h, bitsPerComponent: 8, bytesPerRow: w * 4,
                                         space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue))
        ctx.draw(image, in: CGRect(x: 0, y: 0, width: w, height: h))
        func at(_ x: Int, _ y: Int) -> ArraySlice<UInt8> { px[((y * w + x) * 4)..<((y * w + x) * 4 + 4)] }
        let c = CGFloat(w) / 2
        let edge = c - 0.75 * scale
        var most: CGFloat = 0
        for y in 0..<h {
            let dy = CGFloat(y) + 0.5 - c
            guard abs(dy) < c - scale else { continue }
            let ground = at(Int(c - (edge * edge - dy * dy).squareRoot()), y)
            for x in 0..<w {
                let d = hypot(CGFloat(x) + 0.5 - c, dy)
                guard d < c - scale, zip(at(x, y), ground).contains(where: { abs(Int($0) - Int($1)) > 24 }) else { continue }
                most = max(most, d + 0.5)
            }
        }
        return most / scale
    }

    /// The pointer's tip and a click go to the mark whose region is under the pointer, stacked or spread: the nearest
    /// disc's, split halfway between two (the first on the line); the slot's empty rest is no mark's.
    @Test func thePointerAndAClickFindTheMarkUnderIt() {
        let m = SidebarAgentStack.Metrics(diameter: 16)
        for progress in [0, 1] as [CGFloat] {
            for i in 0..<3 { #expect(m.mark(at: m.centre(i, progress: progress), of: 3, progress: progress) == i) }
        }
        let between = (m.centre(0, progress: 0) + m.centre(1, progress: 0)) / 2
        #expect(m.mark(at: between, of: 3, progress: 0) == 0, "stacked: the first on the halfway line")
        #expect(m.mark(at: between + 0.1, of: 3, progress: 0) == 1, "the lower disc's part next to the one above")
        let half = (m.centre(0, progress: 1) + m.centre(1, progress: 1)) / 2
        #expect(m.mark(at: half - 0.1, of: 3, progress: 1) == 0 && m.mark(at: half + 0.1, of: 3, progress: 1) == 1)
        #expect(m.mark(at: m.reserved - 1, of: 1, progress: 0) == nil, "one mark: the slot's rest is the row's")
        #expect(m.mark(at: m.centre(2, progress: 0), of: 2, progress: 0) == nil)
    }

    /// The rings lie above every disc (no disc covers a ring), each at its disc's place; the discs are whole (nothing
    /// cut), the first on top and nearest the trailing edge.
    @Test func theRingsLieAboveTheDiscs() throws {
        let w = window()
        defer { w.close() }
        let v = layers([Self.item("t1", .working), Self.item("t2", .working), Self.item("t3", .blocked)], in: w)
        #expect(v.order == ["t1", "t2", "t3"])
        let discs = try v.order.map { try #require(v.discs[$0]) }
        let highestDisc = discs.map(\.container.zPosition).max() ?? 0
        for d in discs {
            #expect(d.container.mask == nil && d.image.mask == nil, "whole")
            #expect(d.halo.zPosition > highestDisc)
            #expect(d.halo.position == d.container.position && d.halo.bounds == d.container.bounds)
            #expect(d.halo.superlayer === d.container.superlayer && d.ring.superlayer === d.halo)
        }
        #expect(discs[0].container.zPosition > discs[1].container.zPosition)
        #expect(discs[0].halo.zPosition > discs[1].halo.zPosition)
        #expect(discs[0].container.position.x > discs[1].container.position.x, "the first nearest the trailing edge")
        #expect(discs[0].container.position.x - discs[1].container.position.x == SidebarAgentStack.Metrics(diameter: 16).stackStep)
    }
}
#endif
