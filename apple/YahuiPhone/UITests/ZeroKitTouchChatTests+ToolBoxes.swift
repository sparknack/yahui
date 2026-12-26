import UIKit
import XCTest

/// The boxes of opened tool calls on touch (`YAHUI_UITEST_DEMO_TOOLS`): a read of many lines, some wider than the
/// screen; a log held by reference read in small parts; a read that fails; an edit whose diff is longer than its first
/// rows. A vertical drag in a box scrolls the box, and at the box's end the next drag scrolls the chat; a sideways drag
/// scrolls the lines and never the chat; a diagonal drag goes one way only; the next part of a body is read as the
/// finger nears the end of what is read; Retry and "Show N more lines" take a finger.
extension ZeroKitTouchChatTests {
    struct Zone {
        let id: String
        let frame: CGRect
        let offset: Double
        let max: Double
    }

    /// The scroll views over the zones and boxes (`zz=id@x,y,w,h@offset/max;…`).
    func zoneList(_ s: [String: String]) -> [Zone] {
        (s["zz"] ?? "-").split(separator: ";").compactMap { part in
            let f = part.split(separator: "@").map(String.init)
            guard f.count == 3 else { return nil }
            let r = f[1].split(separator: ",").compactMap { Double($0) }
            let o = f[2].split(separator: "/").compactMap { Double($0) }
            guard r.count == 4, o.count == 2 else { return nil }
            return Zone(id: f[0], frame: CGRect(x: r[0], y: r[1], width: r[2], height: r[3]), offset: o[0], max: o[1])
        }
    }

    func zone(_ prefix: String, _ s: [String: String]? = nil) -> Zone? { zoneList(s ?? state()).first { $0.id.hasPrefix(prefix) } }

    /// The band of the chat between the top bar and the message box.
    /// (The Latest pill over the lowest part.)
    var band: (top: CGFloat, bottom: CGFloat) { (el("pane.tabCapsule").frame.maxY + 8, el("composer.box").frame.minY - 64) }

    /// Drags the chat until `e` is in the middle part of the band.
    func bringIntoMiddle(_ e: XCUIElement, _ chat: XCUIElement) {
        let x = chat.frame.midX
        for _ in 0..<8 {
            let b = band, mid = (b.top + b.bottom) / 2
            let y = e.exists ? e.frame.midY : b.bottom + 200
            if abs(y - mid) < (b.bottom - b.top) * 0.25 { return }
            let dy = max(-220, min(220, mid - y))
            let from = dy < 0 ? b.bottom - 10 : b.top + 10
            point(x, from).press(forDuration: 0.05, thenDragTo: point(x, from + dy), withVelocity: .slow, thenHoldForDuration: 0.3)
            atRest(chat)
        }
    }

    /// The long demo with the tool turn at its end.
    func openTools(_ theme: String, _ extra: [String: String] = [:]) -> XCUIElement {
        let chat = openChat(extra.merging(["YAHUI_UITEST_DEMO_TOOLS": "1"]) { a, _ in a }, theme: theme)
        atRest(chat)
        return chat
    }

    /// Opens tool call `id` (its turn's steps first, when they are folded) and brings its box whole into the band.
    @discardableResult
    func openTool(_ id: String, _ chat: XCUIElement, box prefix: String?) -> Zone? {
        if !region("tool:\(id)").exists, region("work:").exists { region("work:").tap(); atRest(chat) }
        let row = wait(region("tool:\(id)"), 5, "the tool call \(id)")
        let f = row.frame
        point(min(f.maxX - 30, f.minX + 60), f.midY).tap()
        atRest(chat)
        return prefix.flatMap { bringIntoBand($0, chat) }
    }

    /// Drags the chat beside the box `prefix` until the box is whole between the top bar and the message box.
    func bringIntoBand(_ prefix: String, _ chat: XCUIElement) -> Zone? {
        let x = chat.frame.midX
        for _ in 0..<10 {
            let b = band
            guard let z = zone(prefix) else {
                point(x, b.bottom - 40).press(forDuration: 0.05, thenDragTo: point(x, b.bottom - 240), withVelocity: .slow, thenHoldForDuration: 0.3)
                atRest(chat)
                continue
            }
            if z.frame.minY >= b.top && z.frame.maxY <= b.bottom { return z }
            // The box above the band: the content comes down (a drag down); below it: up. The finger beside the box.
            let down = z.frame.minY < b.top
            let need = down ? b.top - z.frame.minY + 30 : z.frame.maxY - b.bottom + 30
            let room = down ? (b.bottom - max(z.frame.maxY, b.top)) : (min(z.frame.minY, b.bottom) - b.top)
            let travel = min(need, max(60, room - 20))
            let from = down ? max(z.frame.maxY, b.top) + 10 : min(z.frame.minY, b.bottom) - 10
            point(x, from).press(forDuration: 0.05, thenDragTo: point(x, from + (down ? travel : -travel)), withVelocity: .slow,
                                 thenHoldForDuration: 0.3)
            atRest(chat)
        }
        XCTFail("the box \(prefix) between the bars: \(zone(prefix).map { "\($0.frame)" } ?? "not drawn")")
        return zone(prefix)
    }

    /// A slow drag inside `z` by `dy` (and `dx`), held at its end so nothing flings.
    func drag(in z: Zone, dx: CGFloat = 0, dy: CGFloat, at fx: CGFloat = 0.5) {
        let x = z.frame.minX + z.frame.width * fx
        let from = CGPoint(x: x - dx / 2, y: z.frame.midY - dy / 2)
        point(from.x, from.y).press(forDuration: 0.05, thenDragTo: point(from.x + dx, from.y + dy), withVelocity: .slow,
                                    thenHoldForDuration: 0.3)
    }

    /// A vertical drag in a read box scrolls the box while it has room that way, the chat staying; at the box's end
    /// the next drag that way scrolls the chat, the box staying at its end; back the other way the box scrolls again.
    func testToolBoxScrollsThenHandsTheDragToTheChat() { handOffPass() }

    private func handOffPass(_ extra: [String: String] = [:]) {
        let chat = openTools("light", extra)
        guard var box = openTool("tr1", chat, box: "tool-scroll:tr1") else { return }
        XCTAssertGreaterThan(box.max, 200, "the read's box scrolls: \(box)")
        XCTAssertEqual(box.offset, 0, accuracy: 0.5)
        // A row opened while the chat follows its end keeps the end at the message box, and the read is the last turn:
        // a drag under the box brings the chat away from its end, the box staying whole between the bars, so the chat
        // has room to take the drag at the box's end.
        let travel = min(120, band.bottom - box.frame.maxY - 10)
        XCTAssertGreaterThan(travel, 90, "room under the box: \(box)")
        point(chat.frame.midX, box.frame.maxY + 5).press(forDuration: 0.05, thenDragTo: point(chat.frame.midX, box.frame.maxY + 5 + travel),
                                                         withVelocity: .slow, thenHoldForDuration: 0.3)
        atRest(chat)
        var s = state()
        box = zone("tool-scroll:tr1", s)!
        let y0 = num(s, "y")
        XCTAssertGreaterThan(num(s, "max") - y0, 70, "the chat has room past the box: \(s["max"] ?? "")")
        XCTAssertLessThanOrEqual(box.frame.maxY, band.bottom, "the box still whole above the message box: \(box)")

        // Up inside the box: the box moves with the finger, the chat stays.
        drag(in: box, dy: -box.frame.height * 0.5)
        atRest(chat)
        s = state()
        box = zone("tool-scroll:tr1", s)!
        XCTAssertEqual(box.offset, Double(box.frame.height) * 0.5, accuracy: Double(box.frame.height) * 0.2, "the box followed the finger")
        XCTAssertEqual(num(s, "y"), y0, accuracy: 0.5, "the chat stayed")

        // On to the box's end: drags up inside it until it is there; the chat stays all along.
        for _ in 0..<12 where box.offset < box.max - 0.5 {
            drag(in: box, dy: -box.frame.height * 0.7)
            atRest(chat)
            s = state()
            box = zone("tool-scroll:tr1", s)!
            XCTAssertEqual(num(s, "y"), y0, accuracy: 0.5, "the chat stayed while the box had room")
        }
        XCTAssertEqual(box.offset, box.max, accuracy: 0.5, "the box at its end")
        shot("toolbox-end-light")

        // At its end, the next drag up scrolls the chat; the box stays at its end.
        drag(in: box, dy: -120)
        atRest(chat)
        s = state()
        XCTAssertGreaterThan(num(s, "y"), y0 + 60, "the chat took the drag at the box's end")
        box = zone("tool-scroll:tr1", s) ?? box
        XCTAssertEqual(box.offset, box.max, accuracy: 0.5, "the box stayed at its end")
        let y1 = num(s, "y")

        // Down inside it: the box has room that way and scrolls; the chat stays.
        box = bringIntoBand("tool-scroll:tr1", chat) ?? box
        let y2 = num(state(), "y")
        drag(in: box, dy: 120)
        atRest(chat)
        s = state()
        XCTAssertLessThan(zone("tool-scroll:tr1", s)!.offset, box.max - 60, "the box scrolled back")
        XCTAssertEqual(num(s, "y"), y2, accuracy: 0.5, "the chat stayed")
        _ = y1
    }

    /// A sideways drag in a read box scrolls its lines, never the chat or the box; a diagonal drag goes the way it
    /// moves most and only that way.
    private func sidewaysPass(_ theme: String, full: Bool, _ extra: [String: String] = [:]) {
        let chat = openTools(theme, extra)
        guard let box = openTool("tr1", chat, box: "tool-scroll:tr1") else { return }
        guard let lines = zone("tool-h:") else { return XCTFail("the read's lines scroll sideways: \(state()["zz"] ?? "")") }
        let y0 = num(state(), "y")
        drag(in: lines, dx: -160, dy: 0, at: 0.6)
        atRest(chat)
        var s = state()
        XCTAssertGreaterThan(zone("tool-h:", s)!.offset, 100, "the lines moved sideways")
        XCTAssertEqual(zone("tool-scroll:tr1", s)!.offset, box.offset, accuracy: 0.5, "the box did not move down")
        XCTAssertEqual(num(s, "y"), y0, accuracy: 0.5, "the chat stayed")
        Thread.sleep(forTimeInterval: 0.8)
        shot("toolbox-sideways-\(theme)")
        guard full else { return }

        // Mostly sideways, a little down: sideways only.
        let h1 = zone("tool-h:", s)!.offset
        drag(in: lines, dx: 140, dy: 50, at: 0.6)
        atRest(chat)
        s = state()
        XCTAssertLessThan(zone("tool-h:", s)!.offset, h1 - 60, "the diagonal moved the lines sideways")
        XCTAssertEqual(zone("tool-scroll:tr1", s)!.offset, box.offset, accuracy: 0.5, "and not the box")
        XCTAssertEqual(num(s, "y"), y0, accuracy: 0.5, "nor the chat")

        // Mostly up, a little sideways: the box only.
        let h2 = zone("tool-h:", s)!.offset
        drag(in: lines, dx: -50, dy: -140, at: 0.6)
        atRest(chat)
        s = state()
        XCTAssertGreaterThan(zone("tool-scroll:tr1", s)!.offset, box.offset + 60, "the diagonal scrolled the box")
        XCTAssertEqual(zone("tool-h:", s)!.offset, h2, accuracy: 0.5, "and not the lines")
        XCTAssertEqual(num(s, "y"), y0, accuracy: 0.5, "nor the chat")
    }

    func testToolBoxScrollsSidewaysAndADiagonalGoesOneWay() { sidewaysPass("light", full: true) }
    func testToolBoxSidewaysDark() { sidewaysPass("dark", full: false) }

    /// A log read in parts: the box holds what is read; as the finger brings the box near its end the next part is
    /// read, and the box grows.
    private func partsPass(_ theme: String, full: Bool) {
        let chat = openTools(theme)
        guard var box = openTool("tr2", chat, box: "tool-scroll:tr2") else { return }
        Thread.sleep(forTimeInterval: 0.6)
        box = zone("tool-scroll:tr2") ?? box
        let first = box.max
        XCTAssertGreaterThan(first, 100, "the first part fills more than the box: \(box)")
        drag(in: box, dy: -box.frame.height * 0.5, at: 0.08)
        atRest(chat)
        Thread.sleep(forTimeInterval: 0.5)
        shot("toolbody-parts-\(theme)")
        guard full else { return }
        var grew = 0, last = first
        for _ in 0..<14 where grew < 2 {
            box = zone("tool-scroll:tr2") ?? box
            drag(in: box, dy: -box.frame.height * 0.75, at: 0.08)
            atRest(chat)
            Thread.sleep(forTimeInterval: 0.4)
            if let z = zone("tool-scroll:tr2"), z.max > last + 50 { grew += 1; last = z.max }
        }
        XCTAssertGreaterThanOrEqual(grew, 2, "two more parts read as the finger neared the end: \(first) → \(last)")
    }

    func testToolBodyReadsItsNextPartAsTheFingerNearsTheEnd() { partsPass("light", full: true) }
    func testToolBodyPartsDark() { partsPass("dark", full: false) }

    /// Retry under a failed read and "Show N more lines" under a long diff take taps over 44 pt.
    func testRetryAndShowMoreAreFingerSized() {
        let chat = openTools("light")
        openTool("tr3", chat, box: nil)
        let retry = wait(region("content-retry:tr3"), 5, "Retry")
        bringIntoMiddle(retry, chat)
        XCTAssertGreaterThanOrEqual(retry.frame.height, 43.5, "Retry's touch height: \(retry.frame)")
        XCTAssertGreaterThanOrEqual(retry.frame.width, 43.5, "Retry's touch width: \(retry.frame)")
        let before = state()
        point(retry.frame.midX, retry.frame.minY + 3).tap()
        let tapped = state()
        XCTAssertTrue((tapped["lastTap"] ?? "").hasPrefix("content-retry:tr3"), "a tap near Retry's edge retried: \(tapped["lastTap"] ?? "")")
        XCTAssertEqual(int(tapped["taps"]), int(before["taps"]) + 1)
        shot("toolbox-retry-light")

        openTool("te1", chat, box: nil)
        let more = region("tool-more:")
        bringIntoMiddle(more, chat)
        wait(more, 5, "Show more lines")
        XCTAssertGreaterThanOrEqual(more.frame.height, 43.5, "Show more's touch height: \(more.frame)")
        point(more.frame.midX, more.frame.maxY - 3).tap()
        XCTAssertTrue((state()["lastTap"] ?? "").hasPrefix("tool-more:"), "a tap near its edge showed more")
    }
}
