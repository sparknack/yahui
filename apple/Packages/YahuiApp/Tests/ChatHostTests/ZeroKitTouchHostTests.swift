#if os(macOS)
import AppKit
import CoreGraphics
import Foundation
import Testing
import ZeroKitCore
import ZeroKitMac
@testable import ChatHost

/// The controller core as the touch host drives it (content insets, the offset from the host's scroll view), drawn here
/// in the Mac canvas.
@MainActor
@Suite("ZeroKit touch host", .serialized)
struct ZeroKitTouchHostTests {
    private func controller(rows: Int) -> ZeroKitChatController {
        let c = ZeroKitChatController(machineId: "m1", paneId: "p1", model: nil)
        var upserts: [String] = []
        for i in 0..<rows {
            upserts.append(#"{"id":"a\#(i)","position":"\#((i + 1) * 100)","revision":"1","kind":"assistant_message","blocks":[{"type":"text","body":{"text":"Message \#(i) line 1\n\nMessage \#(i) line 2"}}]}"#)
        }
        c.applyPush(.apply(headerJSON: #"{"info":{"title":"Touch"}}"#, upserts: upserts, removed: []))
        return c
    }

    private func canvas(_ c: ZeroKitChatController, _ size: CGSize) throws -> ZeroKitCanvasView {
        let v = try ZeroKitCanvasView(frame: NSRect(origin: .zero, size: size))
        v.controller = c
        c.canvasView = v
        v.layoutSubtreeIfNeeded()
        return v
    }

    @Test func theFirstRowStartsBelowTheTopInsetAndRowsScrollUnderIt() throws {
        let short = controller(rows: 2)
        short.contentInsetTop = 100
        let sv = try canvas(short, CGSize(width: 390, height: 700))
        _ = try sv.captureHeadlessSnapshot(scaleOverride: 2.0)
        let first = try #require(short.rowsOnScreenForTesting().first)
        #expect(first.id == "a0")
        #expect(abs(first.screenTop - 116) < 0.5)

        let long = controller(rows: 30)
        long.contentInsetTop = 100
        let lv = try canvas(long, CGSize(width: 390, height: 700))
        _ = try lv.captureHeadlessSnapshot(scaleOverride: 2.0)
        long.isAutoFollow = false
        long.scroll.snapTo(0)
        _ = try lv.captureHeadlessSnapshot(scaleOverride: 2.0)
        #expect(abs((long.rowsOnScreenForTesting().first?.screenTop ?? 0) - 116) < 0.5)
        long.scroll.snapTo(300)
        _ = try lv.captureHeadlessSnapshot(scaleOverride: 2.0)
        #expect((long.rowsOnScreenForTesting().first?.screenTop ?? 100) < 100)
    }

    @Test func aShrinkingViewportKeepsTheBottomWhileFollowing() throws {
        let c = controller(rows: 30)
        let v = try canvas(c, CGSize(width: 390, height: 700))
        _ = try v.captureHeadlessSnapshot(scaleOverride: 2.0)
        #expect(c.isAutoFollow)
        #expect(abs(c.scroll.offset - c.scroll.maxOffset) < 0.5)
        v.setFrameSize(NSSize(width: 390, height: 420))
        v.layoutSubtreeIfNeeded()
        _ = try v.captureHeadlessSnapshot(scaleOverride: 2.0)
        #expect(c.scroll.maxOffset > 0)
        #expect(abs(c.scroll.offset - c.scroll.maxOffset) < 0.5)
    }

    /// Forty rows on touch, at the latest message, the host's scroll view in step with the controller.
    private func touchPane(rows: Int = 40) throws -> (ZeroKitChatController, ZeroKitCanvasView, CGSize) {
        let c = controller(rows: rows)
        c.inputIdiom = .touch
        let viewport = CGSize(width: 390, height: 700)
        let v = try canvas(c, viewport)
        _ = try v.captureHeadlessSnapshot(scaleOverride: 2.0)
        // Every row measured, so no row measured later moves the content.
        c.finishDeferredMeasurementForTesting()
        _ = try v.captureHeadlessSnapshot(scaleOverride: 2.0)
        let first = try #require(c.takeExternalScrollChange())
        #expect(first.offset == c.scroll.maxOffset && c.scroll.maxOffset > 600, "at the end: \(first)")
        #expect(abs(first.contentHeight - (c.scroll.maxOffset + 700)) < 0.01, "the content's height: \(first)")
        return (c, v, viewport)
    }

    /// The upserts of `n` rows before the first (positions below it).
    private static func earlier(_ n: Int) -> [String] {
        (0..<n).map { #"{"id":"e\#($0)","position":"\#($0 + 1)","revision":"1","kind":"assistant_message","blocks":[{"type":"text","body":{"text":"Earlier \#($0) line 1\n\nEarlier \#($0) line 2"}}]}"# }
    }

    /// On touch the host's scroll view owns the offset: the controller draws where it is set, past an end too (a layout
    /// does not pull it back within the ends), and moves it by nothing of its own (no deceleration, no easing to the
    /// end while following). Scrolling toward the start leaves following; toward the end within 8 pt of it follows
    /// again; coming back from past the end (the rubber band) keeps following.
    @Test func onTouchTheHostsOffsetIsDrawnAndTheControllerMovesNothingByItself() throws {
        let (c, v, viewport) = try touchPane()
        let end = c.scroll.maxOffset
        c.isExternalScrollMoving = true
        c.setExternalOffset(end + 40, byUser: true)
        c.setExternalOffset(end + 10, byUser: true)
        #expect(c.isAutoFollow, "back from past the end")
        c.setExternalOffset(end - 100, byUser: true)
        #expect(!c.isAutoFollow, "toward the start")
        _ = try v.captureHeadlessSnapshot(scaleOverride: 2.0)
        let drawn = c.rowsOnScreenForTesting().map { "\($0.id)@\($0.screenTop)" }
        for i in 1...60 { _ = c.step(dt: 1.0 / 120, viewportPt: viewport, now: 10 + Double(i) / 120) }
        _ = try v.captureHeadlessSnapshot(scaleOverride: 2.0)
        #expect(c.scroll.offset == end - 100)
        #expect(c.rowsOnScreenForTesting().map { "\($0.id)@\($0.screenTop)" } == drawn, "nothing moved by itself")
        #expect(c.takeExternalScrollChange() == nil, "nothing for the host")

        c.setExternalOffset(-60, byUser: true)
        _ = try v.captureHeadlessSnapshot(scaleOverride: 2.0)
        #expect(c.scroll.offset == -60, "past the start while the scroll view rubber-bands")
        #expect(abs((c.rowsOnScreenForTesting().first?.screenTop ?? 0) - 76) < 0.5, "drawn 60 pt lower")
        c.setExternalOffset(0, byUser: true)
        c.setExternalOffset(end - 5, byUser: true)
        #expect(c.isAutoFollow, "toward the end within 8 pt of it")

        // Following and at rest, the view getting shorter (the keyboard) keeps the end on screen: the host is told.
        c.setExternalOffset(end, byUser: true)
        c.isExternalScrollMoving = false
        _ = c.takeExternalScrollChange()
        v.setFrameSize(NSSize(width: 390, height: 420))
        v.layoutSubtreeIfNeeded()
        _ = try v.captureHeadlessSnapshot(scaleOverride: 2.0)
        let shorter = try #require(c.takeExternalScrollChange())
        #expect(abs(shorter.shift - 280) < 0.5 && shorter.offset == c.scroll.maxOffset, "\(shorter)")
    }

    /// Rows loaded above the view while the scroll view decelerates: the controller moves the offset by their height,
    /// so the row at the top of the view stays where it is on screen, and the host takes that move (and the taller
    /// content) as a shift of its own offset; a move of the scroll view that comes before the host took the shift is
    /// added to it, not lost.
    @Test func rowsLoadedAboveMoveTheOffsetWithTheContentAndTheHostTakesTheShift() throws {
        let (c, v, _) = try touchPane()
        c.isExternalScrollMoving = true
        c.setExternalOffset(150, byUser: true)
        _ = try v.captureHeadlessSnapshot(scaleOverride: 2.0)
        _ = c.takeExternalScrollChange()
        let base = c.scroll.offset
        let top = try #require(c.rowOnScreen(atY: 4))
        let height = c.scroll.maxOffset
        c.applyPush(.apply(headerJSON: #"{"info":{"title":"Touch"}}"#, upserts: Self.earlier(12), removed: []))
        _ = try v.captureHeadlessSnapshot(scaleOverride: 2.0)
        let moved = c.scroll.offset - base
        #expect(moved > 300, "the rows above: \(moved)")
        #expect(abs((c.screenTop(ofRow: top.id) ?? 0) - top.top) < 0.5, "the top row stays on screen")
        // The scroll view decelerates on 4 pt before the host takes the change.
        c.setExternalOffset(Float(base) + 4, byUser: true)
        #expect(abs(c.scroll.offset - (base + 4 + moved)) < 0.01)
        let change = try #require(c.takeExternalScrollChange())
        #expect(abs(change.shift - moved) < 0.01 && change.offset == c.scroll.offset, "\(change)")
        #expect(abs(change.contentHeight - (c.scroll.maxOffset + 700)) < 0.01 && c.scroll.maxOffset > height + 300)
        #expect(change.animateTo == nil)
    }

    /// The banner coming or going while the reader is in the middle of the transcript, the scroll view decelerating:
    /// the row at the top of the view stays where it is on screen in the same frame, and the host takes exactly the
    /// banner's space as a shift of its offset. At the very start the banner pushes the content down instead.
    @Test func theBannerComingOrGoingMidTranscriptMovesNothingOnScreen() throws {
        let (c, v, _) = try touchPane()
        let at = ISO8601DateFormatter().string(from: Date().addingTimeInterval(3600))
        let withBanner = #"{"info":{"title":"Touch"},"live":{"activity":{"state":"idle"},"limit":{"window":"five_hour","resets_at":"\#(at)"}}}"#
        let without = #"{"info":{"title":"Touch"},"live":{"activity":{"state":"idle"}}}"#
        c.applyPush(.apply(headerJSON: without, upserts: [], removed: []))
        _ = try v.captureHeadlessSnapshot(scaleOverride: 2.0)
        c.isExternalScrollMoving = true
        c.setExternalOffset(c.scroll.maxOffset / 2, byUser: true)
        _ = try v.captureHeadlessSnapshot(scaleOverride: 2.0)
        _ = c.takeExternalScrollChange()
        let space = ZeroKitChatController.bannerShownSpace
        #expect(space > 20)
        for (header, shift) in [(withBanner, space), (without, -space)] {
            let top = try #require(c.rowOnScreen(atY: 4))
            let before = c.scroll.offset
            c.applyPush(.apply(headerJSON: header, upserts: [], removed: []))
            _ = try v.captureHeadlessSnapshot(scaleOverride: 2.0)
            #expect(abs((c.screenTop(ofRow: top.id) ?? 0) - top.top) < 0.01, "the top row stays on screen")
            let change = try #require(c.takeExternalScrollChange())
            #expect(abs(change.shift - shift) < 0.01 && abs(change.offset - (before + shift)) < 0.01, "\(change)")
        }

        // At the start the banner takes its space above the first row: the content moves down.
        c.setExternalOffset(0, byUser: true)
        _ = try v.captureHeadlessSnapshot(scaleOverride: 2.0)
        _ = c.takeExternalScrollChange()
        let first = try #require(c.rowOnScreen(atY: 4))
        c.applyPush(.apply(headerJSON: withBanner, upserts: [], removed: []))
        _ = try v.captureHeadlessSnapshot(scaleOverride: 2.0)
        #expect(c.scroll.offset == 0)
        #expect(abs((c.screenTop(ofRow: first.id) ?? 0) - (first.top + space)) < 0.01)
    }

    /// Following at the end, the content growing keeps the end on screen: at rest the offset goes to the new end;
    /// while the scroll view moves (a finger past the end) it moves as far as the end did, so the motion runs on. When
    /// a motion comes to rest short of the end while following, the host is asked to go on to the end; the Latest pill
    /// asks it the same, and the controller does not move by itself.
    @Test func followingTheEndStaysOnScreenAsTheContentGrowsAndTheHostAnimatesToIt() throws {
        let (c, v, viewport) = try touchPane()
        func grow(_ id: String) throws -> ZeroKitChatController.ExternalScrollChange {
            c.applyPush(.apply(headerJSON: #"{"info":{"title":"Touch"}}"#, upserts: [#"{"id":"\#(id)","position":"\#(90000 + c.timeline.orderedEntries.count)","revision":"1","kind":"assistant_message","blocks":[{"type":"text","body":{"text":"More\n\nand more"}}]}"#], removed: []))
            for i in 1...90 { _ = c.step(dt: 1.0 / 120, viewportPt: viewport, now: 20 + Double(i) / 120) }
            _ = try v.captureHeadlessSnapshot(scaleOverride: 2.0)
            return try #require(c.takeExternalScrollChange())
        }
        let end = c.scroll.maxOffset
        let atRest = try grow("g1")
        #expect(c.scroll.maxOffset > end + 20)
        #expect(atRest.offset == c.scroll.maxOffset && abs(atRest.shift - (c.scroll.maxOffset - end)) < 0.01, "\(atRest)")

        c.isExternalScrollMoving = true
        c.setExternalOffset(c.scroll.maxOffset + 30, byUser: true)
        let end2 = c.scroll.maxOffset
        let moving = try grow("g2")
        #expect(c.isAutoFollow)
        #expect(abs(c.scroll.offset - (c.scroll.maxOffset + 30)) < 0.01, "as far past the end: \(c.scroll.offset) / \(c.scroll.maxOffset)")
        #expect(abs(moving.shift - (c.scroll.maxOffset - end2)) < 0.01)

        c.setExternalOffset(c.scroll.maxOffset - 20, byUser: true)
        c.setExternalOffset(c.scroll.maxOffset - 3, byUser: true)
        #expect(c.isAutoFollow, "toward the end within 8 pt of it")
        c.isExternalScrollMoving = false
        #expect(c.takeExternalScrollChange()?.animateTo == c.scroll.maxOffset, "on to the end")

        c.setExternalOffset(200, byUser: true)
        #expect(!c.isAutoFollow)
        c.handleAction(id: "latest-pill", pointPt: .zero, modifiers: [], clickCount: 1)
        #expect(c.isAutoFollow)
        #expect(c.takeExternalScrollChange()?.animateTo == c.scroll.maxOffset)
        for i in 1...60 { _ = c.step(dt: 1.0 / 120, viewportPt: viewport, now: 30 + Double(i) / 120) }
        #expect(c.scroll.offset == 200, "the scroll view animates, not the controller")
    }

    /// A find step while the host's scroll view moves: the host is told once to end its motion where the match is
    /// shown, also when the match is already on screen and nothing shifts. Typing the query does not end a motion.
    @Test func aFindStepTellsTheHostToEndItsMotion() throws {
        let (c, v, _) = try touchPane()
        c.updateSearchQuery("Message 39 line 2", jumpToFirst: true)
        _ = try v.captureHeadlessSnapshot(scaleOverride: 2.0)
        #expect(c.takeExternalScrollChange()?.stopsMotion != true, "typing does not end a motion")
        c.isExternalScrollMoving = true
        c.setExternalOffset(c.scroll.offset - 6, byUser: true)
        _ = c.takeExternalScrollChange()
        c.stepSearchMatch(delta: 1)
        let step = try #require(c.takeExternalScrollChange(), "the host is told")
        #expect(step.stopsMotion && step.offset == c.scroll.offset, "\(step)")
        #expect(c.takeExternalScrollChange() == nil, "once")
    }

    // MARK: - Tap targets, sideways zones and boxes

    private static func json(_ raw: String) -> String {
        let data = try! JSONSerialization.data(withJSONObject: [raw])
        return String(String(data: data, encoding: .utf8)!.dropFirst().dropLast())
    }

    /// Sixteen messages, one with a code block wider than the view (a sideways zone), then a shell call with a long
    /// output, open (a box that scrolls on its own); on touch, at the latest message.
    private func zonesPane() throws -> (ZeroKitChatController, ZeroKitCanvasView, CGSize) {
        let c = ZeroKitChatController(machineId: "m1", paneId: "p1", model: nil)
        c.inputIdiom = .touch
        var upserts: [String] = []
        for i in 0..<16 {
            upserts.append(#"{"id":"a\#(i)","position":"\#((i + 1) * 100)","revision":"1","kind":"assistant_message","blocks":[{"type":"text","body":{"text":"Message \#(i) line 1\n\nMessage \#(i) line 2"}}]}"#)
        }
        let code = "Wide code:\n\n```swift\nlet a = 1\nlet groups = segments.sorted(by: bySize).reduce(into: []) { out, s in out.append([s]) } // and a comment that runs on past the edge of the view\nlet b = 2\n```"
        upserts.append(#"{"id":"code1","position":"1700","revision":"1","kind":"assistant_message","blocks":[{"type":"text","body":{"text":\#(Self.json(code))}}]}"#)
        let longOut = (1...60).map { "output line \($0) from the shell" }.joined(separator: "\n")
        upserts.append(#"{"id":"tc2","position":"1800","revision":"1","turn_id":"t1","kind":"tool_call","call_id":"call-2","name":"run_command","tool_kind":"execute","state":"succeeded","display":{"type":"shell","command":"cat notes.txt","exit_code":0},"output":{"text":\#(Self.json(longOut))}}"#)
        c.applyPush(.apply(headerJSON: #"{"info":{"title":"Zones"}}"#, upserts: upserts, removed: []))
        let viewport = CGSize(width: 390, height: 900)
        let v = try canvas(c, viewport)
        _ = try v.captureHeadlessSnapshot(scaleOverride: 2.0)
        c.handleAction(id: "tool:tc2", pointPt: .zero, modifiers: [], clickCount: 1)
        _ = try v.captureHeadlessSnapshot(scaleOverride: 2.0)
        for i in 0..<120 { _ = c.step(dt: 1.0 / 120, viewportPt: viewport, now: 1 + Double(i) / 120) }
        c.snapToLatest()
        // Until the rows drawn have their measured heights and the conversation rests at the latest message, the
        // host's scroll view going where the controller asks.
        var now = 2.0
        for _ in 0..<8 {
            let before = c.scroll.offset
            if let target = c.takeExternalScrollChange()?.animateTo { c.setExternalOffset(target, byUser: true) }
            for _ in 0..<60 {
                now += 1.0 / 120
                _ = c.step(dt: 1.0 / 120, viewportPt: viewport, now: now)
            }
            _ = try v.captureHeadlessSnapshot(scaleOverride: 2.0)
            if c.scroll.offset == before && abs(c.scroll.offset - c.scroll.maxOffset) < 0.5 { break }
            if c.isAutoFollow { c.snapToLatest() }
        }
        #expect(abs(c.scroll.offset - c.scroll.maxOffset) < 0.5, "at rest at the latest message")
        return (c, v, viewport)
    }

    /// On touch every region that acts on a tap takes taps over at least 44 pt each way where it has room (the code
    /// block's 18 pt Copy button), holds its drawn rect, stays inside its clip and overlaps no other control; a tap
    /// just above the drawn button is the button's. With a pointer (the Mac) the regions are the drawn ones. The touch
    /// layout is its own (an answer keeps room under its line for its copy button's target), so a touch frame's
    /// regions are checked against that frame's drawn rects.
    @Test func onTouchControlsTakeTapsOverAFingersSizeAndWithAPointerTheirDrawnSize() throws {
        let (c, v, _) = try zonesPane()
        let touch = try v.captureHeadlessSnapshot(scaleOverride: 2.0).scene
        let touchDrawn = c.touchHitRegionsAsDrawn
        c.inputIdiom = .pointer
        let pointer = try v.captureHeadlessSnapshot(scaleOverride: 2.0).scene
        #expect(c.touchHitRegionsAsDrawn.isEmpty, "a pointer frame registers its drawn regions as they are")
        let pointerCopy = try #require(pointer.hitRegions.first { $0.id.hasPrefix("copy-code:") })
        #expect(abs(pointerCopy.rectPt.height - 18) < 0.001, "the Mac's size: \(pointerCopy.rectPt)")
        #expect(pointer.hitTest(pointPt: CGPoint(x: pointerCopy.rectPt.midX, y: pointerCopy.rectPt.minY - 10))?.id != pointerCopy.id)

        let drawn = try #require(touchDrawn.first { $0.id == pointerCopy.id })
        #expect(abs(drawn.rectPt.height - 18) < 0.001, "drawn at its own size on touch too: \(drawn.rectPt)")
        let sized = try #require(touch.hitRegions.first { $0.id == drawn.id })
        #expect(sized.rectPt.height >= 44 - 0.001 && sized.rectPt.width >= 44 - 0.001, "\(sized.rectPt)")
        #expect(sized.rectPt.contains(drawn.rectPt))
        let above = CGPoint(x: drawn.rectPt.midX, y: drawn.rectPt.minY - 10)
        #expect(touch.hitTest(pointPt: above)?.id == drawn.id)

        #expect(touch.hitRegions.map(\.id) == touchDrawn.map(\.id), "the same regions in the same order")
        let acting = touch.hitRegions.filter { $0.isEnabled && $0.isInteractive && ZeroKitTouchTargets.acts($0.role) }
        #expect(acting.count >= 2, "\(acting.map(\.id))")
        let drawnRects = Dictionary(touchDrawn.map { ($0.id, $0.rectPt) }, uniquingKeysWith: { a, _ in a })
        for (i, a) in acting.enumerated() {
            let own = try #require(drawnRects[a.id])
            let shown = a.clipRectPt.map { own.intersection($0) } ?? own
            if shown.isNull || shown.isEmpty {
                #expect(a.rectPt == own, "\(a.id) is not shown: its drawn rect")
                continue
            }
            #expect(a.rectPt.insetBy(dx: -0.5, dy: -0.5).contains(shown), "\(a.id) holds its shown rect")
            if let clip = a.clipRectPt { #expect(clip.insetBy(dx: -0.001, dy: -0.001).contains(a.rectPt), "\(a.id) in its clip") }
            // Controls drawn over each other (one on another) are not neighbours.
            for b in acting[(i + 1)...] where !(drawnRects[b.id] ?? .null).intersects(own) {
                let o = a.rectPt.intersection(b.rectPt)
                #expect(o.isNull || o.width < 0.001 || o.height < 0.001, "\(a.id) and \(b.id) overlap")
            }
        }
    }

    /// On touch a link inside a paragraph keeps its own line: a tap on the line above or below it is not the link's
    /// (the text around it keeps its taps), a tap on it or just past its end is.
    @Test func onTouchALinkInRunningTextKeepsItsOwnLine() throws {
        let c = ZeroKitChatController(machineId: "m1", paneId: "p1", model: nil)
        c.inputIdiom = .touch
        let text = "Read the first part of the notes, then follow [the guide](https://example.com/guide) to its end, where the steps for the index and the segments are listed one by one with what each of them does and why."
        c.applyPush(.apply(headerJSON: #"{"info":{"title":"Links"}}"#,
                           upserts: [#"{"id":"a1","position":"100","revision":"1","kind":"assistant_message","blocks":[{"type":"text","body":{"text":\#(Self.json(text))}}]}"#],
                           removed: []))
        let v = try canvas(c, CGSize(width: 390, height: 700))
        let scene = try v.captureHeadlessSnapshot(scaleOverride: 2.0).scene
        let links = scene.hitRegions.filter { $0.id.hasPrefix("link:") }
        let link = try #require(links.first, "\(scene.hitRegions.map(\.id))")
        #expect(link.rectPt.height < 24, "the link's own line: \(link.rectPt)")
        let line = link.rectPt.height
        for l in links {
            #expect(scene.hitTest(pointPt: CGPoint(x: l.rectPt.midX, y: l.rectPt.minY - line / 2))?.id != l.id, "the line above is not \(l.id)")
            #expect(scene.hitTest(pointPt: CGPoint(x: l.rectPt.midX, y: l.rectPt.maxY + line / 2))?.id != l.id, "the line below is not \(l.id)")
            #expect(scene.hitTest(pointPt: CGPoint(x: l.rectPt.midX, y: l.rectPt.midY))?.id == l.id)
        }
    }

    /// On touch a sideways zone and a box are drawn at the offsets the host's scroll views over them have, past their
    /// ends too (while those rubber-band); with a pointer the drawn offsets stay within the ends.
    @Test func zonesAndBoxesOnTouchAreDrawnWhereTheHostsScrollViewsHaveThem() throws {
        let (c, _, _) = try zonesPane()
        let zone = try #require(c.horizontalZones.first { $0.id.hasPrefix("code:") && $0.maxOffset > 150 })
        let box = try #require(c.nestedVerticalZones.first { $0.id == "tool-scroll:tc2:term" && $0.maxOffsetY > 100 })
        c.setExternalZoneOffset(zone.id, x: zone.maxOffset + 30)
        c.setExternalBoxOffset(box.id, y: -15)
        #expect(c.horizontalDrawOffset(zone.id, maxOffset: zone.maxOffset) == zone.maxOffset + 30)
        #expect(c.nestedDrawOffset(box.id, maxOffset: box.maxOffsetY) == -15)
        c.inputIdiom = .pointer
        #expect(c.horizontalDrawOffset(zone.id, maxOffset: zone.maxOffset) == zone.maxOffset)
        #expect(c.nestedDrawOffset(box.id, maxOffset: box.maxOffsetY) == 0)
    }
}
#endif
