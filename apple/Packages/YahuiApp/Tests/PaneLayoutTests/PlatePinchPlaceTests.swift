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
