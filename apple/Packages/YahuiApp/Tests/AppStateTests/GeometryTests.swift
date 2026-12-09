import Foundation
import Testing
@testable import AppState

@Suite("Pane geometry")
struct GeometryTests {
    let two: LayoutTree = .split(.horizontal, ratio: 0.5, first: .pane("a"), second: .pane("b"))
    let three: LayoutTree = .split(.horizontal, ratio: 0.6, first: .pane("a"),
                                   second: .split(.vertical, ratio: 0.25, first: .pane("b"), second: .pane("c")))

    @Test func platesAreInsetAndSeparatedByOneGap() {
        let l = PaneGeometry.layout(two, width: 1008, height: 616, gap: 8)
        #expect(l.panes.map(\.id) == ["a", "b"])
        #expect(l.panes[0].rect == .init(x: 8, y: 8, width: 492, height: 600))
        #expect(l.panes[1].rect == .init(x: 508, y: 8, width: 492, height: 600))
        #expect(l.gaps.count == 1)
        #expect(l.gaps[0].rect == .init(x: 500, y: 8, width: 8, height: 600))
        #expect(l.gaps[0].path == [])
    }

    @Test func nestedSplitsAndPaths() {
        let l = PaneGeometry.layout(three, width: 1008, height: 616, gap: 8)
        #expect(l.gaps.map(\.path) == [[], [.second]])
        let b = l.panes[1].rect, c = l.panes[2].rect
        #expect(b.x == c.x && b.width == c.width)
        #expect(abs(b.height - (600 - 8) * 0.25) < 1e-9)
        #expect(abs(c.y - (b.maxY + 8)) < 1e-9)
        #expect(abs(c.maxY - 608) < 1e-9)
    }

    @Test func dragFollowsThePointerFromWhereItStarted() {
        let g = PaneGeometry.layout(two, width: 1008, height: 616, gap: 8).gaps[0]
        // Grabbed off the gap's centre: no jump, the ratio moves with the pointer only.
        var d = g.drag(from: 510, gap: 8)
        #expect(abs(d.move(to: 510) - 0.5) < 1e-9)
        #expect(abs(d.move(to: 510 + 0.2 * 984) - 0.7) < 1e-9)
        #expect(d.move(to: -100) == 0.05)
        #expect(d.move(to: 5000) == 0.95)
    }

    @Test func previewRatioOverridesOneSplit() {
        let l = PaneGeometry.layout(three, width: 1008, height: 616, gap: 8) { path, r in path == [.second] ? 0.5 : r }
        #expect(abs(l.panes[1].rect.height - l.panes[2].rect.height) < 1e-9)
        #expect(abs(l.panes[0].rect.width - 984 * 0.6) < 1e-9)
    }

    @Test func maximizedPaneTakesThePlateArea() {
        let v = PaneGeometry.visiblePlates(two, maximized: "b", width: 1008, height: 616, gap: 8)
        #expect(v.panes.count == 1 && v.panes[0].id == "b")
        #expect(v.panes[0].rect == .init(x: 8, y: 8, width: 992, height: 600))
        #expect(v.gaps.isEmpty)
        #expect(PaneGeometry.visiblePlates(.pane("a"), maximized: "a", width: 100, height: 100, gap: 8).panes.count == 1)
        #expect(PaneGeometry.effectiveMaximized(["a"], "a") == nil)
    }

    @Test func herdrCoreCellRule() {
        let s = PaneGeometry.cellSizes(two, cols: 101, rows: 30)
        #expect(s["a"]! == (50, 30) && s["b"]! == (50, 30))
        let t = PaneGeometry.cellSizes(three, cols: 120, rows: 41)
        #expect(t["a"]!.cols == 71 && t["b"]!.cols == 48 && t["c"]!.cols == 48)
        #expect(t["b"]!.rows == 10 && t["c"]!.rows == 30)
    }

    @Test func viewSizeFitsEveryPlate() {
        let cw = 7.0, ch = 16.0
        for tree in [two, three, LayoutTree.pane("a")] {
            let (cols, rows) = PaneGeometry.viewSize(tree, areaWidth: 1000, areaHeight: 640, gap: 8, header: 40, cellWidth: cw, cellHeight: ch)
            let plates = PaneGeometry.layout(tree, width: 1000, height: 640, gap: 8).panes
            for (id, s) in PaneGeometry.cellSizes(tree, cols: cols, rows: rows) {
                let r = plates.first { $0.id == id }!.rect
                #expect(Double(s.cols) * cw <= r.width + 1e-9, "\(id) width")
                #expect(Double(s.rows) * ch <= r.height - 40 + 1e-9, "\(id) height")
            }
            #expect(cols >= Int((1000 - 16) / cw) - 4, "close to the largest size that fits")
        }
        let single = PaneGeometry.viewSize(.pane("a"), areaWidth: 1000, areaHeight: 640, gap: 8, header: 40, cellWidth: cw, cellHeight: ch)
        #expect(single.cols == 140 && single.rows == 36)
    }

    @Test func layoutTreeHelpers() {
        #expect(three.paneIds == ["a", "b", "c"])
        #expect(three.split(at: [.second])?.ratio == 0.25)
        #expect(three.split(at: [.first]) == nil)
        #expect(three.settingRatio(0.4, at: [.second]).split(at: [.second])?.ratio == 0.4)
    }
}
