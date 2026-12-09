import Foundation
import Testing
@testable import AppState

@Suite("Sidebar motion")
struct SidebarMotionTests {
    // MARK: - The size told to Herdr while the column slides

    /// The widths a pane grid reports over a slide of `frames` from `from` to `to`: laid out at the
    /// area's width every frame, less a file viewer of `viewer` beside it (as `PaneGrid` does).
    private func slide(_ hold: inout PaneAreaHold, visible: Bool, from: Double, to: Double, viewer: Double = 0,
                       frames: Int = 15) -> [Double] {
        var report = SlideReport()
        var out: [Double] = []
        for i in 0...frames {
            let available = from + (to - from) * Double(i) / Double(frames)
            hold.measured(area: available, visible: visible)
            out.append(report.width(measured: available - viewer, change: hold.change(visible: visible)))
        }
        hold.settle(visible: visible, area: to)
        out.append(report.width(measured: to - viewer, change: hold.change(visible: visible)))
        return out
    }

    @Test func collapseReportsTheWideAreaFromTheStart() {
        var hold = PaneAreaHold(sidebarVisible: true)
        hold.measured(area: 800, sidebar: 260, visible: true)
        #expect(hold.width(visible: false) == 1060)
        let widths = slide(&hold, visible: false, from: 800, to: 1060)
        #expect(Set(widths) == [1060], "one width from the first frame to the end")
    }

    /// The narrow size is told when the column starts to come in, not after it is in: the
    /// terminals are already at their end size while the plates narrow to it.
    @Test func expandReportsTheNarrowAreaFromTheStart() {
        var hold = PaneAreaHold(sidebarVisible: true)
        hold.measured(area: 800, sidebar: 260, visible: true)
        hold.settle(visible: true, area: 800)
        _ = slide(&hold, visible: false, from: 800, to: 1060)
        #expect(hold.width(visible: true) == 800, "the end width while the column moves in")
        let widths = slide(&hold, visible: true, from: 1060, to: 800)
        #expect(Set(widths) == [800], "one width from the first frame to the end")
    }

    @Test func aViewerBesideThePanesKeepsItsShare() {
        var hold = PaneAreaHold(sidebarVisible: true)
        hold.measured(area: 800, sidebar: 260, visible: true)
        #expect(Set(slide(&hold, visible: false, from: 800, to: 1060, viewer: 300)) == [760])
        #expect(Set(slide(&hold, visible: true, from: 1060, to: 800, viewer: 300)) == [500])
    }

    @Test func aSidebarNeverShownOpensAtItsExpectedWidth() {
        var hold = PaneAreaHold(sidebarVisible: false, sidebarWidth: 270)
        hold.measured(area: 1000, visible: false)
        #expect(hold.change(visible: true) == -270 && hold.width(visible: true) == 730)
    }

    @Test func frameSizesDuringTheSlideAreNotKept() {
        var hold = PaneAreaHold(sidebarVisible: true)
        hold.measured(area: 800, sidebar: 260, visible: true)
        hold.measured(area: 900, sidebar: 120, visible: false)
        #expect(hold.settledWidth == 800 && hold.sidebarWidth == 260)
        #expect(!hold.moving(visible: true) && hold.width(visible: true) == nil, "settled: what the column gives")
    }

    @Test func unknownSizesHoldNothing() {
        let hold = PaneAreaHold(sidebarVisible: true)
        #expect(hold.width(visible: false) == nil && hold.change(visible: false) == nil)
        var report = SlideReport()
        #expect(report.width(measured: 640, change: nil) == 640, "nothing slides: what the grid measures")
    }

    // MARK: - Peek

    private func shown() -> SidebarPeek {
        var p = SidebarPeek()
        guard case .startDwell(let t) = p.send(.enteredEdge).effect else { fatalError() }
        p.send(.dwellElapsed(timer: t, buttonDown: false))
        return p
    }

    @Test func restingAtTheEdgeShowsAndPassingDoesNot() {
        var p = SidebarPeek()
        let e = p.send(.enteredEdge).effect
        #expect(p.phase == .armed)
        #expect(p.send(.enteredEdge).effect == .none, "a move while armed keeps the running dwell")
        p.send(.leftEdge)
        guard case .startDwell(let t) = e else { Issue.record("no dwell"); return }
        p.send(.dwellElapsed(timer: t, buttonDown: false))
        #expect(p.phase == .hidden, "a pass-through: the dwell's end finds it hidden")
        #expect(shown().phase == .shown)
    }

    @Test func aDragAtTheEdgeNeverOpens() {
        var p = SidebarPeek()
        guard case .startDwell(let t) = p.send(.enteredEdge).effect else { Issue.record("no dwell"); return }
        p.send(.dwellElapsed(timer: t, buttonDown: true))
        #expect(p.phase == .hidden)
    }

    @Test func leavingHidesAfterGraceAndComingBackKeepsIt() {
        var p = shown()
        guard case .startGrace(let t1) = p.send(.leftPanel).effect else { Issue.record("no grace"); return }
        #expect(p.phase == .leaving && p.visible)
        p.send(.enteredPanel)
        p.send(.graceElapsed(timer: t1))
        #expect(p.phase == .shown, "back within the grace")
        guard case .startGrace(let t2) = p.send(.leftPanel).effect else { Issue.record("no grace"); return }
        p.send(.graceElapsed(timer: t1))
        #expect(p.phase == .leaving, "a stale timer is ignored")
        p.send(.graceElapsed(timer: t2))
        #expect(p.phase == .hidden)
        guard case .startDwell = p.send(.enteredEdge).effect else { Issue.record("the edge opens it again"); return }
    }

    /// Switching workspace from the panel keeps it: it leaves only after the pointer does.
    @Test func aPickedRowKeepsThePanelUntilThePointerLeaves() {
        var p = shown()
        p.send(.rowPicked)
        #expect(p.phase == .shown, "a pick keeps the panel")
        p.send(.rowPicked)
        #expect(p.phase == .shown, "so does the next one")
        guard case .startGrace(let t) = p.send(.leftPanel).effect else { Issue.record("no grace"); return }
        p.send(.graceElapsed(timer: t))
        #expect(p.phase == .hidden, "the pointer left: gone after the grace")
        // A pick during a grace (a stale exit while the list redraws): the pointer is in the panel.
        var q = shown()
        guard case .startGrace(let t2) = q.send(.leftPanel).effect else { Issue.record("no grace"); return }
        q.send(.rowPicked)
        q.send(.graceElapsed(timer: t2))
        #expect(q.phase == .shown && q.pointerInside)
    }

    @Test func escapeHides() {
        var p = shown()
        let esc = p.send(.escape(atEdge: false))
        #expect(esc.handled && p.phase == .hidden)
        #expect(!p.send(.escape(atEdge: false)).handled, "Esc passes on when nothing shows")
    }

    @Test func aMenuOrARenameKeepsIt() {
        var p = shown()
        p.send(.hold(.menu, true))
        #expect(p.send(.leftPanel).effect == .none && p.phase == .shown, "a context menu keeps it")
        #expect(!p.send(.escape(atEdge: false)).handled, "Esc closes the menu, not the panel")
        guard case .startGrace(let t) = p.send(.hold(.menu, false)).effect else { Issue.record("no grace"); return }
        p.send(.hold(.rename, true))
        p.send(.graceElapsed(timer: t))
        #expect(p.phase == .shown, "a rename field keeps it")
        guard case .startGrace(let t2) = p.send(.hold(.rename, false)).effect else { Issue.record("no grace"); return }
        p.send(.graceElapsed(timer: t2))
        #expect(p.phase == .hidden)
    }

    @Test func aHoldEndedWithThePointerInsideKeepsIt() {
        var p = shown()
        p.send(.hold(.rename, true))
        #expect(p.send(.hold(.rename, false)).effect == .none && p.phase == .shown)
    }

    @Test func holdsWhileHiddenDoNothing() {
        var p = SidebarPeek()
        p.send(.hold(.menu, true))
        #expect(p.holds.isEmpty)
        #expect(p.send(.hold(.menu, false)).effect == .none)
    }

    @Test func toggleSidebarHandsOver() {
        var p = shown()
        p.send(.hold(.menu, true))
        p.send(.reset)
        #expect(p.phase == .hidden && p.holds.isEmpty)
    }

    @Test func dismissedAtTheEdgeItWaitsForThePointerToLeave() {
        var p = shown()
        p.send(.escape(atEdge: true))
        #expect(p.send(.enteredEdge).effect == .none, "uncovered under a still pointer: no reopening")
        p.send(.leftEdge)
        guard case .startDwell = p.send(.enteredEdge).effect else { Issue.record("back at the edge it opens"); return }
        var q = shown()
        q.send(.escape(atEdge: false))
        guard case .startDwell = q.send(.enteredEdge).effect else { Issue.record("dismissed away from the edge: no wait"); return }
    }
}
