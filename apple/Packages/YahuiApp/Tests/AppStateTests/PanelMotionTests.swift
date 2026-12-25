import Foundation
import Testing
@testable import AppState

/// The touch inspector's panel moved by a finger or by Show / Hide Inspector (`PanelMotion`), and
/// which of the viewer's tabs Keep Open has kept (`FileViewerSnapshot.keptOpen`).
@Suite("Panel motion")
struct PanelMotionTests {
    /// The 290 pt panel and its 8 pt inset from the window's edge.
    private let travel = 298.0

    private func hidden() -> PanelMotion { PanelMotion(travel: travel) }
    private func inPlace() -> PanelMotion {
        var m = PanelMotion(travel: travel)
        m.set(open: true, animated: false)
        return m
    }
    private func settle(_ m: inout PanelMotion) {
        for _ in 0..<600 where m.settling { _ = m.step(dt: 1.0 / 60) }
    }

    @Test func followsTheFingerFromTheFirstMovement() {
        var m = hidden()
        m.begin()
        m.change(-1)
        #expect(m.shown > 0)
        m.change(-30)
        #expect(abs(m.shown - 30 / travel) < 1e-9)
        #expect(m.dragging && !m.open)
    }

    @Test func aDragTurnedBackMidwayGoesBack() {
        var m = hidden()
        m.begin()
        m.change(-220)
        m.change(-40)
        #expect(abs(m.shown - 40 / travel) < 1e-9)
        let mOpen = m.end(velocity: 300)
        #expect(mOpen == false)
        settle(&m)
        #expect(m.shown == 0 && !m.open)
    }

    @Test func settlesByPositionPastHalfway() {
        var m = hidden()
        m.begin(); m.change(-160)
        let mOpen = m.end(velocity: 0)
        #expect(mOpen)
        settle(&m)
        #expect(m.shown == 1)

        var n = hidden()
        n.begin(); n.change(-140)
        let nOpen = n.end(velocity: 0)
        #expect(!nOpen)
        settle(&n)
        #expect(n.shown == 0)
    }

    @Test func aFlickSettlesItShortOfHalfway() {
        var m = hidden()
        m.begin(); m.change(-40)
        let mOpen = m.end(velocity: -800)
        #expect(mOpen)
        // A fast release against the drag's way is not a flick: the position (and its projection) decides.
        var n = hidden()
        n.begin(); n.change(-120)
        let nOpen = n.end(velocity: 800)
        #expect(!nOpen)
    }

    @Test func aSwipeRightClosesItInPlace() {
        var m = inPlace()
        m.begin()
        m.change(120)
        #expect(abs(m.shown - (1 - 120 / travel)) < 1e-9)
        let mOpen = m.end(velocity: 600)
        #expect(!mOpen)
        settle(&m)
        #expect(m.shown == 0)
    }

    @Test func pulledPastItsPlaceItFollowsLess() {
        var m = inPlace()
        m.begin()
        m.change(-100)
        #expect(m.shown > 1 && m.shown < 1 + 100 / travel)
        let mOpen = m.end(velocity: 0)
        #expect(mOpen)
        settle(&m)
        #expect(m.shown == 1)
    }

    @Test func aTouchCatchesTheSpringWhereItIs() {
        var m = hidden()
        m.set(open: true, animated: true)
        #expect(m.settling && m.shown == 0)
        for _ in 0..<6 { _ = m.step(dt: 1.0 / 60) }
        let caught = m.shown
        #expect(caught > 0 && caught < 1)
        m.begin()
        #expect(!m.settling && m.shown == caught)
        m.change(0)
        #expect(m.shown == caught)
        m.change(30)
        #expect(abs(m.shown - (caught - 30 / travel)) < 1e-9)
    }

    @Test func showAndHideSpringToRest() {
        var m = hidden()
        m.set(open: true, animated: true)
        settle(&m)
        #expect(m.shown == 1 && m.open && !m.settling)
        m.set(open: false, animated: true)
        #expect(m.settling)
        settle(&m)
        #expect(m.shown == 0)
        // Asked again for where it already rests: nothing moves.
        m.set(open: false, animated: true)
        #expect(!m.settling)
    }

    @Test func reduceMotionGoesToRestAtOnce() {
        var m = hidden()
        m.reduceMotion = true
        m.set(open: true, animated: true)
        #expect(m.shown == 1 && !m.settling)
        m.begin(); m.change(200)
        // The finger still sets how much shows (the view fades it by that).
        #expect(abs(m.shown - (1 - 200 / travel)) < 1e-9)
        let mOpen = m.end(velocity: 0)
        #expect(!mOpen)
        #expect(m.shown == 0 && !m.settling)
    }

    // MARK: Keep Open

    private func snapshot(_ tabs: [[String: Any]]) -> FileViewerSnapshot {
        var files: [String: FileRef] = [:]
        for t in tabs {
            let id = t["tabId"] as! String
            let diff = (t["section"] as? String).map { DiffRef(section: $0, status: "modified") }
            files[id] = FileRef(machineId: "m", scope: .workspace("w"), path: t["path"] as! String, diff: diff)
        }
        let page = tabs.map { t in t.filter { $0.key != "section" } }
        let json = String(decoding: try! JSONSerialization.data(withJSONObject: ["tabs": page]), as: UTF8.self)
        return FileViewerSnapshot(pageJSON: json, files: files, mode: .expanded)
    }

    @Test func keptOpenTellsAPreviewTabFromAKeptOne() {
        let s = snapshot([
            ["tabId": "f-1", "path": "README.md", "preview": true],
            ["tabId": "f-2", "path": "Sources/Store.swift", "preview": false],
            ["tabId": "f-3", "path": "Sources/Store.swift", "preview": true, "section": "unstaged"],
        ])
        #expect(s.keptOpen(path: "README.md", diffSection: nil) == false)
        #expect(s.keptOpen(path: "Sources/Store.swift", diffSection: nil) == true)
        // The diff tab of the same path is another tab.
        #expect(s.keptOpen(path: "Sources/Store.swift", diffSection: "unstaged") == false)
        #expect(s.keptOpen(path: "Sources/Store.swift", diffSection: "staged") == nil)
        #expect(s.keptOpen(path: "Package.swift", diffSection: nil) == nil)
    }

    @Test func aFileThePageHasNotListedYetIsNotOpen() {
        var s = snapshot([])
        s.files["f-9"] = FileRef(machineId: "m", scope: .workspace("w"), path: "README.md")
        #expect(s.keptOpen(path: "README.md", diffSection: nil) == nil)
    }

    /// The panel given another width keeps as much of itself on screen: in place stays in place, hidden stays hidden.
    @Test func anotherWidthKeepsItWhereItIs() {
        var m = hidden()
        m.set(open: true, animated: false)
        #expect(m.shown == 1)
        m.travels(455.5)
        #expect(m.shown == 1 && m.travel == 455.5 && !m.settling)
        m.set(open: false, animated: false)
        m.travels(travel)
        #expect(m.shown == 0)
    }
}
