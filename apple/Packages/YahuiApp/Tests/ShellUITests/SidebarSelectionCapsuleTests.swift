import CoreGraphics
import DesignSystem
import Testing
@testable import ShellUI

/// The sidebar's selection capsule: its frame at every depth, how it follows the selection, and
/// the motion it runs (lift, travel, settle; a fade with Reduce Motion). The look and the motion
/// on screen are checked by real clicks, not here.
@Suite("Sidebar selection capsule")
struct SidebarSelectionCapsuleTests {
    private let listWidth: CGFloat = 260
    private let inset = SidebarMetrics.listInset

    /// A row at `depth`, as the list lays it out: the indent moves where its content starts.
    private func row(depth: Int, y: CGFloat = 56, height: CGFloat = SidebarMetrics.rowHeight) -> CGRect {
        let x = inset + CGFloat(depth) * SidebarMetrics.indent
        return CGRect(x: x, y: y, width: listWidth - inset - x, height: height)
    }

    // MARK: Geometry

    @Test func theCapsuleHasOneLengthAtEveryDepth() {
        let frames = (0...4).map { SidebarSelectionGeometry.frame(row: row(depth: $0), listWidth: listWidth) }
        for f in frames {
            #expect(f.minX == inset)
            #expect(f.width == listWidth - 2 * inset)
        }
        #expect(Set(frames.map(\.width)).count == 1)
    }

    @Test func theCapsuleTakesTheRowsTopAndHeight() {
        let r = row(depth: 2, y: 112, height: 44)
        let f = SidebarSelectionGeometry.frame(row: r, listWidth: listWidth)
        #expect(f.minY == 112)
        #expect(f.height == 44)
        #expect(SidebarSelectionGeometry.frame(row: row(depth: 0), listWidth: listWidth).height == SidebarMetrics.rowHeight)
    }

    @Test func aListNarrowerThanItsInsetsGivesNoNegativeWidth() {
        #expect(SidebarSelectionGeometry.frame(row: row(depth: 0), listWidth: inset).width == 0)
    }

    // MARK: Following the selection

    private func at(_ id: String, depth: Int = 0, y: CGFloat) -> SidebarSelectionTarget {
        SidebarSelectionTarget(rowId: id, frame: SidebarSelectionGeometry.frame(row: row(depth: depth, y: y), listWidth: listWidth))
    }

    @Test func anotherRowOfTheSameListTravels() {
        let move = SidebarSelectionMotion.move(from: at("a", y: 0), to: at("b", depth: 3, y: 84), sameList: true, reduceMotion: false)
        #expect(move == .travel)
    }

    @Test func reduceMotionFadesInsteadOfTravelling() {
        let move = SidebarSelectionMotion.move(from: at("a", y: 0), to: at("b", y: 84), sameList: true, reduceMotion: true)
        #expect(move == .fade)
    }

    @Test func aFilterOrSearchChangePlacesWithoutTravel() {
        #expect(SidebarSelectionMotion.move(from: at("a", y: 0), to: at("b", y: 84), sameList: false, reduceMotion: false) == .place)
        #expect(SidebarSelectionMotion.move(from: at("a", y: 0), to: at("b", y: 84), sameList: false, reduceMotion: true) == .place)
    }

    @Test func theSameRowMovingInTheListIsPlaced() {
        // Rows opened above it, the column resized: the capsule stays with the row, no travel.
        #expect(SidebarSelectionMotion.move(from: at("a", y: 0), to: at("a", y: 140), sameList: true, reduceMotion: false) == .place)
        #expect(SidebarSelectionMotion.move(from: at("a", y: 0), to: at("a", y: 0), sameList: true, reduceMotion: false) == .none)
    }

    @Test func aRowComingIntoViewIsPlacedAndALeavingOneHidden() {
        // Out of the lazy list's loaded rows (or not in the list): no anchor, no capsule.
        #expect(SidebarSelectionMotion.move(from: at("a", y: 0), to: nil, sameList: true, reduceMotion: false) == .hide)
        #expect(SidebarSelectionMotion.move(from: nil, to: nil, sameList: true, reduceMotion: false) == .none)
        #expect(SidebarSelectionMotion.move(from: nil, to: at("b", y: 84), sameList: true, reduceMotion: false) == .place)
    }

    // MARK: Motion

    @Test func aTravelLiftsThenTravelsThenSettles() {
        let phases = SidebarSelectionMotion.phases(.travel)
        #expect(phases.map(\.kind) == [.lift, .travel, .settle])
        #expect(phases.map(\.duration) == [DesignTokens.Motion.selectionLift, DesignTokens.Motion.selectionTravel, DesignTokens.Motion.selectionSettle])
        #expect(DesignTokens.Motion.selectionLift == 0.08)
        #expect(DesignTokens.Motion.selectionSettle == 0.12)

        let (lift, travel, settle) = (phases[0], phases[1], phases[2])
        #expect(lift.pose.scale == 1.03)
        #expect(lift.pose.shadowRadius > SidebarSelectionPose.rest.shadowRadius)
        #expect(lift.pose.shadowY > SidebarSelectionPose.rest.shadowY)
        #expect(travel.pose == lift.pose)
        #expect(settle.pose == .rest)
        #expect(SidebarSelectionPose.rest.scale == 1)
        #expect(phases.allSatisfy { $0.opacity == 1 })
    }

    @Test func reduceMotionHasNoLiftAndNoTravel() {
        let phases = SidebarSelectionMotion.phases(.fade)
        #expect(phases.map(\.kind) == [.fadeOut, .fadeIn])
        #expect(phases.map(\.opacity) == [0, 1])
        #expect(phases.allSatisfy { $0.pose == .rest })
    }

    @Test func placingRunsNoMotion() {
        #expect(SidebarSelectionMotion.phases(.place).isEmpty)
        #expect(SidebarSelectionMotion.phases(.hide).isEmpty)
        #expect(SidebarSelectionMotion.phases(.none).isEmpty)
    }

    @Test func theCapsuleIsTintedGlassWithTheSelectionColour() {
        guard case .glass(_, let tint, let fill, _) = SurfaceToken.sidebarSelection.style(.standard) else {
            Issue.record("the selection capsule is not glass")
            return
        }
        #expect(tint == .nativeRowSelectedGlassTint)
        #expect(fill == nil)
    }
}
