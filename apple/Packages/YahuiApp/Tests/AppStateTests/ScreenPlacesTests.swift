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

    /// The plates' layout takes the dividing fold as a strip along one axis: left and right of an upright fold, above
    /// and below one that lies across; none while nothing divides.
    @Test func theDividingFoldForThePlates() {
        let upright = Fold(frame: CGRect(x: 455.5, y: 0, width: 40, height: 669), active: true)
        #expect(ScreenPlaces(fold: upright).crease == .init(axis: .horizontal, at: 475.5, width: 40))
        let across = Fold(frame: CGRect(x: 0, y: 455.5, width: 669, height: 40), active: true)
        #expect(ScreenPlaces(fold: across).crease == .init(axis: .vertical, at: 475.5, width: 40))
        #expect(ScreenPlaces(fold: Fold(frame: upright.frame, active: false)).crease == nil)
    }

    /// Held as a book the fold runs from top to bottom; turned, it runs across.
    @Test func theFoldsDirection() {
        #expect(Fold(frame: CGRect(x: 455.5, y: 0, width: 40, height: 669), active: true).upright)
        #expect(!Fold(frame: CGRect(x: 0, y: 455.5, width: 669, height: 40), active: true).upright)
    }
}
