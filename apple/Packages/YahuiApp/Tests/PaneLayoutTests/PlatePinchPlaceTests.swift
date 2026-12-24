import AppState
import CoreGraphics
import Testing
@testable import PaneLayout

/// Where both fingers must come down for a pinch to take a plate (PlatePinch.swift): a grid plate less its edges, where
/// the grab band of a gap beside it reaches; the file viewer's whole plate, beside the panes and over them (no grab
/// band reaches into it: its divider lies in the gap beside it).
@MainActor @Suite struct PlatePinchPlaceTests {
    // The viewer area of a 13-inch iPad in landscape with the sidebar shown: the plate beside the panes and over them.
    let beside = CGRect(x: 572, y: 8, width: 460, height: 932)
    let over = CGRect(x: 8, y: 8, width: 1024, height: 932)

    func viewer(_ shown: PinchMotion.Side?) -> PlatePinch.Viewer {
        PlatePinch.Viewer(shown: shown, beside: beside, over: over, start: .moves, toggle: {})
    }

    /// Two fingers spread wide on a video over the panes, about to pinch in: each 8 pt in from an edge of the plate.
    @Test func theViewerOverThePanesTakesFingersNearItsEdges() throws {
        let r = try #require(viewer(.alone).pinchable)
        #expect(r.contains(CGPoint(x: over.minX + 8, y: over.maxY - 50)))
        #expect(r.contains(CGPoint(x: over.maxX - 50, y: over.minY + 8)))
        #expect(r.contains(CGPoint(x: over.maxX - 8, y: over.maxY - 8)))
        #expect(!r.contains(CGPoint(x: over.minX - 1, y: over.midY)))
    }

    @Test func theViewerBesideThePanesToo() throws {
        let r = try #require(viewer(.layout).pinchable)
        #expect(r.contains(CGPoint(x: beside.minX + 8, y: beside.midY)))
        #expect(r.contains(CGPoint(x: beside.maxX - 8, y: beside.minY + 8)))
        // The panes' side of the divider is not the viewer's.
        #expect(!r.contains(CGPoint(x: beside.minX - 4, y: beside.midY)))
        #expect(!r.contains(CGPoint(x: over.minX + 8, y: over.midY)))
    }

    @Test func aViewerNotDrawnTakesNone() {
        #expect(viewer(nil).pinchable == nil)
    }

    /// A gap 8 pt wide has a grab band 44 pt wide: it reaches 18 pt into the plates on either side.
    @Test func aGridPlateLeavesOutWhereAGapsGrabBandReaches() {
        let plate = CGRect(x: 8, y: 8, width: 500, height: 900)
        let r = PlatePinch.inner(plate, gap: 8)
        #expect(!r.contains(CGPoint(x: plate.minX + 8, y: plate.midY)))
        #expect(!r.contains(CGPoint(x: plate.maxX - 17, y: plate.midY)))
        #expect(r.contains(CGPoint(x: plate.minX + 18, y: plate.midY)))
        #expect(r.contains(CGPoint(x: plate.maxX - 19, y: plate.maxY - 19)))
    }
}

/// The sizes a pinched plate is laid out at, frame by frame (PlatePinch.swift): a plate whose content lays out live is
/// laid out at the pinch's rect in every frame, from its place to the whole area and back, never scaled; other content
/// stays laid out where it began and is scaled down while the rect shrinks.
@MainActor @Suite struct PlatePinchLiveSizeTests {
    let place = CGRect(x: 8, y: 8, width: 500, height: 640)
    let area = CGRect(x: 8, y: 8, width: 1008, height: 900)
    let target = PlatePinch.Target.pane(tab: "t", pane: "p")

    /// The progress in each frame at 120 a second: the fingers at `scales`, then the spring after they lift.
    func frames(from start: PinchMotion.Side, scales: [Double]) -> [Double] {
        var m = PinchMotion()
        m.begin(start: start, travel: PinchMotion.travel(from: (Double(place.width), Double(place.height)), to: (Double(area.width), Double(area.height))),
                resists: false)
        var out: [Double] = []
        for s in scales {
            m.change(scale: s)
            out.append(m.progress)
        }
        m.end(scale: scales.last ?? 1, scaleVelocity: 0)
        for _ in 0..<240 {
            let arrived = m.step(dt: 1.0 / 120)
            out.append(m.progress)
            if arrived != nil { break }
        }
        return out
    }

    func look(_ p: PlatePinch.Pinched, at q: Double, live: Bool) -> PlatePinch.Look {
        var l = PlatePinch.Look(frame: p.start == .alone ? p.alone : p.layout)
        PlatePinch.move(&l, of: target, plate: nil, live: live, by: p, at: q)
        return l
    }

    /// A pinch out from the plate's place and a pinch in from the whole area: in every frame the plate is laid out at
    /// the pinch's rect (the content's layout width is the frame's), its ground is that rect, nothing is scaled, and
    /// after the first frame no frame has the start's size.
    @Test func aPlateThatLaysOutLiveIsLaidOutAtThePinchsRectInEveryFrame() {
        for (start, scales) in [(PinchMotion.Side.layout, Array(stride(from: 1.0, through: 2.0, by: 0.04))),
                                (PinchMotion.Side.alone, Array(stride(from: 1.0, through: 0.5, by: -0.02)))] {
            let p = PlatePinch.Pinched(target: target, start: start, layout: place, alone: area)
            let progress = frames(from: start, scales: scales)
            let first = start == .layout ? place : area
            for (i, q) in progress.enumerated() {
                let l = look(p, at: q, live: true)
                let r = p.rect(at: q)
                #expect(l.frame == r, "\(start) frame \(i): laid out at \(l.frame), the pinch's rect is \(r)")
                #expect(l.scale == 1, "\(start) frame \(i): scaled by \(l.scale)")
                #expect(l.ground == CGRect(origin: .zero, size: r.size), "\(start) frame \(i)")
                if i > 0 { #expect(abs(l.frame.width - first.width) > 0.5, "\(start) frame \(i): still at the start's width") }
            }
            let end = look(p, at: progress.last ?? 0, live: true)
            #expect(end.frame == (start == .layout ? area : place), "\(start): ends at the other side's rect")
        }
    }

    /// Content that does not lay out live (a terminal) keeps the frame it is laid out at and is scaled down to fit
    /// while the rect is smaller.
    @Test func otherContentKeepsItsFrameAndIsScaledWhileTheRectShrinks() {
        let p = PlatePinch.Pinched(target: target, start: .alone, layout: place, alone: area)
        for q in frames(from: .alone, scales: Array(stride(from: 1.0, through: 0.5, by: -0.02))) {
            let l = look(p, at: q, live: false)
            #expect(l.frame == area)
            let r = p.rect(at: q)
            #expect(abs(l.scale - min(1, r.width / area.width, r.height / area.height)) < 1e-9)
        }
    }
}

/// The plates' spring of a maximize and a restore (PaneGrid.swift): the same on the Mac as by touch, holding the
/// layout until the plates are at rest; with Reduce Motion the change is made at once.
@MainActor @Suite struct PlateMotionMaximizeTests {
    @Test func aMaximizeAndARestoreMoveWithTheSpringOnEveryPlatform() {
        #expect(PlateMotion.arrangement(reduceMotion: false) != nil)
        #expect(PlateMotion.arrangement(reduceMotion: true) == nil)
        let a = PaneGrid.Arrangement(maximized: "p1", folded: ["p2"], stacked: [[.first]])
        let followed = PlateMotion.follows(a)
        #expect(followed.maximized == "p1")
        #if os(macOS)
        #expect(followed.folded.isEmpty && followed.stacked.isEmpty, "on the Mac a fold and a stack change at once")
        #expect(PlateMotion.spring(reduceMotion: false) == nil, "a gap set to half and a fold: at once on the Mac")
        #endif
    }

    @Test func theSpringHoldsTheLayoutUntilThePlatesAreAtRest() {
        let held = LayoutRest.shared.holdCount
        PlateMotion.holdArrangement(reduceMotion: false)
        #expect(LayoutRest.shared.holdCount == held + 1 || !LayoutRest.shared.atRest)
        let before = LayoutRest.shared.holdCount
        PlateMotion.holdArrangement(reduceMotion: true)
        #expect(LayoutRest.shared.holdCount == before, "Reduce Motion: nothing held")
    }
}
