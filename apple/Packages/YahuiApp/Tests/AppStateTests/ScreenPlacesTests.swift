import Foundation
import Testing
@testable import AppState

// What the system keeps of the window on an iPhone that folds, as plain values.

@Suite struct ScreenPlacesTests {
    typealias Fold = ScreenPlaces.Fold

    @Test func aScreenThatDoesNotFoldHasNone() {
        let p = ScreenPlaces.none
        #expect(p.sideBar == nil && p.fold == nil && p.hinge == nil && p.division == nil)
    }

    /// Open flat the fold's strip is known, and nothing divides at it; partly open, content divides there.
    @Test func contentDividesOnlyWhileTheDeviceIsPartlyOpen() {
        let strip = CGRect(x: 455.5, y: 0, width: 40, height: 669)
        #expect(ScreenPlaces(fold: Fold(frame: strip, active: false), hinge: .open).division == nil)
        #expect(ScreenPlaces(fold: Fold(frame: strip, active: true), hinge: .partlyOpen).division == Fold(frame: strip, active: true))
    }

    /// Held as a book the fold runs from top to bottom; turned, it runs across.
    @Test func theFoldsDirection() {
        #expect(Fold(frame: CGRect(x: 455.5, y: 0, width: 40, height: 669), active: true).upright)
        #expect(!Fold(frame: CGRect(x: 0, y: 455.5, width: 669, height: 40), active: true).upright)
    }
}
