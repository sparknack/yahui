import AppState
import CoreGraphics
import Foundation
import Testing
@testable import ChatHost
#if os(macOS)
import AppKit
import DesignSystem
import ZeroKitCore
import ZeroKitMac
#endif

@Suite("Sent messages at the conversation's end", .serialized)
struct ZeroKitOutboxRowsTests {
    private func entry(_ id: String, _ kind: String = "prompt.submit", receipt: String, text: String? = "Rebuild the index",
                       queue: String? = nil, unseen: Bool = false, unconfirmed: String? = nil, typed: Bool = false,
                       overridable: Bool = false) -> OutboxEntryValue {
        OutboxEntryValue(commandId: id, kind: kind, text: text, receipt: receipt, reason: receipt == "refused" ? "agent_busy" : nil,
                         typed: typed, queue: queue, unseen: unseen, unconfirmed: unconfirmed, overridable: overridable)
    }

    /// A record of user messages (id, position, text, delivery).
    private func record(_ messages: [(String, Int, String, String?)]) -> [ZeroKitChatTimeline.Entry] {
        let timeline = ZeroKitChatTimeline()
        timeline.apply(.apply(headerJSON: "{}", upserts: messages.map { Self.userItem($0.0, $0.1, $0.2, delivery: $0.3) }, removed: []))
        return timeline.orderedEntries
    }

    private func drawn(_ sends: inout ZeroKitSends, record: [ZeroKitChatTimeline.Entry] = []) -> ZeroKitSends.Drawn {
        sends.drawn(entries: record, turn: { _ in nil }, now: Date())
    }

    private static let at = "2026-01-02T03:04:05.000Z"

    private static func userItem(_ id: String, _ pos: Int, _ text: String, delivery: String? = nil) -> String {
        let d = delivery.map { #","delivery":"\#($0)""# } ?? ""
        return #"{"id":"\#(id)","position":"\#(pos)","revision":"1","kind":"user_message"\#(d),"blocks":[{"type":"text","body":{"text":"\#(text)"}}]}"#
    }

    /// A time a few seconds ago, as the protocol writes it: the pictures' timers are short.
    static func secondsAgo(_ n: Double) -> String {
        let f = ISO8601DateFormatter()
        f.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        return f.string(from: Date().addingTimeInterval(-n))
    }

    private static func assistantItem(_ id: String, _ pos: Int, _ text: String) -> String {
        #"{"id":"\#(id)","position":"\#(pos)","revision":"1","kind":"assistant_message","blocks":[{"type":"text","body":{"text":"\#(text)"}}]}"#
    }

    /// The conversation the harness opens on: eight answers.
    static let answers = (0..<8).map { assistantItem("a\($0)", ($0 + 1) * 100, "Answer \($0): the index was rebuilt and every shard checked.") }

    @Test func eachStateIsAMarkOnOneBubble() {
        let outbox = [
            entry("pending", receipt: "pending", text: "pending"),
            entry("delivered", receipt: "delivered", text: "delivered"),
            entry("shown", receipt: "delivered", text: "shown"),
            entry("queued", receipt: "delivered", text: "queued", queue: "queued"),
            entry("steer", receipt: "delivered", text: "steer", queue: "steer"),
            entry("unseen", receipt: "delivered", text: "unseen", unseen: true),
            entry("unconfirmed", receipt: "delivered", text: "unconfirmed", unconfirmed: "source_lost"),
            entry("unknown", receipt: "unknown", text: "unknown"),
            entry("typed", receipt: "unknown", text: "typed", typed: true),
            entry("refused", receipt: "refused", text: "refused", overridable: true),
            entry("stop", "agent.interrupt", receipt: "unknown", text: nil),
        ]
        var sends = ZeroKitSends()
        sends.outbox(outbox, working: false, last: nil, now: Date(), at: Self.at)
        let b = drawn(&sends, record: record([("u1", 100, "shown", nil), ("u2", 200, "unconfirmed", nil)])).bubbles
        // Only the delivered prompt the record shows goes; an unconfirmed one stays though its text is there.
        #expect(b.map(\.id) == ["pending", "delivered", "queued", "steer", "unseen", "unconfirmed", "unknown", "typed", "refused"].map { "sent:\($0)" })
        #expect(b.map(\.mark) == [.pending, .delivered, .queued, .steer, .unseen, .unconfirmed, .unknown, .typed, .refused])
        #expect(b.map(\.held) == [false, false, true, true, false, false, false, false, false])
        let words = b.map { $0.word(agentName: "Example") }
        #expect(words[0] == nil && words[1] == nil)
        #expect(Array(words[2...7]) == ["Queued", "Steering", "Not in the conversation", "Couldn't confirm delivery", "Result unknown",
                                        "Typed, not submitted · still in Example's input box"])
        #expect(words[8]?.hasPrefix("Not sent · ") == true)
        var caps = ZeroKitChatTimeline.CapabilitiesState()
        caps.available = ["agent.steer", "agent.edit_queued"]
        let acts = b.map { $0.actions(caps, boxEmpty: true).map(\.label) }
        #expect(acts == [[], [], ["Send now", "Edit"], [], ["Dismiss"], ["Retry", "Dismiss"], ["Check status", "Unblock"],
                         ["Open terminal", "Unblock"], ["Send anyway", "Edit", "Dismiss"]])
        // Edit of a refused one only while the box is empty.
        #expect(b[8].actions(caps, boxEmpty: false).map(\.label) == ["Send anyway", "Dismiss"])
        // A command that is not a prompt stays a row of its own.
        #expect(ZeroKitOutboxRows.rows(outbox).map(\.commandId) == ["stop"])
    }

    @Test func aLocalSendIsOneBubbleFromTheClickUntilTheRecordShowsIt() {
        let old = entry("old", receipt: "unknown", text: "Earlier")
        var sends = ZeroKitSends()
        sends.outbox([old], working: false, last: nil, now: Date(), at: Self.at)
        let id = sends.begin("Rebuild the index", attachments: [SentAttachment(attachmentId: "att-1", name: "notes.txt", size: 8, mime: "text/plain",
                                                                         path: "/tmp/notes.txt")], at: Self.at, working: false,
                             outbox: [old], last: ZeroKitChatTimeline.PositionKey("100"))
        // Before its entry is seen: pending, at the end.
        #expect(drawn(&sends).bubbles.map(\.id) == ["sent:old", id])
        // Its entry seen (not in the outbox at the click): the same bubble, marked by the entry.
        sends.outbox([old, entry("c1", receipt: "delivered")], working: false, last: ZeroKitChatTimeline.PositionKey("100"), now: Date(), at: Self.at)
        let b = drawn(&sends).bubbles
        #expect(b.map(\.id) == ["sent:old", id])
        #expect(b[1].mark == .delivered && b[1].attachments.map(\.name) == ["notes.txt"] && b[1].sentAt == Self.at)
        // A message of its text recorded before the click is not it; one recorded after it takes its place.
        #expect(drawn(&sends, record: record([("u0", 100, "Rebuild the index", nil)])).bubbles.map(\.id) == ["sent:old", id])
        let shown = drawn(&sends, record: record([("u0", 100, "Rebuild the index", nil), ("u1", 200, "Rebuild the index", nil)]))
        #expect(shown.bubbles.map(\.id) == ["sent:old"] && shown.replaced == ["u1": id])
    }

    @Test func aMessageTheAgentTookFromItsQueueKeepsItsLineUntilTheRecordShowsIt() {
        var sends = ZeroKitSends()
        sends.outbox([entry("c1", receipt: "delivered", queue: "queued")], working: true, last: nil, now: Date(), at: Self.at)
        sends.outbox([entry("c1", receipt: "delivered")], working: true, last: nil, now: Date(), at: Self.at)
        let b = drawn(&sends).bubbles
        #expect(b.map(\.mark) == [.taken] && b[0].held)
        #expect(b[0].word(agentName: "Example") == "Queued" && b[0].actions(.init(), boxEmpty: true).isEmpty)
        #expect(drawn(&sends, record: record([("u1", 100, "Rebuild the index", "queued")])).bubbles.isEmpty)
    }

    @Test func aMessageTheAgentHoldsOfOtherOriginIsAHeldBubble() {
        let q = [ZeroKitQueuedMessage(id: "q1", text: "From elsewhere", delivery: "queued", commandId: nil),
                 ZeroKitQueuedMessage(id: "q2", text: "Rebuild the index", delivery: "queued", commandId: "c1")]
        let outbox = [entry("c1", receipt: "delivered", queue: "queued")]
        var sends = ZeroKitSends()
        sends.outbox(outbox, working: true, last: nil, now: Date(), at: Self.at)
        let b = drawn(&sends).bubbles + ZeroKitOutboxRows.queued(q, outbox: outbox)
        #expect(b.map(\.id) == ["sent:c1", "sent:q:q1"])
        #expect(b.allSatisfy(\.held) && b.map(\.mark) == [.queued, .queued])
    }

    /// A long message sent while the agent works, which the agent shows cut: the source ties its held message to the
    /// send (`command_id`, the send's whole text), so it is one bubble, the whole text, "Queued" with Send now and
    /// Edit. A held message shown cut that no send is known for (`text_cut`) is drawn as shown, with Send now only:
    /// its text is not the message's.
    @Test func aHeldMessageTiedToItsSendIsOneBubbleAndACutOneOffersNoEdit() {
        let whole = "Tidy the drawer: pens on the left, pencils in the middle, erasers on the right, and the clips in the box."
        let caps = ZeroKitChatTimeline.CapabilitiesState(available: ["agent.steer", "agent.edit_queued"])
        let outbox = [entry("c1", receipt: "delivered", text: whole, queue: "queued")]
        let tied = [ZeroKitQueuedMessage(id: "screen:0", text: whole, delivery: "queued", commandId: "c1")]
        var sends = ZeroKitSends()
        sends.outbox(outbox, working: true, last: nil, now: Date(), at: Self.at)
        let one = drawn(&sends).bubbles + ZeroKitOutboxRows.queued(tied, outbox: outbox)
        #expect(one.map(\.id) == ["sent:c1"] && one[0].text == whole)
        #expect(one[0].word(agentName: "Example") == "Queued" && one[0].actions(caps, boxEmpty: true).map(\.label) == ["Send now", "Edit"])
        var cut = ZeroKitQueuedMessage(id: "screen:1", text: "Water the plants on the sill and th...", delivery: "queued", commandId: nil)
        cut.textCut = true
        let parsed = ZeroKitQueuedMessage.parse(["id": "screen:1", "delivery": "queued", "text": ["text": cut.text], "text_cut": true], index: 1)
        #expect(parsed == cut)
        let other = ZeroKitOutboxRows.queued([cut], outbox: outbox)
        #expect(other.map(\.text) == [cut.text] && other[0].actions(caps, boxEmpty: true).map(\.label) == ["Send now"])
        cut.textCut = false
        #expect(ZeroKitOutboxRows.queued([cut], outbox: outbox)[0].actions(caps, boxEmpty: true).map(\.label) == ["Send now", "Edit"])
    }

    /// The record shows a send by the first user message with its text recorded after it was sent.
    @Test func theRecordShowsASendByAUserMessageWithItsTextAfterItWasSent() {
        let messages = record([("u1", 100, "Rebuild the index", nil), ("u2", 300, "  Rebuild   the\\nindex ", nil)])
        for (last, shown) in [(nil, "u1"), ("100", "u2"), ("300", nil)] as [(String?, String?)] {
            var sends = ZeroKitSends()
            sends.outbox([entry("d", receipt: "delivered")], working: false, last: last.map(ZeroKitChatTimeline.PositionKey.init), now: Date(), at: Self.at)
            #expect(drawn(&sends, record: messages).replaced == (shown.map { ["\($0)": "sent:d"] } ?? [:]), "after \(last ?? "nothing")")
        }
        var held = ZeroKitSends()
        held.outbox([entry("q", receipt: "delivered", queue: "queued")], working: true, last: nil, now: Date(), at: Self.at)
        #expect(drawn(&held, record: messages).replaced.isEmpty)
    }

    /// A message the agent holds is shown only by a message the record tags as taken while it worked, and each
    /// message shows one send: a second send of the same text stays.
    @Test func aHeldSendIsShownOnlyByATaggedMessageAndEachMessageShowsOneSend() {
        let held = [entry("q1", receipt: "delivered", queue: "queued"), entry("q2", receipt: "delivered", queue: "queued")]
        var sends = ZeroKitSends()
        sends.outbox(held, working: true, last: nil, now: Date(), at: Self.at)
        let tagged = record([("a1", 100, "Working", nil), ("u1", 200, "Rebuild the index", "queued")])
        #expect(drawn(&sends, record: tagged).replaced == ["u1": "sent:q1"])
        var untaggedSends = ZeroKitSends()
        untaggedSends.outbox(held, working: true, last: nil, now: Date(), at: Self.at)
        let untagged = record([("u1", 200, "Rebuild the index", nil)])
        #expect(drawn(&untaggedSends, record: untagged).replaced.isEmpty)
        // Two delivered sends of one text and one message: one of them is shown.
        var two = ZeroKitSends()
        two.outbox([entry("d1", receipt: "delivered"), entry("d2", receipt: "delivered")], working: false, last: nil, now: Date(), at: Self.at)
        #expect(drawn(&two, record: untagged).replaced.count == 1)
    }

    #if os(macOS)
    // MARK: - The controller

    static let agentHeader = #""conversation":{"agent":{"name":"Example"}},"capabilities":{"available":["prompt.submit","agent.steer","agent.edit_queued"],"unavailable":{}},"info":{"title":"Outbox"}"#

    static func header(working: Bool, since: String = secondsAgo(4), queue: String = "[]") -> String {
        "{\(agentHeader),\"live\":{\"activity\":{\"state\":\"\(working ? "working" : "idle")\",\"since\":\"\(since)\"},\"queue\":\(queue)}}"
    }

    @MainActor
    final class Harness {
        let c = ZeroKitChatController(machineId: "m1", paneId: "p1", model: nil)
        let canvas: ZeroKitCanvasView
        let viewport: CGSize
        var now: CFTimeInterval = 1000
        /// The sends' clock (`ZeroKitChatController.clock`): it moves only when a test moves it.
        var time = Date()
        /// The pictures' scale (1 where only the layout is read).
        var scale: Float = 2.0

        /// `canvas`: one to draw into again (many runs of one test), else a new one.
        init(width: CGFloat = 720, light: Bool = true, working: Bool = false, canvas shared: ZeroKitCanvasView? = nil) throws {
            viewport = CGSize(width: width, height: 480)
            c.theme = Theme.system(for: light ? .light : .dark)
            c.applyPush(.apply(headerJSON: ZeroKitOutboxRowsTests.header(working: working), upserts: ZeroKitOutboxRowsTests.answers, removed: []))
            canvas = try shared ?? ZeroKitCanvasView(frame: NSRect(origin: .zero, size: viewport))
            canvas.isLightMode = light
            canvas.controller = c
            c.canvasView = canvas
            canvas.layoutSubtreeIfNeeded()
            c.clock = { [weak self] in self?.time ?? Date() }
            c.snapToLatest()
        }

        /// One frame, then (settle) the motion to its end; the hit ids.
        @discardableResult
        func draw(settle: Bool = true, shot: String? = nil) throws -> Set<String> {
            var snap = try canvas.captureHeadlessSnapshot(scaleOverride: scale)
            if settle {
                for _ in 0..<90 { _ = c.step(dt: 1.0 / 60.0, viewportPt: viewport, now: now); now += 1.0 / 60.0 }
                snap = try canvas.captureHeadlessSnapshot(scaleOverride: scale)
            }
            if let shot { save(snap.image, shot) }
            return Set(snap.scene.hitRegions.map(\.id))
        }

        func push(_ headerJSON: String, _ upserts: [String] = []) { c.applyPush(.apply(headerJSON: headerJSON, upserts: upserts, removed: [])) }

        /// The sends' clock reads `t`, and what the controller's wake at `t` does follows (a layout again).
        func at(_ t: Date) {
            time = t
            c.timeline.bumpLayoutRevision()
            c.requestRender()
        }

        /// The last three rows: (id, top from the content's end, height, alpha).
        var tail: [(id: String, fromEnd: Float, height: Float, alpha: Float)] {
            c.cachedRows.suffix(3).compactMap { r in frame(r.id).map { (r.id, $0.fromEnd, $0.height, $0.alpha) } }
        }

        /// Row `id`'s frame as laid out, on screen or below it while the view rises: (top from the content's end,
        /// height, alpha).
        func frame(_ id: String) -> (fromEnd: Float, height: Float, alpha: Float)? {
            guard let last = c.cachedRows.last, let end = c.rowReadingForTesting(last.id)?.bottom,
                  let r = c.rowReadingForTesting(id) else { return nil }
            return (end - r.top, r.bottom - r.top, r.alpha)
        }

        var workingLine: (label: String, since: String?)? {
            for r in c.cachedRows { if case .workingStatus(let l, _, let s) = r.entry.kind { return (l, s) } }
            return nil
        }

        private func save(_ image: CGImage, _ name: String) {
            guard let dir = ProcessInfo.processInfo.environment["YAHUI_SEND_SHOTS_DIR"], !dir.isEmpty,
                  let ctx = CGContext(data: nil, width: image.width, height: image.height, bitsPerComponent: 8, bytesPerRow: 0,
                                      space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue) else { return }
            let light = c.theme.appearance == .light
            ctx.setFillColor(light ? CGColor(red: 1, green: 1, blue: 1, alpha: 1) : CGColor(red: 0.11, green: 0.11, blue: 0.12, alpha: 1))
            ctx.fill(CGRect(x: 0, y: 0, width: image.width, height: image.height))
            ctx.draw(image, in: CGRect(x: 0, y: 0, width: image.width, height: image.height))
            guard let flat = ctx.makeImage(), let png = ZeroKitRichBlockRasterizer.encodePNG(flat) else { return }
            try? FileManager.default.createDirectory(atPath: dir, withIntermediateDirectories: true)
            try? png.write(to: URL(fileURLWithPath: dir).appendingPathComponent("\(name).png"))
        }
    }

    /// The ordinary send: click → pending → delivered → 0.4 s → working → the record shows it. At the click only the
    /// bubble, dim; delivered, full; `waitingDelay` after the delivery with no word of work, "Waiting for Example…"
    /// under it, no timer, in its own look from its first frame; working, the same row in its frame becomes the
    /// working line timed from the live state; the record's message takes the bubble's frame at full strength.
    @MainActor
    @Test func theOrdinarySendBringsItsLineAfterTheDeliveryAndWorkTakesItsRow() throws {
        for (light, width) in [(true, CGFloat(720)), (false, CGFloat(380))] {
            let h = try Harness(width: width, light: light)
            let tag = "\(light ? "light" : "dark")-\(Int(width))"
            try h.draw()
            let before = h.c.cachedRows.map(\.id)
            let sid = h.c.beginSend("Rebuild the index", attachments: [])
            try h.draw(settle: false)
            #expect(h.c.cachedRows.map(\.id) == before + [sid], "the click: the bubble alone")
            #expect((h.frame(sid)?.alpha ?? 1) < 0.7, "dim until delivered")
            try h.draw(shot: "ordinary-1-click-\(tag)")
            h.c.applyPush(.outbox([entry("c1", receipt: "pending")]))
            h.c.endSend(sid, receipt: SendReceipt(receipt: "pending", commandId: "c1"), withdraw: true)
            try h.draw(shot: "ordinary-2-pending-\(tag)")
            #expect(h.c.cachedRows.map(\.id) == before + [sid], "pending: no line")
            let delivered = h.time
            h.c.applyPush(.outbox([entry("c1", receipt: "delivered")]))
            try h.draw(shot: "ordinary-3-delivered-\(tag)")
            #expect(h.c.cachedRows.map(\.id) == before + [sid] && (h.frame(sid)?.alpha ?? 0) > 0.99, "delivered: full, no line")
            h.at(delivered.addingTimeInterval(0.39))
            try h.draw()
            #expect(h.c.cachedRows.map(\.id) == before + [sid], "0.39 s after the delivery: no line")
            h.at(delivered.addingTimeInterval(ZeroKitSends.waitingDelay))
            try h.draw(settle: false)
            #expect(h.c.cachedRows.map(\.id) == before + [sid, "working"], "0.4 s after the delivery: the line")
            #expect(h.workingLine?.label == "Waiting for Example…" && h.workingLine?.since == nil, "waiting, no timer")
            #expect((h.frame("working")?.alpha ?? 0) > 0.99, "no fade")
            try h.draw(shot: "ordinary-4-waiting-\(tag)")
            let bubble = try #require(h.frame(sid)), line = try #require(h.frame("working"))
            func same(_ step: String, recorded: String? = nil) throws {
                let b = try #require(h.frame(recorded ?? sid), "\(step)"), w = try #require(h.frame("working"), "\(step)")
                #expect(b.fromEnd == bubble.fromEnd && b.height == bubble.height, "\(step): the bubble's frame")
                #expect(w.fromEnd == line.fromEnd && w.height == line.height && w.alpha > 0.99, "\(step): the line's frame")
                #expect(h.c.cachedRows.map(\.id) == before + [recorded ?? sid, "working"], "\(step): the rows")
            }
            let since = Self.secondsAgo(0)
            h.push(Self.header(working: true, since: since))
            try h.draw(settle: false)
            try same("working, first frame")
            #expect(h.workingLine?.since == since, "timed from the live state")
            try h.draw(shot: "ordinary-5-working-\(tag)")
            try same("working")
            h.push(Self.header(working: true, since: since), [Self.userItem("u-new", 5000, "Rebuild the index")])
            try h.draw(settle: false)
            #expect((h.frame("u-new")?.alpha ?? 0) > 0.99)
            try same("recorded, first frame", recorded: "u-new")
            try h.draw(shot: "ordinary-6-recorded-\(tag)")
            try same("recorded", recorded: "u-new")
            #expect(h.workingLine?.since == since)
        }
    }

    /// What the line of a send does in each case, the sends' clock driven (the delivery at `t`).
    enum LineCase: String, CaseIterable, Sendable {
        /// Working at t + 0.2: the working line comes at once; t + 0.4 changes nothing.
        case workingBeforeTheWait
        /// Working before any delivery: the working line comes at once; the delivery and t + 0.4 change nothing.
        case workingBeforeTheDelivery
        /// Waiting from t + 0.4, then the record shows the message's turn running: the working line in place, timed
        /// from the turn's start.
        case theRecordShowsTheTurnRunning
        /// Refused (the text stays in the box): never a line.
        case refused
        /// Sent while the agent works: the live state's line above the held bubble, nothing else.
        case held
        /// Waiting from t + 0.4, no word of work: gone at t + 30.4.
        case noWork
    }

    @MainActor
    @Test(arguments: LineCase.allCases)
    func theLineOfASend(_ k: LineCase) throws {
        let h = try Harness(working: k == .held)
        try h.draw()
        // A working agent's line is at the end before the send too.
        let before = h.c.cachedRows.map(\.id).filter { $0 != "working" }
        let sid = h.c.beginSend("Rebuild the index", attachments: [])
        h.c.applyPush(.outbox([entry("c1", receipt: k == .refused ? "refused" : "pending")]))
        try h.draw()
        let ids = { h.c.cachedRows.map(\.id) }
        let t = h.time.addingTimeInterval(0.3)
        func deliver() {
            h.at(t)
            h.c.applyPush(.outbox([entry("c1", receipt: "delivered", queue: k == .held ? "queued" : nil)]))
        }
        switch k {
        case .workingBeforeTheWait, .workingBeforeTheDelivery:
            if k == .workingBeforeTheWait {
                deliver()
                h.at(t.addingTimeInterval(0.2))
            }
            #expect(ids() == before + [sid], "\(k): no line before")
            let since = Self.secondsAgo(0)
            h.push(Self.header(working: true, since: since))
            try h.draw(settle: false)
            #expect(ids() == before + [sid, "working"] && h.workingLine?.since == since, "\(k): the working line at once")
            #expect((h.frame("working")?.alpha ?? 0) > 0.99, "\(k): no fade")
            try h.draw()
            let line = try #require(h.frame("working"))
            if k == .workingBeforeTheDelivery { deliver() }
            h.at(t.addingTimeInterval(ZeroKitSends.waitingDelay))
            try h.draw(settle: false)
            #expect(ids() == before + [sid, "working"] && h.workingLine?.since == since, "\(k): t + 0.4 changes nothing")
            #expect(h.frame("working").map { $0.fromEnd == line.fromEnd && $0.alpha > 0.99 } == true, "\(k): in place")
        case .theRecordShowsTheTurnRunning:
            deliver()
            h.at(t.addingTimeInterval(ZeroKitSends.waitingDelay))
            try h.draw()
            #expect(ids() == before + [sid, "working"] && h.workingLine?.since == nil, "\(k): waiting")
            let line = try #require(h.frame("working"))
            h.push(Self.header(working: false, turn: true), [Self.recordedItem(turn: true)])
            try h.draw(settle: false)
            #expect(ids() == before + ["u-new", "working"], "\(k): the record's message, the same line")
            #expect(h.frame("working").map { $0.fromEnd == line.fromEnd && $0.alpha > 0.99 } == true, "\(k): in place")
            let started = try #require(h.c.timeline.turnsById["t9"]?.startedAt)
            #expect(h.workingLine?.since == started, "\(k): timed from the turn's start")
        case .refused:
            h.c.composerHasText = true
            h.c.endSend(sid, receipt: SendReceipt(receipt: "refused", reason: "agent_busy", commandId: "c1", overridable: true), withdraw: false)
            for later in [1.0, 31.0] {
                h.at(t.addingTimeInterval(later))
                try h.draw()
                #expect(ids() == before + [sid] && h.c.cachedRows.last?.sent?.mark == .refused, "\(k) at +\(later)")
            }
        case .held:
            try h.draw()
            let rows = ids(), line = h.workingLine
            #expect(rows == before + ["working", sid] && line != nil, "\(k): the live state's line above the bubble")
            deliver()
            h.at(t.addingTimeInterval(ZeroKitSends.waitingDelay))
            try h.draw()
            #expect(ids() == rows && h.workingLine?.label == line?.label && h.workingLine?.since == line?.since, "\(k): nothing else")
        case .noWork:
            deliver()
            h.at(t.addingTimeInterval(ZeroKitSends.waitingDelay))
            try h.draw()
            #expect(ids() == before + [sid, "working"] && h.workingLine?.since == nil, "\(k): waiting")
            h.at(t.addingTimeInterval(ZeroKitSends.waitingDelay + ZeroKitSends.lineWait - 0.01))
            try h.draw()
            #expect(ids() == before + [sid, "working"], "\(k): still waiting just before the end")
            h.at(t.addingTimeInterval(ZeroKitSends.waitingDelay + ZeroKitSends.lineWait))
            try h.draw()
            #expect(ids() == before + [sid], "\(k): gone, the bubble stays")
        }
    }

    /// The wake the sends ask for: the waiting line's start after a delivery, then its end.
    @Test func theSendsWakeForTheWaitingLine() {
        var sends = ZeroKitSends()
        let t = Date()
        let id = sends.begin("Rebuild the index", attachments: [], at: Self.at, working: false, outbox: [], last: nil)
        sends.outbox([entry("c1", receipt: "pending")], working: false, last: nil, now: t, at: Self.at)
        #expect(sends.drawn(entries: [], turn: { _ in nil }, now: t).wake == nil, "pending: nothing by time")
        sends.receipt(id, SendReceipt(receipt: "delivered", commandId: "c1"), withdraw: true, outbox: [entry("c1", receipt: "delivered")], last: nil, now: t)
        let shows = t.addingTimeInterval(ZeroKitSends.waitingDelay)
        var d = sends.drawn(entries: [], turn: { _ in nil }, now: t)
        #expect(d.line == nil && d.wake == shows)
        d = sends.drawn(entries: [], turn: { _ in nil }, now: shows)
        #expect(d.line == ZeroKitSendLine(working: false, message: nil) && d.wake == shows.addingTimeInterval(ZeroKitSends.lineWait))
        sends.live(working: true)
        d = sends.drawn(entries: [], turn: { _ in nil }, now: shows)
        #expect(d.line == ZeroKitSendLine(working: true, message: nil) && d.wake == nil)
    }

    /// The header of the conversation as the steps left it: working or not, and the record's new turn (running) once
    /// it is there.
    static func header(working: Bool, turn: Bool, since: String = secondsAgo(0)) -> String {
        let h = header(working: working, since: since)
        guard turn else { return h }
        let t = #""turns":[{"id":"t9","revision":"1","state":"running","started_at":"\#(secondsAgo(0))"}],"#
        return h.replacingOccurrences(of: #""info":"#, with: t + #""info":"#)
    }

    static func recordedItem(turn: Bool, revision: Int = 1) -> String {
        let item = userItem("u-new", 5000, "Rebuild the index").replacingOccurrences(of: #""revision":"1""#, with: #""revision":"\#(revision)""#)
        return turn ? item.replacingOccurrences(of: #""kind":"user_message""#, with: #""turn_id":"t9","kind":"user_message""#) : item
    }

    // MARK: - A send to an idle agent, in every order of what follows it

    /// How the record's message comes with its turn: no turn, the turn in the same push, or the turn in the next
    /// header (the item names it first).
    enum TurnArrival: String, CaseIterable, Sendable { case none, withMessage, later }

    /// A refresh that resets the view (`ChatSession.refresh` of a new generation: reset, the header and every item,
    /// the outbox, the composer state) between any two events: never; after every event; after every event with
    /// the outbox empty for a frame before it is sent again.
    enum Resets: String, CaseIterable, Sendable { case never, afterEveryEvent, afterEveryEventOutboxLate }

    /// The events between a click and the turn's first output that may come in any order: the outbox says delivered
    /// (`delivered`; before the receipt and before the entry leaves), the receipt (`receipt`), the record's push
    /// with the message (`record`; then an update of only its revision, applied in place), the live state says
    /// working (`working`), a header-only push still idle with a new `since` (`idle`; before working), the outbox
    /// lets the entry go (`leaves`).
    static let sendOrders: [[String]] = {
        func orders(_ a: [String]) -> [[String]] {
            a.count < 2 ? [a] : a.indices.flatMap { i in orders(Array(a[..<i] + a[(i + 1)...])).map { [a[i]] + $0 } }
        }
        return orders(["delivered", "receipt", "record", "working", "idle", "leaves"]).filter { o in
            let at = { (e: String) in o.firstIndex(of: e)! }
            return at("delivered") < at("receipt") && at("delivered") < at("leaves") && at("idle") < at("working")
        }
    }()

    /// What the source holds as the steps left it.
    struct SendWorld {
        var working = false
        var since = ZeroKitOutboxRowsTests.secondsAgo(4)
        var recorded = false
        var revision = 1
        var turnShown = false
        var outbox: [OutboxEntryValue] = []
        let turn: TurnArrival

        var header: String { ZeroKitOutboxRowsTests.header(working: working, turn: turnShown, since: since) }
        var message: String { ZeroKitOutboxRowsTests.recordedItem(turn: turn != .none, revision: revision) }
        var items: [String] { ZeroKitOutboxRowsTests.answers + (recorded ? [message] : []) }
    }

    /// One send to an idle agent through one order of events, the sends' clock moving `eventGap` before each event:
    /// after every event, in the first frame and settled, the message is there exactly once (the bubble, then the
    /// record's message in its place) at full strength once it reached it; no line until the backend says the agent
    /// works (the live state, or the record's turn of the message shown running) or `waitingDelay` has passed since
    /// the first delivery the client saw (the outbox, the receipt or the record); from the line's first frame on one
    /// line under the message, never gone, in one frame, never fading, with no timer while it waits and the backend's
    /// once the agent works; the message keeps its frame (the one it had alone, then the one it has over the line);
    /// settled, the view is at the end, following. What broke, by step.
    static let eventGap: TimeInterval = 0.25

    @MainActor
    private func sendThrough(_ order: [String], turn: TurnArrival, resets: Resets, canvas: ZeroKitCanvasView?) throws -> (fails: [String], canvas: ZeroKitCanvasView) {
        let h = try Harness(canvas: canvas)
        h.scale = 1
        var w = SendWorld(turn: turn)
        try h.draw()
        let before = h.c.cachedRows.map(\.id)
        let sid = h.c.beginSend("Rebuild the index", attachments: [])
        w.outbox = [entry("c1", receipt: "pending")]
        h.c.applyPush(.outbox(w.outbox))
        try h.draw()
        guard let alone = h.frame(sid), h.frame("working") == nil else { return (["after the click: no bubble, or a line"], h.canvas) }
        var fails: [String] = []
        var delivered: Date?
        var overLine: (fromEnd: Float, height: Float, alpha: Float)?, line: (fromEnd: Float, height: Float, alpha: Float)?
        var full = alone.alpha > 0.99
        func check(_ step: String) throws {
            let works = w.working || (w.recorded && w.turnShown)
            let lined = works || delivered.map { h.time >= $0.addingTimeInterval(ZeroKitSends.waitingDelay) } == true
            for settle in [false, true] {
                try h.draw(settle: settle)
                let at = "\(step)\(settle ? ", settled" : ", first frame")"
                let copies = h.c.cachedRows.filter { r in
                    if case .userMessage = r.entry.kind { return ZeroKitOutboxRows.squash(r.entry.rawMarkdown ?? "") == "Rebuild the index" }
                    return false
                }
                guard copies.count == 1, let message = copies.first?.id else { fails.append("\(at): \(copies.count) copies"); return }
                if h.c.cachedRows.map(\.id) != before + [message] + (lined ? ["working"] : []) {
                    fails.append("\(at): rows \(h.c.cachedRows.map(\.id).suffix(3)), a line expected: \(lined)"); return
                }
                guard let b = h.frame(message) else { fails.append("\(at): not laid out"); return }
                if full && b.alpha < 0.99 { fails.append("\(at): the message faded to \(b.alpha)") }
                full = full || b.alpha > 0.99
                if settle && (h.c.scroll.offset != h.c.scroll.maxOffset || !h.c.isAutoFollow) {
                    fails.append("\(at): not at the end \(h.c.scroll.offset) of \(h.c.scroll.maxOffset)")
                }
                guard lined, let l = h.frame("working") else {
                    if b.fromEnd != alone.fromEnd || b.height != alone.height { fails.append("\(at): the message's frame \(b) for \(alone)") }
                    continue
                }
                let first = line == nil
                if first && l.alpha < 0.99 { fails.append("\(at): the line fades in from \(l.alpha)") }
                let o = overLine ?? b, ln = line ?? l
                overLine = o
                line = ln
                if b.fromEnd != o.fromEnd || b.height != o.height { fails.append("\(at): the message's frame \(b) for \(o)") }
                if l.fromEnd != ln.fromEnd || l.height != ln.height { fails.append("\(at): the line's frame \(l) for \(ln)") }
                if l.alpha < 0.99 { fails.append("\(at): the line faded to \(l.alpha)") }
                let timer = (h.workingLine?.since).flatMap(ZeroKitBanner.date) != nil
                if timer != works { fails.append("\(at): a timer \(timer), working \(works)") }
            }
        }
        func reset(outboxLate: Bool) throws {
            if w.recorded && w.turn != .none { w.turnShown = true }
            h.c.applyPush(.reset)
            h.c.applyPush(.apply(headerJSON: w.header, upserts: w.items, removed: []))
            h.c.applyPush(.outbox(outboxLate ? [] : w.outbox))
            h.c.applyPush(.composer(ComposerState(mode: "send", canSend: true)))
            guard outboxLate else { return }
            try check("reset, the outbox empty")
            h.c.applyPush(.outbox(w.outbox))
        }
        for event in order {
            h.at(h.time.addingTimeInterval(Self.eventGap))
            switch event {
            case "delivered":
                delivered = delivered ?? h.time
                w.outbox = [entry("c1", receipt: "delivered")]
                h.c.applyPush(.outbox(w.outbox))
            case "receipt":
                delivered = delivered ?? h.time
                h.c.endSend(sid, receipt: SendReceipt(receipt: "delivered", commandId: "c1"), withdraw: true)
            case "record":
                delivered = delivered ?? h.time
                w.recorded = true
                if turn == .withMessage { w.turnShown = true }
                h.push(w.header, [w.message])
                try check("record")
                w.revision += 1
                h.push(w.header, [w.message])
            case "working", "idle":
                if event == "working" { w.working = true }
                w.since = Self.secondsAgo(event == "working" ? 0 : 1)
                if w.recorded && turn != .none { w.turnShown = true }
                h.push(w.header)
            default:
                w.outbox = []
                h.c.applyPush(.outbox(w.outbox))
            }
            try check(event == "record" ? "record, its update in place" : event)
            if resets != .never {
                try reset(outboxLate: resets == .afterEveryEventOutboxLate)
                try check("\(event), reset")
            }
        }
        return (fails, h.canvas)
    }

    /// The invariant of a send to an idle agent (`sendThrough`) in every order of `sendOrders`, for each way the
    /// turn comes, with and without a refresh that resets the view between any two events.
    @MainActor
    @Test(arguments: Resets.allCases)
    func aSendToAnIdleAgentKeepsItsMessageAndLineInEveryOrder(_ resets: Resets) throws {
        var canvas: ZeroKitCanvasView?
        var failing: [String] = []
        var first: [String] = []
        for turn in TurnArrival.allCases {
            for order in Self.sendOrders {
                let run = try sendThrough(order, turn: turn, resets: resets, canvas: canvas)
                canvas = run.canvas
                guard !run.fails.isEmpty else { continue }
                let name = order.joined(separator: "→") + " (turn: \(turn.rawValue))"
                failing.append(name)
                if first.count < 12 { first.append("\(name): \(run.fails.first!)") }
            }
        }
        #expect(failing.isEmpty, "\(failing.count) of \(Self.sendOrders.count * TurnArrival.allCases.count) orders fail:\n\(first.joined(separator: "\n"))\nall: \(failing.joined(separator: "; "))")
    }

    /// The record may show the message, its turn running, while its receipt still says on its way: the record's
    /// message takes the dim bubble's place at once (never both) with the working line under it, and both stay
    /// through the receipt, the work and the entry leaving.
    @MainActor
    @Test func theRecordShowingASendBeforeItsReceiptTakesTheBubblesPlace() throws {
        let h = try Harness()
        try h.draw()
        let before = h.c.cachedRows.map(\.id)
        let sid = h.c.beginSend("Rebuild the index", attachments: [])
        h.c.applyPush(.outbox([entry("c1", receipt: "pending")]))
        try h.draw()
        #expect(h.c.cachedRows.map(\.id) == before + [sid])
        h.push(Self.header(working: false, turn: true), [Self.recordedItem(turn: true)])
        try h.draw()
        let bubble = try #require(h.frame("u-new")), line = try #require(h.frame("working"))
        let steps: [(String, () -> Void)] = [
            ("record", { h.push(Self.header(working: false, turn: true), [Self.recordedItem(turn: true)]) }),
            ("receipt", {
                h.c.endSend(sid, receipt: SendReceipt(receipt: "delivered", commandId: "c1"), withdraw: true)
                h.c.applyPush(.outbox([entry("c1", receipt: "delivered")]))
            }),
            ("working", { h.push(Self.header(working: true, turn: true)) }),
            ("leaves", { h.c.applyPush(.outbox([])) }),
        ]
        for (name, apply) in steps {
            apply()
            for settle in [false, true] {
                try h.draw(settle: settle)
                let b = try #require(h.frame("u-new"), "\(name)"), w = try #require(h.frame("working"), "\(name)")
                #expect(b.fromEnd == bubble.fromEnd && b.height == bubble.height && b.alpha > 0.99, "\(name): \(b.alpha)")
                #expect(w.fromEnd == line.fromEnd && w.alpha > 0.99, "\(name)")
                #expect(h.c.cachedRows.map(\.id) == before + ["u-new", "working"], "\(name)")
            }
        }
    }

    /// The line carried on after the record's message took the bubble's place is bounded by the send's life: the
    /// working line goes when the message's turn ends, the waiting line when the backend says nothing of work for
    /// `lineWait`; a bubble whose entry left waits at most `handOverWait` for the record.
    @MainActor
    @Test func theCarriedLineAndAHandedOverBubbleAreBounded() throws {
        for ending in ["turn ended", "no work"] {
            let h = try Harness()
            _ = h.c.beginSend("Rebuild the index", attachments: [])
            let delivered = h.time
            h.c.applyPush(.outbox([entry("c1", receipt: "delivered")]))
            try h.draw()
            let turn = ending == "turn ended"
            h.push(Self.header(working: false, turn: turn), [Self.recordedItem(turn: turn)])
            h.at(delivered.addingTimeInterval(ZeroKitSends.waitingDelay))
            try h.draw()
            #expect(h.workingLine != nil, "\(ending): carried")
            if turn {
                h.push(Self.header(working: false, turn: true).replacingOccurrences(of: #""state":"running""#, with: #""state":"ended""#))
            } else {
                h.at(delivered.addingTimeInterval(ZeroKitSends.waitingDelay + ZeroKitSends.lineWait))
            }
            try h.draw()
            #expect(h.workingLine == nil, "\(ending): gone")
        }
        let h = try Harness()
        let sid = h.c.beginSend("Rebuild the index", attachments: [])
        h.c.applyPush(.outbox([entry("c1", receipt: "delivered")]))
        try h.draw()
        h.c.applyPush(.outbox([]))
        try h.draw()
        #expect(h.frame(sid) != nil, "waits for the record")
        h.at(h.time.addingTimeInterval(ZeroKitSends.handOverWait + 1))
        h.push(Self.header(working: false))
        try h.draw()
        #expect(h.frame(sid) == nil && h.workingLine == nil, "gone after the wait")
    }

    /// Sent while the agent works, the bubble has its mark line from the click: the Queued tag's arrival, or the
    /// agent taking it at once, moves nothing.
    @MainActor
    @Test func aSendToAWorkingAgentHasItsMarkLineFromTheClick() throws {
        for taken in [false, true] {
            let h = try Harness(working: true)
            try h.draw()
            let sid = h.c.beginSend("Then rebuild the docs", attachments: [])
            try h.draw(shot: taken ? nil : "held-click")
            let click = try #require(h.frame(sid)), line = try #require(h.frame("working"))
            h.c.applyPush(.outbox([entry("c1", receipt: "pending", text: "Then rebuild the docs")]))
            try h.draw()
            h.c.endSend(sid, receipt: SendReceipt(receipt: "delivered", commandId: "c1"), withdraw: true)
            h.c.applyPush(.outbox([entry("c1", receipt: "delivered", text: "Then rebuild the docs", queue: taken ? nil : "queued")]))
            try h.draw(shot: taken ? nil : "held-tagged")
            let b = try #require(h.frame(sid)), w = try #require(h.frame("working"))
            #expect(b.height == click.height && b.fromEnd == click.fromEnd, "taken \(taken): the bubble's frame")
            #expect(w.fromEnd == line.fromEnd, "taken \(taken): the line above it stays")
        }
    }

    /// Sent to a working agent → held → the record shows it as the message the agent took (tagged Queued) while the
    /// outbox still says held → the agent takes it (the outbox lets it go). The working line stands before it
    /// throughout, and the bubble's frame never changes; the agent's answer is then drawn under it.
    @MainActor
    @Test func aHeldMessageKeepsItsFrameWhenTheRecordTakesIt() throws {
        let h = try Harness(working: true)
        let sid = h.c.beginSend("Then rebuild the docs", attachments: [])
        try h.draw()
        #expect(h.c.cachedRows.suffix(2).map(\.id) == ["working", sid])
        h.c.applyPush(.outbox([entry("c1", receipt: "delivered", text: "Then rebuild the docs", queue: "queued")]))
        let hits = try h.draw(shot: "queued-one")
        #expect(hits.contains("outbox-steer:c1") && hits.contains("outbox-edit:c1"))
        #expect(h.c.cachedRows.suffix(2).map(\.id) == ["working", sid])
        let held = try #require(h.frame(sid)), line = try #require(h.frame("working"))
        // The record shows it, tagged: it takes the bubble's frame, after the working line, in the same frame.
        h.push(Self.header(working: true), [Self.userItem("u-new", 5000, "Then rebuild the docs", delivery: "queued")])
        try h.draw(settle: false)
        #expect(h.c.cachedRows.suffix(2).map(\.id) == ["working", "u-new"])
        #expect(!h.c.cachedRows.contains { $0.id == sid })
        for step in ["recorded", "taken", "gone"] {
            if step == "taken" { h.c.applyPush(.outbox([entry("c1", receipt: "delivered", text: "Then rebuild the docs")])) }
            if step == "gone" { h.c.applyPush(.outbox([])) }
            try h.draw(shot: step == "recorded" ? "queued-recorded" : nil)
            let r = try #require(h.frame("u-new"), "\(step)")
            #expect(r.fromEnd == held.fromEnd && r.height == held.height && r.alpha > 0.99, "\(step)")
            #expect(h.frame("working")?.fromEnd == line.fromEnd && h.c.cachedRows.suffix(2).map(\.id) == ["working", "u-new"], "\(step)")
        }
        // The agent answers it: the answer is under it, and the working line under the answer while the agent works.
        h.push(Self.header(working: true), [Self.assistantItem("a-new", 5100, "Rebuilding the docs.")])
        try h.draw()
        #expect(h.c.cachedRows.suffix(3).map(\.id) == ["u-new", "a-new", "working"])
    }

    static let joinedTexts = ["Alpha note: the kite is blue.", "Bravo note: the lantern is green.", "Charlie note: the boat is red."]

    /// Held messages the agent then takes (no longer held, not recorded yet): bubbles marked as taken.
    @MainActor
    private func takenBubbles(_ h: Harness, _ texts: [String]) throws {
        let queue = "[" + texts.enumerated().map { #"{"id":"q\#($0.offset)","text":{"text":"\#($0.element)"},"delivery":"queued","command_id":"c\#($0.offset)"}"# }
            .joined(separator: ",") + "]"
        h.push(Self.header(working: true, queue: queue))
        h.c.applyPush(.outbox(texts.enumerated().map { entry("c\($0.offset)", receipt: "delivered", text: $0.element, queue: "queued") }))
        try h.draw()
        #expect(h.c.cachedRows.compactMap(\.sent).map(\.mark) == Array(repeating: .queued, count: texts.count))
        h.push(Self.header(working: true))
        h.c.applyPush(.outbox(texts.enumerated().map { entry("c\($0.offset)", receipt: "delivered", text: $0.element) }))
        try h.draw()
        #expect(h.c.cachedRows.compactMap(\.sent).map(\.mark) == Array(repeating: .taken, count: texts.count))
    }

    /// The agent takes several held messages together and records them as one user message (their texts, one per
    /// paragraph) with its answer, in one update that also empties the outbox: in that update's frame no bubble is
    /// left, the message is drawn once, in the earliest bubble's place, and the answer under it. The record before
    /// the outbox, and the outbox before the record.
    @MainActor
    @Test(arguments: [(2, true), (2, false), (3, true), (3, false)])
    func aMessageThatHoldsSeveralSendsTakesAllTheirPlacesInOneFrame(_ n: Int, _ recordFirst: Bool) throws {
        let h = try Harness(working: true)
        let texts = Array(Self.joinedTexts.prefix(n))
        try takenBubbles(h, texts)
        let record = { h.push(Self.header(working: true), [Self.userItem("u-joined", 5000, texts.joined(separator: "\\n\\n")),
                                                            Self.assistantItem("a-joined", 5100, "All of them noted.")]) }
        if recordFirst { record(); h.c.applyPush(.outbox([])) } else { h.c.applyPush(.outbox([])); record() }
        try h.draw(settle: false)
        let ids = h.c.cachedRows.map(\.id)
        #expect(h.c.cachedRows.allSatisfy { $0.sent == nil }, "\(ids)")
        #expect(ids.filter { $0 == "u-joined" }.count == 1)
        let u = try #require(ids.firstIndex(of: "u-joined")), a = try #require(ids.firstIndex(of: "a-joined"))
        #expect(u < a)
        #expect(h.c.timeline.sentReplaced == ["u-joined": "sent:c0"])
    }

    /// A recorded message that holds one of two held messages' lines among others: that one goes, the other stays
    /// held, "Queued".
    @MainActor
    @Test func aMessageThatHoldsOneOfTwoSendsReleasesOnlyThatOne() throws {
        let h = try Harness(working: true)
        let texts = Array(Self.joinedTexts.prefix(2))
        h.c.applyPush(.outbox([entry("c0", receipt: "delivered", text: texts[0]), entry("c1", receipt: "delivered", text: texts[1], queue: "queued")]))
        try h.draw()
        h.push(Self.header(working: true), [Self.userItem("u-one", 5000, texts[0] + "\\nAnd one more line typed in the terminal.")])
        try h.draw(settle: false)
        let sent = h.c.cachedRows.compactMap(\.sent)
        #expect(sent.map(\.id) == ["sent:c1"] && sent.map(\.mark) == [.queued])
        #expect(h.c.timeline.sentReplaced == ["u-one": "sent:c0"])
    }

    /// Entries that left the outbox, then a recorded message that holds neither: nothing is released, the bubbles
    /// keep their look for the hold and stay where they were drawn when their entries left (the rows recorded since go
    /// under them); after the hold they go.
    @MainActor
    @Test func anUnrelatedMessageReleasesNothingAndIsDrawnUnderTheWaitingBubbles() throws {
        let h = try Harness(working: true)
        let texts = Array(Self.joinedTexts.prefix(2))
        try takenBubbles(h, texts)
        h.c.applyPush(.outbox([]))
        h.push(Self.header(working: true), [Self.userItem("u-other", 5000, "Something else entirely."),
                                            Self.assistantItem("a-other", 5100, "Noted the other thing.")])
        try h.draw(settle: false)
        let ids = h.c.cachedRows.map(\.id)
        #expect(h.c.cachedRows.compactMap(\.sent).map(\.mark) == [.taken, .taken])
        let b0 = try #require(ids.firstIndex(of: "sent:c0")), b1 = try #require(ids.firstIndex(of: "sent:c1"))
        let u = try #require(ids.firstIndex(of: "u-other")), a = try #require(ids.firstIndex(of: "a-other"))
        #expect(b0 < b1 && b1 < u && u < a, "\(ids)")
        h.at(h.time.addingTimeInterval(ZeroKitSends.handOverWait + 0.1))
        try h.draw(settle: false)
        #expect(h.c.cachedRows.allSatisfy { $0.sent == nil })
    }

    /// Taken by the agent before the record shows it: the bubble keeps its line and frame, and the record's message
    /// takes them, still after the working line.
    @MainActor
    @Test func aMessageTakenBeforeTheRecordShowsItKeepsItsFrame() throws {
        let h = try Harness(working: true)
        let sid = h.c.beginSend("Then rebuild the docs", attachments: [])
        h.c.applyPush(.outbox([entry("c1", receipt: "delivered", text: "Then rebuild the docs", queue: "queued")]))
        try h.draw()
        let queued = try #require(h.frame(sid))
        h.c.applyPush(.outbox([entry("c1", receipt: "delivered", text: "Then rebuild the docs")]))
        try h.draw()
        #expect(h.c.cachedRows.last?.sent?.mark == .taken)
        #expect(h.frame(sid)?.fromEnd == queued.fromEnd && h.frame(sid)?.height == queued.height)
        h.push(Self.header(working: true), [Self.userItem("u-new", 5000, "Then rebuild the docs", delivery: "queued")])
        try h.draw(settle: false)
        #expect(h.c.cachedRows.suffix(2).map(\.id) == ["working", "u-new"])
        #expect(h.frame("u-new")?.fromEnd == queued.fromEnd && h.frame("u-new")?.height == queued.height)
    }

    /// A tagged message that begins a turn of its own is that turn's prompt: the working line is under it.
    @MainActor
    @Test func aTaggedMessageThatBeginsItsTurnHasTheWorkingLineUnderIt() throws {
        let h = try Harness(working: true)
        let turn = #""turns":[{"id":"t9","revision":"1","state":"active","started_at":"\#(Self.secondsAgo(1))"}],"#
        let header = Self.header(working: true).replacingOccurrences(of: #""info":"#, with: turn + #""info":"#)
        let item = Self.userItem("u-new", 5000, "Then rebuild the docs", delivery: "queued")
            .replacingOccurrences(of: #""kind":"user_message""#, with: #""turn_id":"t9","kind":"user_message""#)
        h.push(header, [item])
        try h.draw()
        #expect(h.c.cachedRows.suffix(2).map(\.id) == ["u-new", "working"])
    }

    /// The user's own send away from the end places the view at the old end at once, in the frame its bubble is laid
    /// out in, and the bubble rises from there to the new end; messages of other origin (a prompt this client sent
    /// another way, an answer) leave a reader who scrolled up where they are.
    @MainActor
    @Test func aSendWhileScrolledUpGoesToTheEndAndRisesFromThere() throws {
        let h = try Harness()
        h.push(Self.header(working: false), (8..<30).map { Self.assistantItem("a\($0)", ($0 + 1) * 100, "Answer \($0): more of it.") })
        try h.draw()
        h.c.isAutoFollow = false
        h.c.scroll.snapTo(0)
        try h.draw()
        h.c.applyPush(.outbox([entry("c0", receipt: "delivered", text: "From the other box")]))
        h.push(Self.header(working: false), [Self.assistantItem("a99", 9900, "A late answer.")])
        try h.draw()
        #expect(h.c.scroll.offset == 0 && h.c.scroll.maxOffset > 0, "messages of other origin leave the reader where they are")
        let oldEnd = h.c.scroll.maxOffset
        let sid = h.c.beginSend("Rebuild the index", attachments: [])
        try h.draw(settle: false)
        #expect(h.c.isAutoFollow && h.c.scroll.offset == oldEnd && h.c.scroll.maxOffset > oldEnd + 10,
                "at the old end in the bubble's first frame, the bubble below it")
        #expect(h.frame(sid) != nil && h.frame("working") == nil, "the bubble alone")
        try h.draw()
        #expect(h.c.scroll.offset == h.c.scroll.maxOffset, "risen to the end")
    }

    /// The Mac's box and the touch box send through `ZeroKitPromptSend`: the bubble and the chips leave the box at
    /// the click; a refusal gives both back into an empty box, or keeps the bubble marked Not sent.
    @MainActor
    @Test func aBoxsSendIsItsBubbleFromTheClickAndARefusalGivesItBack() async throws {
        for boxEmpty in [true, false] {
            let h = try Harness()
            try h.draw()
            let before = h.c.cachedRows.map(\.id)
            let s = RecordingComposerSession()
            s.policy = AttachmentPolicy(maxBytes: 1024, maxCount: 3)
            let files = ZeroKitAttachmentManager()
            files.sync(draftKey: "machine-a/conv-\(UUID().uuidString)")
            files.addBytes(name: "notes.txt", mime: "text/plain", data: Data(count: 8), session: s)
            try #require(s.uploads["notes.txt"]).ready("att-1")
            for _ in 0..<400 where files.chips.first?.state != "ready" { try? await Task.sleep(for: .milliseconds(5)) }
            s.sendReceipt = SendReceipt(receipt: "refused", reason: "agent_busy", commandId: "c1", overridable: true)
            let sent = try #require(ZeroKitPromptSend.begin("Rebuild the index", machineId: "machine-a", files: files, bubbles: h.c, clearBox: {}))
            // The click: the bubble with its attachment at the end, the chips out of the box.
            try h.draw(settle: false)
            let bubble = h.c.cachedRows.last { $0.sent != nil }?.sent
            #expect(bubble?.mark == .pending && bubble?.attachments.map(\.name) == ["notes.txt"])
            #expect(h.c.cachedRows.last?.sent != nil, "no line before the delivery")
            #expect(files.chips.isEmpty)
            h.c.applyPush(.outbox([entry("c1", receipt: "refused", overridable: true)]))
            h.c.composerHasText = !boxEmpty
            let (r, giveBack) = await sent.finish(session: s, force: false, files: files, machineId: "m1", boxEmpty: { boxEmpty })
            #expect(r.receipt == "refused" && giveBack == boxEmpty)
            let hits = try h.draw(shot: boxEmpty ? nil : "not-sent-attachment")
            if boxEmpty {
                #expect(h.c.cachedRows.map(\.id) == before)
                #expect(files.chips.map(\.name) == ["notes.txt"] && files.chips.first?.state == "ready")
                #expect(s.calls == ["send:Rebuild the index:false", "dismiss:c1"])
                #expect(ZeroKitPromptSend.givenBack("Rebuild the index", into: " ") == "Rebuild the index")
            } else {
                #expect(h.c.cachedRows.last?.sent?.mark == .refused)
                #expect(hits.contains("outbox-anyway:c1") && hits.contains("outbox-dismiss:c1") && !hits.contains("outbox-edit:c1"))
                #expect(files.chips.isEmpty, "nothing overwritten: the chips stay with the bubble")
                #expect(s.calls == ["send:Rebuild the index:false"])
            }
        }
    }

    @MainActor
    @Test func theChipsStayAsTheyAreWhileTheReceiptIsPending() {
        var caps = ZeroKitChatTimeline.CapabilitiesState()
        caps.unavailable = ["prompt.submit": "input_busy", "setting.set": "input_busy"]
        let gate = ZeroKitSend.chips(ComposerState(mode: "send", canSend: false, sendReason: "input_busy"), caps)
        #expect(gate.canSet && gate.canType)
        caps.unavailable = ["prompt.submit": "agent_busy", "setting.set": "agent_busy"]
        let off = ZeroKitSend.chips(ComposerState(mode: "send", canSend: false, sendReason: "agent_busy"), caps)
        #expect(!off.canSet && !off.canType)
    }

    @MainActor
    @Test func aMessageWaitingForTheSignInIsTheSameBubbleWithItsWordsAndActions() throws {
        for (light, width) in [(true, CGFloat(720)), (false, CGFloat(380))] {
            let h = try Harness(width: width, light: light)
            h.c.heldMessages = [ZeroKitHeldMessage(id: "h1", text: "Rebuild the index", state: nil, launchId: "", until: .signIn)]
            h.c.requestRender()
            let hits = try h.draw(shot: "waiting-signin-\(light ? "light" : "dark")-\(Int(width))")
            let last = try #require(h.c.cachedRows.last)
            #expect(last.sent?.mark == .waiting && last.sent?.word(agentName: "Example") == "Held until sign-in")
            #expect(hits.isSuperset(of: ["held-edit:h1", "held-dismiss:h1"]))
            #expect(h.c.sessionFooterHeight(widthPt: Float(width)) == 0)
        }
    }

    /// On a narrow column a long mark puts its actions under its words: the agent's name is never cut.
    @MainActor
    @Test func aLongMarkWrapsItsActionsOnANarrowColumn() throws {
        var heights: [Float] = []
        for width in [CGFloat(720), CGFloat(380)] {
            let h = try Harness(width: width)
            h.c.applyPush(.outbox([entry("c1", receipt: "unknown", typed: true)]))
            try h.draw(shot: "typed-\(Int(width))")
            heights.append(h.tail.last!.height)
        }
        #expect(heights[1] - heights[0] == 18)
    }

    @MainActor
    @Test func sentToAnIdleAgentThatHoldsItTheWorkingLineMovesAboveIt() throws {
        let h = try Harness()
        let sid = h.c.beginSend("Rebuild the index", attachments: [])
        h.c.applyPush(.outbox([entry("c1", receipt: "delivered")]))
        h.push(Self.header(working: true))
        try h.draw(shot: "working-under-bubble")
        #expect(h.c.cachedRows.suffix(2).map(\.id) == [sid, "working"])
        h.c.applyPush(.outbox([entry("c1", receipt: "delivered", queue: "queued")]))
        let hits = try h.draw(shot: "working-above-bubble")
        #expect(h.c.cachedRows.suffix(2).map(\.id) == ["working", sid])
        #expect(hits.contains("outbox-steer:c1"))
    }

    @MainActor
    @Test func refusedWithAnEmptyBoxTheBubbleIsWithdrawn() throws {
        let h = try Harness()
        try h.draw()
        let before = h.c.cachedRows.map(\.id)
        let sid = h.c.beginSend("Rebuild the index", attachments: [])
        h.c.applyPush(.outbox([entry("c1", receipt: "pending")]))
        try h.draw()
        h.c.applyPush(.outbox([entry("c1", receipt: "refused", overridable: true)]))
        h.c.endSend(sid, receipt: SendReceipt(receipt: "refused", reason: "agent_busy", commandId: "c1", overridable: true), withdraw: true)
        try h.draw()
        #expect(h.c.cachedRows.map(\.id) == before)
    }

    @MainActor
    @Test func refusedWithTextInTheBoxTheBubbleStaysMarkedNotSent() throws {
        let h = try Harness()
        let sid = h.c.beginSend("Rebuild the index", attachments: [])
        h.c.composerHasText = true
        h.c.applyPush(.outbox([entry("c1", receipt: "refused", overridable: true)]))
        h.c.endSend(sid, receipt: SendReceipt(receipt: "refused", reason: "agent_busy", commandId: "c1", overridable: true), withdraw: false)
        var hits = try h.draw(shot: "not-sent-text-in-box")
        #expect(h.c.cachedRows.last?.id == sid && h.c.cachedRows.last?.sent?.mark == .refused)
        #expect(hits.contains("outbox-anyway:c1") && hits.contains("outbox-dismiss:c1") && !hits.contains("outbox-edit:c1"))
        h.c.composerHasText = false
        h.c.requestRender()
        hits = try h.draw()
        #expect(hits.contains("outbox-edit:c1"))
    }

    /// Pictures of the other marks (written when YAHUI_SEND_SHOTS_DIR is set): each state's actions are drawn.
    @MainActor
    @Test func theOtherMarksDrawTheirActions() throws {
        let long = (1...24).map { "Line \($0) of a long held message" }.joined(separator: "\\n")
        let queue = #"[{"id":"q1","text":"From elsewhere","delivery":"queued"},{"id":"q2","text":"\#(long)","delivery":"queued"}]"#
        for (light, width) in [(true, CGFloat(720)), (false, CGFloat(380))] {
            let tag = "\(light ? "light" : "dark")-\(Int(width))"
            let three = try Harness(width: width, light: light, working: true)
            three.push(Self.header(working: true, queue: queue))
            three.c.applyPush(.outbox([entry("c1", receipt: "delivered", text: "Then rebuild the docs", queue: "queued")]))
            let qh = try three.draw(shot: "queued-three-\(tag)")
            #expect(qh.contains("agentq-steer:q1") && qh.contains("agentq-edit:q2") && qh.contains("outbox-steer:c1"))
            for (name, e, hit) in [("unconfirmed", entry("c1", receipt: "delivered", unconfirmed: "source_lost"), "outbox-retry:c1"),
                                   ("unknown", entry("c1", receipt: "unknown"), "outbox-check:c1"),
                                   ("typed", entry("c1", receipt: "unknown", typed: true), "outbox-terminal:c1"),
                                   ("unseen", entry("c1", receipt: "delivered", unseen: true), "outbox-dismiss:c1")] {
                let h = try Harness(width: width, light: light)
                h.c.applyPush(.outbox([e]))
                #expect(try h.draw(shot: "\(name)-\(tag)").contains(hit))
            }
        }
    }
    /// At the end, an own send's bubble rises from the end as it was: in the frame that lays it out the last row is
    /// where it was on screen and the bubble below it by its own height, also when rows above are still estimated
    /// after a long load (`measured` false: that layout measures them); then the offset eases to the new end within
    /// `ZeroKitEndRise.duration`, only growing, never past it, a frame asked for on every step until it is there and
    /// none once at rest. A second send during the motion retargets it from where it is at the speed it has (no jump
    /// back, no restart). The first frames after a long idle time still rise.
    @MainActor
    @Test(arguments: [true, false])
    func anOwnSendRisesToTheEnd(_ measured: Bool) throws {
        let h = try Harness()
        h.scale = 1
        h.push(Self.header(working: false), (8..<30).map { Self.assistantItem("a\($0)", ($0 + 1) * 100, "Answer \($0): more of it.") })
        try h.draw()
        if measured {
            h.c.finishDeferredMeasurementForTesting()
            try h.draw()
        }
        var offsets: [Float] = []
        var asked: [Bool] = []
        func step(_ n: Int) {
            for _ in 0..<n {
                asked.append(h.c.step(dt: 1.0 / 60.0, viewportPt: h.viewport, now: h.now))
                h.now += 1.0 / 60.0
                offsets.append(h.c.scroll.offset)
            }
        }
        // A long idle time since the last frame: the motion does not start in the past.
        h.now += 5
        let oldEnd = h.c.scroll.offset
        #expect(oldEnd == h.c.scroll.maxOffset)
        let lastId = try #require(h.c.cachedRows.last?.id)
        let lastBefore = try #require(h.c.rowReadingForTesting(lastId))
        let sid = h.c.beginSend("Rebuild the index", attachments: [])
        try h.draw(settle: false)
        let end1 = h.c.scroll.maxOffset
        let last = try #require(h.c.rowReadingForTesting(lastId)), bubble = try #require(h.c.rowReadingForTesting(sid))
        #expect(abs(last.bottom - lastBefore.bottom) < 0.01, "the first frame shows the end as it was: \(last.bottom) for \(lastBefore.bottom); offset \(h.c.scroll.offset) of \(end1), before \(oldEnd)")
        #expect(end1 - h.c.scroll.offset > 10 && abs(end1 - h.c.scroll.offset - (bubble.bottom - last.bottom)) < 0.5,
                "the bubble below it by its height: \(end1 - h.c.scroll.offset) for \(bubble.bottom - last.bottom)")
        step(6)
        let mid = h.c.scroll.offset
        #expect(mid > end1 - (bubble.bottom - last.bottom) + 1 && mid < end1 - 1, "on its way after 0.1 s: \(offsets)")
        let speed = offsets[5] - offsets[4]
        _ = h.c.beginSend("Then rebuild the docs", attachments: [])
        try h.draw(settle: false)
        let end2 = h.c.scroll.maxOffset
        #expect(end2 > end1 + 10 && abs(h.c.scroll.offset - mid) < 0.01, "the second send: on from where it is")
        offsets = [mid]
        asked = []
        while h.c.endRise != nil && asked.count < 60 { step(1) }
        #expect(offsets[1] - offsets[0] >= speed * 0.8, "at the speed it had: \(offsets[1] - offsets[0]) for \(speed)")
        #expect(zip(offsets, offsets.dropFirst()).allSatisfy { $0 <= $1 } && offsets.allSatisfy { $0 <= end2 }, "only growing, never past the end: \(offsets)")
        #expect(h.c.scroll.offset == end2 && h.c.isAutoFollow, "at the new end, following")
        #expect(asked.count >= Int(ZeroKitEndRise.duration * 60) - 1 && asked.allSatisfy { $0 }, "a frame asked for on every step of the rise: \(asked)")
        asked = []
        step(3)
        #expect(asked.last == false, "none once at rest: \(asked)")
    }

    /// The reader stops a rise where it is, no longer following: by the wheel (the Mac) or by the finger moving the
    /// touch scroll view (`setExternalOffset` by the user); nothing moves it on after that.
    @MainActor
    @Test(arguments: ["wheel", "touch"])
    func theReaderStopsARise(_ by: String) throws {
        let h = try Harness()
        if by == "touch" { h.c.inputIdiom = .touch }
        h.scale = 1
        h.push(Self.header(working: false), (8..<30).map { Self.assistantItem("a\($0)", ($0 + 1) * 100, "Answer \($0): more of it.") })
        try h.draw()
        h.c.finishDeferredMeasurementForTesting()
        try h.draw()
        _ = h.c.beginSend("Rebuild the index", attachments: [])
        try h.draw(settle: false)
        for _ in 0..<5 { _ = h.c.step(dt: 1.0 / 60.0, viewportPt: h.viewport, now: h.now); h.now += 1.0 / 60.0 }
        #expect(h.c.endRise != nil && h.c.scroll.offset < h.c.scroll.maxOffset - 1, "rising")
        if by == "wheel" {
            h.c.handleVerticalScroll(deltaY: -12, isPrecise: true, began: true, ended: false, isMomentum: false, isStatelessPrecise: false, viewportPt: h.viewport)
            h.c.handleVerticalScroll(deltaY: 0, isPrecise: true, began: false, ended: true, isMomentum: false, isStatelessPrecise: false, viewportPt: h.viewport)
        } else {
            _ = h.c.takeExternalScrollChange()
            h.c.setExternalOffset(h.c.scroll.offset - 12, byUser: true)
        }
        #expect(h.c.endRise == nil && !h.c.isAutoFollow, "\(by): stopped, not following")
        for _ in 0..<60 { _ = h.c.step(dt: 1.0 / 60.0, viewportPt: h.viewport, now: h.now); h.now += 1.0 / 60.0 }
        let stopped = h.c.scroll.offset
        try h.draw()
        #expect(h.c.scroll.offset == stopped && h.c.scroll.offset < h.c.scroll.maxOffset - 1 && !h.c.isAutoFollow, "\(by): where the reader left it")
    }

    /// A timed change wakes the canvas at its time: after the delivery the sends' wake is the waiting line's start;
    /// laid out then, the line rises with a frame asked for on every step until it is at the end, and the wake is its
    /// end (`lineWait`).
    @MainActor
    @Test func theWaitingLineWakesTheCanvasAtItsTimeAndRisesFrameByFrame() throws {
        let h = try Harness()
        h.scale = 1
        try h.draw()
        let sid = h.c.beginSend("Rebuild the index", attachments: [])
        h.c.applyPush(.outbox([entry("c1", receipt: "pending")]))
        try h.draw()
        let delivered = h.time
        h.c.applyPush(.outbox([entry("c1", receipt: "delivered")]))
        try h.draw()
        let shows = delivered.addingTimeInterval(ZeroKitSends.waitingDelay)
        #expect(h.c.sendsWake == shows, "the wake at the wait's end: \(String(describing: h.c.sendsWake))")
        h.at(shows)
        try h.draw(settle: false)
        #expect(h.c.cachedRows.suffix(2).map(\.id) == [sid, "working"] && h.c.endRise != nil, "the line, rising")
        #expect(h.c.sendsWake == shows.addingTimeInterval(ZeroKitSends.lineWait), "then the wake at its end")
        var asked: [Bool] = []
        while h.c.endRise != nil && asked.count < 60 {
            asked.append(h.c.step(dt: 1.0 / 60.0, viewportPt: h.viewport, now: h.now))
            h.now += 1.0 / 60.0
        }
        #expect(asked.count >= Int(ZeroKitEndRise.duration * 60) - 1 && asked.allSatisfy { $0 }, "a frame on every step of the rise: \(asked)")
        #expect(h.c.scroll.offset == h.c.scroll.maxOffset)
    }

    /// From the moment a send's line is at the end, the end shows the running turn until the turn ends: the answer's
    /// first part comes above the line, which stays at the end in its frame (no fade, no second motion), in its words
    /// for the answer ("Writing…") and with the same timer; the turn's end takes it. A turn started elsewhere gets the
    /// same row from the live state alone.
    @MainActor
    @Test func theLineStaysAtTheEndUntilTheTurnEndsWhenTheAnswerComes() throws {
        for (light, width) in [(true, CGFloat(720)), (false, CGFloat(380))] {
            let h = try Harness(width: width, light: light)
            let tag = "\(light ? "light" : "dark")-\(Int(width))"
            _ = h.c.beginSend("Rebuild the index", attachments: [])
            h.c.applyPush(.outbox([entry("c1", receipt: "delivered")]))
            let since = Self.secondsAgo(2)
            h.push(Self.header(working: true, turn: true, since: since), [Self.recordedItem(turn: true)])
            try h.draw()
            #expect(h.c.cachedRows.suffix(2).map(\.id) == ["u-new", "working"])
            let line = try #require(h.frame("working"))
            try h.draw(shot: "answer-0-working-\(tag)")
            let answer = Self.assistantItem("a-new", 5100, "Done. The sealed segments were kept.")
                .replacingOccurrences(of: #""kind":"assistant_message""#, with: #""turn_id":"t9","kind":"assistant_message""#)
            h.push(Self.header(working: true, turn: true, since: since), [answer])
            try h.draw(settle: false)
            #expect(h.c.cachedRows.suffix(3).map(\.id) == ["u-new", "a-new", "working"], "the answer above the line: \(h.c.cachedRows.suffix(3).map(\.id))")
            let first = h.frame("working")
            #expect(first.map { $0.fromEnd == line.fromEnd && $0.height == line.height && $0.alpha > 0.99 } == true,
                    "in its frame at the end, no fade: \(String(describing: first)) for \(line)")
            #expect(h.workingLine?.label == "Writing…" && h.workingLine?.since == since, "its words, the same timer: \(String(describing: h.workingLine))")
            try h.draw(shot: "answer-1-writing-\(tag)")
            #expect(h.c.cachedRows.suffix(3).map(\.id) == ["u-new", "a-new", "working"])
            h.push(Self.header(working: false, turn: true).replacingOccurrences(of: #""state":"running""#, with: #""state":"ended""#))
            try h.draw()
            #expect(h.workingLine == nil, "gone with the turn")
        }
        let h = try Harness(working: true)
        h.push(Self.header(working: true), [Self.userItem("u-x", 5000, "From elsewhere"), Self.assistantItem("a-x", 5100, "On it.")])
        try h.draw()
        #expect(h.c.cachedRows.suffix(2).map(\.id) == ["a-x", "working"] && h.workingLine?.label == "Writing…",
                "the live state's line under the answer: \(h.c.cachedRows.suffix(2).map(\.id)) \(String(describing: h.workingLine))")
    }

    /// Several sends in a row to an idle agent: one line, under the last bubble, in its place at the end.
    @MainActor
    @Test func severalSendsInARowHaveOneLine() throws {
        let h = try Harness()
        try h.draw()
        let before = h.c.cachedRows.map(\.id)
        let first = h.c.beginSend("Rebuild the index", attachments: [])
        h.c.applyPush(.outbox([entry("c1", receipt: "delivered")]))
        try h.draw()
        h.at(h.time.addingTimeInterval(ZeroKitSends.waitingDelay))
        try h.draw()
        #expect(h.c.cachedRows.map(\.id) == before + [first, "working"])
        let line = try #require(h.frame("working"))
        let second = h.c.beginSend("Then rebuild the docs", attachments: [])
        h.c.applyPush(.outbox([entry("c1", receipt: "delivered"), entry("c2", receipt: "delivered", text: "Then rebuild the docs")]))
        func oneLine(_ step: String) {
            let lines = h.c.cachedRows.filter { if case .workingStatus = $0.entry.kind { return true }; return false }
            #expect(lines.count == 1 && h.c.cachedRows.map(\.id) == before + [first, second, "working"], "\(step): \(h.c.cachedRows.suffix(3).map(\.id))")
            #expect(h.frame("working").map { $0.fromEnd == line.fromEnd && $0.alpha > 0.99 } == true, "\(step): the line in its place")
        }
        for settle in [false, true] {
            try h.draw(settle: settle)
            oneLine(settle ? "the second send, settled" : "the second send")
        }
        h.at(h.time.addingTimeInterval(ZeroKitSends.waitingDelay))
        h.push(Self.header(working: true, since: Self.secondsAgo(0)))
        try h.draw()
        oneLine("working")
        #expect(h.workingLine?.since != nil)
    }

    // MARK: - The turn's end

    /// A send whose turn runs, its answer above its line, at the end of a conversation longer than the view, followed.
    @MainActor
    private func turnAtItsEnd(touch: Bool) throws -> Harness {
        let h = try Harness()
        if touch { h.c.inputIdiom = .touch }
        h.scale = 1
        h.push(Self.header(working: false), (8..<30).map { Self.assistantItem("a\($0)", ($0 + 1) * 100, "Answer \($0): more of it.") })
        try h.draw()
        h.c.finishDeferredMeasurementForTesting()
        try h.draw()
        _ = h.c.beginSend("Rebuild the index", attachments: [])
        h.c.applyPush(.outbox([entry("c1", receipt: "delivered")]))
        let since = Self.secondsAgo(2)
        h.push(Self.header(working: true, turn: true, since: since), [Self.recordedItem(turn: true)])
        try h.draw()
        let answer = Self.assistantItem("a-new", 5100, "Done. The sealed segments were kept.")
            .replacingOccurrences(of: #""kind":"assistant_message""#, with: #""turn_id":"t9","kind":"assistant_message""#)
        h.push(Self.header(working: true, turn: true, since: since), [answer])
        try h.draw()
        #expect(h.c.cachedRows.suffix(3).map(\.id) == ["u-new", "a-new", "working"] && h.c.endRise == nil
                && h.c.scroll.offset == h.c.scroll.maxOffset && h.c.isAutoFollow, "the line at the end, followed")
        return h
    }

    static let turnEnded = header(working: false, turn: true).replacingOccurrences(of: #""state":"running""#, with: #""state":"ended""#)

    /// One frame of `h`: whether a frame is asked for after it.
    @MainActor
    @discardableResult
    private func step(_ h: Harness) -> Bool {
        defer { h.now += 1.0 / 60.0 }
        return h.c.step(dt: 1.0 / 60.0, viewportPt: h.viewport, now: h.now)
    }

    /// The turn's end takes its line from the end. The frame that lays it out shows the rows above where they were;
    /// then the view settles to the new end, frame by frame over `ZeroKitEndRise.duration`: only coming down, no step
    /// larger than the motion's first, a frame asked for on every step, at rest at the new end, following. On touch the
    /// scroll view's range holds every place of it, so nothing keeps the offset within the content meanwhile.
    @MainActor
    @Test(arguments: ["pointer", "touch"])
    func theTurnsEndSettlesTheEnd(_ idiom: String) throws {
        let h = try turnAtItsEnd(touch: idiom == "touch")
        let vh = Float(h.viewport.height)
        let answer = try #require(h.c.rowReadingForTesting("a-new"))
        let before = h.c.scroll.offset
        h.push(Self.turnEnded)
        try h.draw(settle: false)
        #expect(h.workingLine == nil, "the line gone with the turn")
        let settle = try #require(h.c.endRise, "\(idiom): a settle; offset \(h.c.scroll.offset) of \(h.c.scroll.maxOffset), before \(before)")
        let drop = before - settle.to
        #expect(drop > 20 && settle.from == before, "\(idiom): from where the view was, down by the line's room: \(settle.from) to \(settle.to), before \(before)")
        let first = try #require(h.c.rowReadingForTesting("a-new"))
        #expect(abs(first.top - answer.top) < 0.01 && h.c.scroll.offset == before, "\(idiom): the first frame shows the rows where they were: \(first.top) for \(answer.top)")
        var offsets = [h.c.scroll.offset], asked: [Bool] = []
        func inRange() {
            guard idiom == "touch", let change = h.c.takeExternalScrollChange() else { return }
            #expect(change.offset <= change.contentHeight - vh + 0.01, "the scroll view's range holds it: \(change)")
        }
        inRange()
        while h.c.endRise != nil && asked.count < 60 {
            asked.append(step(h))
            offsets.append(h.c.scroll.offset)
            inRange()
        }
        let steps = zip(offsets, offsets.dropFirst()).map { $0 - $1 }
        let largest = drop * Float(1 - pow(1 - 1 / (60 * ZeroKitEndRise.duration), 3)) + 0.01
        #expect(steps.allSatisfy { $0 >= 0 && $0 <= largest }, "\(idiom): only down, no step over \(largest): \(offsets)")
        #expect(asked.count >= Int(ZeroKitEndRise.duration * 60) - 1 && asked.allSatisfy { $0 }, "\(idiom): a frame on every step: \(asked)")
        #expect(h.c.scroll.offset == settle.to && h.c.scroll.maxOffset == settle.to && h.c.isAutoFollow, "\(idiom): at the new end, following")
        #expect(!step(h) && h.c.scroll.offset == settle.to, "\(idiom): at rest")
    }

    /// The reader stops a settle where it is: by the wheel (the Mac; the view moves only by the reader's own delta)
    /// or by the finger (`setExternalOffset` by the user). Past the content's end, the room under it goes and the
    /// scroll's own return from past an end brings the view to it: the Mac's spring, step by step with no jump; on
    /// touch the scroll view's bounce (the controller moves nothing, the scroll view's range is the content's).
    @MainActor
    @Test(arguments: ["wheel", "touch"])
    func theReaderStopsASettle(_ by: String) throws {
        let h = try turnAtItsEnd(touch: by == "touch")
        let vh = Float(h.viewport.height)
        h.push(Self.turnEnded)
        try h.draw(settle: false)
        for _ in 0..<3 { step(h) }
        let settle = try #require(h.c.endRise, "settling")
        let at = h.c.scroll.offset
        #expect(at > settle.to + 12, "on its way: \(at) to \(settle.to)")
        if by == "wheel" {
            h.c.handleVerticalScroll(deltaY: -6, isPrecise: true, began: true, ended: false, isMomentum: false, isStatelessPrecise: false, viewportPt: h.viewport)
            #expect(h.c.endRise == nil && abs(h.c.scroll.offset - (at - 6)) < 0.01, "stopped, moved by the reader's delta alone: \(h.c.scroll.offset) from \(at)")
            h.c.handleVerticalScroll(deltaY: 0, isPrecise: true, began: false, ended: true, isMomentum: false, isStatelessPrecise: false, viewportPt: h.viewport)
            var offsets = [h.c.scroll.offset]
            for _ in 0..<90 { step(h); offsets.append(h.c.scroll.offset) }
            let steps = zip(offsets, offsets.dropFirst()).map { $0 - $1 }
            #expect(steps.allSatisfy { $0 >= 0 && $0 <= (at - 6 - settle.to) * 0.3 }, "back to the end step by step: \(offsets)")
            #expect(h.c.scroll.offset == h.c.scroll.maxOffset && h.c.scroll.maxOffset == settle.to && h.c.endRise == nil, "at the end")
        } else {
            _ = h.c.takeExternalScrollChange()
            h.c.setExternalOffset(at - 6, byUser: true)
            #expect(h.c.endRise == nil && h.c.scroll.offset == at - 6 && h.c.isAutoFollow, "stopped where the finger put it, following")
            let change = try #require(h.c.takeExternalScrollChange())
            #expect(change.offset == at - 6 && abs(change.contentHeight - vh - settle.to) < 0.01, "the content's own range, the offset past it: \(change)")
            for _ in 0..<60 { step(h) }
            #expect(h.c.scroll.offset == at - 6 && h.c.takeExternalScrollChange() == nil, "the controller moves nothing on")
            h.c.setExternalOffset(settle.to, byUser: true)
            #expect(h.c.isAutoFollow && h.c.endRise == nil && h.c.scroll.offset == h.c.scroll.maxOffset, "the bounce ends at the end, following")
        }
    }

    /// Away from the end (the reader scrolled up), the turn's end moves nothing: the rows under the reader keep their
    /// place, and no motion is made.
    @MainActor
    @Test func theTurnsEndMovesNothingAwayFromTheEnd() throws {
        let h = try turnAtItsEnd(touch: false)
        h.c.handleVerticalScroll(deltaY: -200, isPrecise: true, began: true, ended: false, isMomentum: false, isStatelessPrecise: false, viewportPt: h.viewport)
        h.c.handleVerticalScroll(deltaY: 0, isPrecise: true, began: false, ended: true, isMomentum: false, isStatelessPrecise: false, viewportPt: h.viewport)
        for _ in 0..<90 { step(h) }
        #expect(!h.c.isAutoFollow && h.c.scroll.offset < h.c.scroll.maxOffset - 150, "away from the end")
        let id = try #require(h.c.rowsOnScreenForTesting().first?.id)
        let top = try #require(h.c.rowReadingForTesting(id)).top
        h.push(Self.turnEnded)
        try h.draw(settle: false)
        #expect(h.workingLine == nil && h.c.endRise == nil, "gone, no motion")
        #expect(h.c.rowReadingForTesting(id).map { abs($0.top - top) < 0.01 } == true, "the first frame: in place")
        try h.draw()
        #expect(h.c.rowReadingForTesting(id).map { abs($0.top - top) < 0.01 } == true && !h.c.isAutoFollow, "and after: in place")
    }

    /// What takes the line's place in the frame of the turn's end, taller than it (the turn's last answer): nothing
    /// settles; the view is at the new end at once, as for any growth of the end.
    @MainActor
    @Test func aTallerRowInTheLinesPlaceSettlesNothing() throws {
        let h = try turnAtItsEnd(touch: false)
        let more = Self.assistantItem("a-more", 5200, "The docs were rebuilt too, so the index and the docs agree again. The old segments stay until the grace period ends, and a failed run falls back to them. Nothing else changed in this turn, and the next run starts from here.")
            .replacingOccurrences(of: #""kind":"assistant_message""#, with: #""turn_id":"t9","kind":"assistant_message""#)
        let before = h.c.scroll.maxOffset
        h.push(Self.turnEnded, [more])
        try h.draw(settle: false)
        #expect(h.workingLine == nil && h.c.cachedRows.last?.id == "a-more", "the answer in the line's place")
        #expect(h.c.scroll.maxOffset > before && h.c.endRise == nil && h.c.scroll.offset == h.c.scroll.maxOffset,
                "no motion, at the new end: \(h.c.scroll.offset) of \(h.c.scroll.maxOffset), before \(before)")
    }

    /// The most a row moves in one frame of a motion over `distance`: the curve's first step (an ease-out leaves at a
    /// slope of 3, its steepest).
    static func largestStep(_ distance: Float) -> Float {
        abs(distance) * Float(1 - pow(1 - 1 / (60 * ZeroKitEndRise.duration), 3)) + 0.01
    }

    /// The turn's end, followed, is one motion: the line leaves as the rows come down. In every frame the line is drawn
    /// or the last row has moved (never the line's place empty with the rows where they were); the line is drawn where
    /// it was in the frame that lays the rows out and then comes down with them (its place under the last row stays),
    /// fading out by the settle's curve to none at its end; the last row moves by no more than the curve's steepest
    /// step per frame; at rest the rows are where the end puts them without the line, a frame asked for on every step
    /// and none after, and the steps build no rows.
    @MainActor
    @Test(arguments: ["pointer", "touch"])
    func theLineLeavesWithTheSettle(_ idiom: String) throws {
        let h = try turnAtItsEnd(touch: idiom == "touch")
        let answer = try #require(h.c.rowReadingForTesting("a-new"))
        let line = try #require(h.c.rowReadingForTesting("working"))
        let before = h.c.scroll.offset
        let shot = { (n: Int) in _ = try h.draw(settle: false, shot: String(format: "turn-end-%@-%02d", idiom, n)) }
        try shot(0)
        h.push(Self.turnEnded)
        try shot(1)
        #expect(h.workingLine == nil, "\(idiom): the line gone from the rows")
        let settle = try #require(h.c.endRise, "\(idiom): a settle")
        let drop = before - settle.to
        let largest = Self.largestStep(drop)
        var tops: [Float] = [], asked: [Bool] = []
        func read(_ at: String) {
            guard let a = h.c.rowReadingForTesting("a-new") else { Issue.record("\(idiom) \(at): the answer"); return }
            let leaving = h.c.leavingLineForTesting()
            if leaving == nil && h.c.endRise != nil {
                Issue.record("\(idiom) \(at): the line's place empty, the rows not at rest: answer at \(a.top) of \(answer.top) and \(answer.top + drop)")
            }
            if let l = leaving {
                #expect(abs((l.top - a.top) - (line.top - answer.top)) < 0.01, "\(idiom) \(at): the line under the answer where it was: \(l.top - a.top) for \(line.top - answer.top)")
            }
            tops.append(a.top)
        }
        read("the first frame")
        let first = try #require(h.c.leavingLineForTesting(), "\(idiom): the line drawn in the frame of the turn's end")
        #expect(abs(first.top - line.top) < 0.01 && first.alpha > 0.99 && abs(tops[0] - answer.top) < 0.01,
                "\(idiom): the first frame shows the line and the rows where they were: \(first) for \(line), answer \(tops[0]) for \(answer.top)")
        var alphas: [Float] = [first.alpha]
        let builds = h.c.timeline.rowBuilds
        while (h.c.endRise != nil || h.c.leavingLineForTesting() != nil) && asked.count < 60 {
            asked.append(step(h))
            try shot(asked.count + 1)
            read("frame \(asked.count)")
            alphas.append(h.c.leavingLineForTesting()?.alpha ?? 0)
        }
        let steps = zip(tops, tops.dropFirst()).map { $1 - $0 }
        #expect(steps.allSatisfy { $0 >= -0.01 && $0 <= largest }, "\(idiom): only down, no step over \(largest): \(tops)")
        #expect(steps.filter { $0 > 0.5 }.count >= 8, "\(idiom): over many frames: \(tops)")
        #expect(zip(alphas, alphas.dropFirst()).allSatisfy { $1 <= $0 } && alphas.last == 0 && alphas.dropLast().allSatisfy { $0 > 0 },
                "\(idiom): the line fades out over the settle, to none at its end: \(alphas)")
        #expect(abs((tops.last ?? 0) - (answer.top + drop)) < 0.01 && h.c.scroll.offset == settle.to && h.c.scroll.maxOffset == settle.to && h.c.isAutoFollow,
                "\(idiom): at rest where the end puts the rows: \(tops.last ?? 0) for \(answer.top + drop)")
        #expect(asked.count >= Int(ZeroKitEndRise.duration * 60) - 1 && asked.allSatisfy { $0 }, "\(idiom): a frame on every step: \(asked)")
        #expect(!step(h) && h.c.leavingLineForTesting() == nil, "\(idiom): none after")
        #expect(h.c.timeline.rowBuilds == builds, "\(idiom): the steps build no rows")
    }

    /// Reduce Motion: the turn's end is one step, in the frame that lays the rows out: the rows at the new end, no line
    /// left drawn, no motion, no frame of the line's place empty.
    @MainActor
    @Test func withReduceMotionTheTurnsEndIsOneStep() throws {
        let h = try turnAtItsEnd(touch: false)
        h.c.motionReducedForTesting = true
        let answer = try #require(h.c.rowReadingForTesting("a-new"))
        let line = try #require(h.c.rowReadingForTesting("working"))
        h.push(Self.turnEnded)
        try h.draw(settle: false)
        let a = try #require(h.c.rowReadingForTesting("a-new"))
        #expect(h.workingLine == nil && h.c.endRise == nil && h.c.leavingLineForTesting() == nil, "no motion, no line")
        #expect(h.c.scroll.offset == h.c.scroll.maxOffset && a.top - answer.top > 20 && a.top - answer.top <= line.bottom - answer.bottom + 0.01,
                "at the new end in the same frame: down by \(a.top - answer.top) of the line's \(line.bottom - answer.bottom)")
        #expect(!step(h) && h.c.rowReadingForTesting("a-new")?.top == a.top, "at rest")
    }

    /// A send during the turn's end: the frame that lays the bubble out moves no row on screen; the motion turns up to
    /// the new end from where it is (no step over the curve's steepest of either motion), the leaving line is never
    /// drawn over the bubble, and at rest the bubble is at the end, followed.
    @MainActor
    @Test func aSendDuringTheSettleRisesFromWhereThingsAre() throws {
        let h = try turnAtItsEnd(touch: false)
        let before = h.c.scroll.offset
        h.push(Self.turnEnded)
        try h.draw(settle: false)
        let drop = before - (h.c.endRise?.to ?? before)
        for _ in 0..<4 { step(h) }
        let mid = try #require(h.c.rowReadingForTesting("a-new"))
        #expect(h.c.endRise != nil, "settling")
        let sid = h.c.beginSend("Then rebuild the docs", attachments: [])
        try h.draw(settle: false)
        let laid = try #require(h.c.rowReadingForTesting("a-new"))
        #expect(abs(laid.top - mid.top) < 0.01, "the bubble's frame moves no row: \(laid.top) for \(mid.top)")
        let bubble = try #require(h.c.rowReadingForTesting(sid))
        let largest = Self.largestStep(max(drop, bubble.bottom - laid.bottom))
        var tops = [laid.top]
        var n = 0
        while (h.c.endRise != nil || h.c.leavingLineForTesting() != nil) && n < 60 {
            step(h)
            n += 1
            if let l = h.c.leavingLineForTesting(), let b = h.c.rowReadingForTesting(sid) {
                #expect(l.top >= b.bottom - 0.01, "the line under the bubble, not over it: \(l) for \(b)")
            }
            tops.append(h.c.rowReadingForTesting("a-new")?.top ?? .nan)
        }
        let steps = zip(tops, tops.dropFirst()).map { abs($1 - $0) }
        #expect(steps.allSatisfy { $0 <= largest }, "no step over \(largest): \(tops)")
        #expect(h.c.cachedRows.last?.id == sid && h.c.scroll.offset == h.c.scroll.maxOffset && h.c.isAutoFollow, "the bubble at the end, followed")
    }

    // MARK: - Content shorter than the view

    /// A conversation of the first `kept` one-line answers (the harness's eight, more added past eight), at its start.
    @MainActor
    private func shortHarness(kept: Int, touch: Bool = false) throws -> Harness {
        let h = try Harness()
        if touch { h.c.inputIdiom = .touch }
        h.scale = 1
        let more = (8..<max(8, kept)).map { Self.assistantItem("a\($0)", ($0 + 1) * 100, "Answer \($0): the index was rebuilt and every shard checked.") }
        h.c.applyPush(.apply(headerJSON: Self.header(working: false), upserts: more, removed: (min(kept, 8)..<8).map { "a\($0)" }))
        try h.draw()
        return h
    }

    /// Steps `h` until its end's motion is over (at most 60 frames), `read` after each.
    @MainActor
    private func stepThroughTheMotion(_ h: Harness, _ read: () -> Void) {
        var n = 0
        while h.c.endRise != nil && n < 60 {
            step(h)
            n += 1
            read()
        }
    }

    /// Content shorter than the view (a new conversation, or two answers): there is no offset to move, and the same
    /// motion brings the bubble up from below by the height it adds, into the space under the last row: in the frame
    /// that lays it out it is that much lower than its place, in its own look; then it comes up frame by frame over
    /// `ZeroKitEndRise.duration` by the ease-out, only up, to its place. The rows above and the view never move, and at
    /// rest the content is at the top of the view as before.
    @MainActor
    @Test(arguments: ["pointer", "touch"], [0, 2])
    func aSendInContentShorterThanTheViewComesUpByItsHeight(_ idiom: String, _ kept: Int) throws {
        let h = try shortHarness(kept: kept, touch: idiom == "touch")
        let tag = "\(idiom), \(kept) above"
        #expect(h.c.cachedRows.count == kept && h.c.scroll.maxOffset == 0 && h.c.scroll.offset == 0, "\(tag): shorter than the view, at its start")
        let above = h.c.cachedRows.map(\.id)
        let placed = above.compactMap { h.c.rowDrawnForTesting($0)?.top }
        let sid = h.c.beginSend("Rebuild the index", attachments: [])
        try h.draw(settle: false)
        var tops: [Float] = [], alphas: [Float] = [], moved: [String] = []
        func read() {
            let b = h.c.rowDrawnForTesting(sid)
            tops.append(b?.top ?? .nan)
            alphas.append(b?.alpha ?? .nan)
            if above.compactMap({ h.c.rowDrawnForTesting($0)?.top }) != placed || h.c.scroll.offset != 0 { moved.append("frame \(tops.count - 1)") }
        }
        read()
        stepThroughTheMotion(h, read)
        let rest = try #require(h.c.rowDrawnForTesting(sid))
        let lastAbove = kept > 0 ? h.c.rowDrawnForTesting(above[kept - 1])?.bottom : nil
        let added = rest.bottom - (lastAbove ?? rest.top)
        let frames = Int(ZeroKitEndRise.duration * 60)
        try #require(tops.count > frames - 1, "\(tag): a motion over several frames: \(tops)")
        #expect(added > 20 && abs(tops[0] - rest.top - added) < 0.5, "\(tag): the first frame lower by the height it adds: \(tops[0]) for \(rest.top) + \(added)")
        #expect(zip(tops, tops.dropFirst()).allSatisfy { $0 >= $1 } && tops[1] < tops[0] - 0.5, "\(tag): only up, from the first step: \(tops)")
        #expect(tops[0] - tops[frames / 2] > added / 2, "\(tag): an ease-out, past half way at half the time: \(tops)")
        #expect(tops.last == rest.top && (frames - 1...frames + 2).contains(tops.count - 1), "\(tag): in its place within the motion's time: \(tops.count - 1) frames")
        #expect(alphas.allSatisfy { abs($0 - rest.alpha) < 0.001 }, "\(tag): in its own look from the first frame, no fade: \(alphas)")
        #expect(moved.isEmpty, "\(tag): the rows above and the view never move: \(moved)")
        #expect(!step(h) && h.c.scroll.offset == 0 && h.c.scroll.maxOffset == 0 && h.c.isAutoFollow, "\(tag): at rest at the top, following")
        if idiom == "touch", let change = h.c.takeExternalScrollChange() {
            #expect(change.offset == 0, "\(tag): the scroll view is not moved: \(change)")
        }
    }

    /// Content shorter than the view before the send and taller after it (the fewest answers for which it is, so the
    /// overflow is well short of what the send adds): the rows above move up by the overflow only
    /// (the offset goes from the content's start to the new end), the bubble comes up by the height it adds (across the
    /// empty space first): by the one curve, only up, never into the row above, at rest at the new end.
    @MainActor
    @Test(arguments: ["pointer", "touch"])
    func aSendThatMakesTheContentOverflowMovesTheRowsAboveByTheOverflowOnly(_ idiom: String) throws {
        let text = "Rebuild the index for every partition.\n\nThen check each shard's row count against the manifest.\n\nWrite the report when it is done."
        for kept in 1...16 {
            let h = try shortHarness(kept: kept, touch: idiom == "touch")
            let lastId = "a\(kept - 1)"
            guard h.c.scroll.maxOffset == 0, let before = h.c.rowDrawnForTesting(lastId) else { continue }
            let sid = h.c.beginSend(text, attachments: [])
            try h.draw(settle: false)
            let end = h.c.scroll.maxOffset
            guard end > 0 else { continue }
            var last: [Float] = [], bubble: [Float] = [], offsets: [Float] = []
            func read() {
                last.append(h.c.rowDrawnForTesting(lastId)?.top ?? .nan)
                bubble.append(h.c.rowDrawnForTesting(sid)?.top ?? .nan)
                offsets.append(h.c.scroll.offset)
            }
            read()
            stepThroughTheMotion(h, read)
            let rest = try #require(h.c.rowDrawnForTesting(sid)), lastRest = try #require(h.c.rowDrawnForTesting(lastId))
            let added = rest.bottom - lastRest.bottom, gap = rest.top - lastRest.bottom, lastH = lastRest.bottom - lastRest.top
            let tag = "\(idiom), \(kept) above, overflow \(end), adds \(added)"
            #expect(added > end + 10, "\(tag): the send adds more than the overflow")
            #expect(abs(last[0] - before.top) < 0.01 && offsets[0] == 0, "\(tag): the first frame shows the rows above where they were")
            #expect(abs(last[0] - lastRest.top - end) < 0.01, "\(tag): the rows above up by the overflow only: \(last)")
            #expect(abs(bubble[0] - rest.top - added) < 0.5, "\(tag): the bubble up by the height it adds: \(bubble)")
            #expect(zip(last, last.dropFirst()).allSatisfy { $0 >= $1 } && zip(bubble, bubble.dropFirst()).allSatisfy { $0 >= $1 }, "\(tag): only up: \(last) \(bubble)")
            #expect(zip(offsets, offsets.dropFirst()).allSatisfy { $0 <= $1 } && offsets.allSatisfy { $0 >= 0 && $0 <= end }, "\(tag): the offset from the start to the new end: \(offsets)")
            #expect(zip(last, bubble).allSatisfy { $1 >= $0 + lastH + gap - 0.01 }, "\(tag): never into the row above: \(last) \(bubble)")
            #expect(bubble.count > Int(ZeroKitEndRise.duration * 60) - 1 && h.c.scroll.offset == end && h.c.isAutoFollow && !step(h), "\(tag): over the motion's time, at rest at the new end, following")
            return
        }
        Issue.record("no count of rows makes the content shorter than the view before the send and taller after it")
    }

    /// Content shorter than the view: the waiting line comes up from below by the height it adds under the bubble, by
    /// the same motion, while the bubble and the view stay; when it leaves (no word of work within its time) nothing
    /// above it moves and no motion is made.
    @MainActor
    @Test func theLineComesUpByItsHeightInContentShorterThanTheView() throws {
        let h = try shortHarness(kept: 2)
        let sid = h.c.beginSend("Rebuild the index", attachments: [])
        h.c.applyPush(.outbox([entry("c1", receipt: "pending")]))
        try h.draw()
        let delivered = h.time
        h.c.applyPush(.outbox([entry("c1", receipt: "delivered")]))
        try h.draw()
        let bubble = try #require(h.c.rowDrawnForTesting(sid))
        let shows = delivered.addingTimeInterval(ZeroKitSends.waitingDelay)
        h.at(shows)
        try h.draw(settle: false)
        #expect(h.c.cachedRows.suffix(2).map(\.id) == [sid, "working"], "the line under the bubble: \(h.c.cachedRows.suffix(2).map(\.id))")
        var tops: [Float] = [], bubbles: [Float] = [], offsets: [Float] = []
        func read() {
            tops.append(h.c.rowDrawnForTesting("working")?.top ?? .nan)
            bubbles.append(h.c.rowDrawnForTesting(sid)?.top ?? .nan)
            offsets.append(h.c.scroll.offset)
        }
        read()
        stepThroughTheMotion(h, read)
        let line = try #require(h.c.rowDrawnForTesting("working"))
        let added = line.bottom - bubble.bottom
        try #require(tops.count > Int(ZeroKitEndRise.duration * 60) - 1, "a motion over several frames: \(tops)")
        #expect(added > 10 && abs(tops[0] - line.top - added) < 0.5, "the first frame lower by the height it adds: \(tops[0]) for \(line.top) + \(added)")
        #expect(zip(tops, tops.dropFirst()).allSatisfy { $0 >= $1 } && tops[1] < tops[0] - 0.5 && tops.last == line.top, "only up, to its place: \(tops)")
        #expect(bubbles.allSatisfy { $0 == bubble.top } && offsets.allSatisfy { $0 == 0 }, "the bubble and the view stay: \(bubbles) \(offsets)")
        h.at(shows.addingTimeInterval(ZeroKitSends.lineWait))
        try h.draw(settle: false)
        #expect(h.workingLine == nil && h.c.endRise == nil, "gone, no motion")
        #expect(h.c.rowDrawnForTesting(sid)?.top == bubble.top && h.c.scroll.offset == 0, "the first frame: the bubble in its place")
        try h.draw()
        #expect(h.c.rowDrawnForTesting(sid)?.top == bubble.top && h.c.scroll.offset == 0 && h.c.isAutoFollow, "and after")
    }

    /// The rise in content shorter than the view interrupted: by the reader's wheel (the Mac) or finger (`setExternalOffset`
    /// by the user), the view is the reader's (the controller no longer moves it) and the bubble, still below its place,
    /// goes on to it by the rest of the same curve; by a second send, the first bubble goes on from where it is and the
    /// second comes in under it. Either way no jump, the bubble only coming up against the row above, no step larger
    /// than its steps before, in its place at rest.
    @MainActor
    @Test(arguments: ["wheel", "touch", "send"])
    func aRiseInContentShorterThanTheViewIsInterrupted(_ by: String) throws {
        let h = try shortHarness(kept: 2, touch: by == "touch")
        let sid = h.c.beginSend("Rebuild the index", attachments: [])
        try h.draw(settle: false)
        /// The bubble's top against the row above it.
        func rel() -> Float {
            guard let b = h.c.rowDrawnForTesting(sid), let a = h.c.rowDrawnForTesting("a1") else { return .nan }
            return b.top - a.top
        }
        var rels = [rel()]
        for _ in 0..<5 {
            step(h)
            rels.append(rel())
        }
        try #require(h.c.endRise != nil && rels[5] < rels[0] - 1, "\(by): rising: \(rels)")
        let largest = zip(rels, rels.dropFirst()).map { $0 - $1 }.max() ?? 0
        var second: String?
        switch by {
        case "wheel":
            h.c.handleVerticalScroll(deltaY: -12, isPrecise: true, began: true, ended: false, isMomentum: false, isStatelessPrecise: false, viewportPt: h.viewport)
            h.c.handleVerticalScroll(deltaY: 0, isPrecise: true, began: false, ended: true, isMomentum: false, isStatelessPrecise: false, viewportPt: h.viewport)
        case "touch":
            _ = h.c.takeExternalScrollChange()
            h.c.setExternalOffset(h.c.scroll.offset - 12, byUser: true)
        default:
            second = h.c.beginSend("Then rebuild the docs", attachments: [])
            try h.draw(settle: false)
        }
        rels.append(rel())
        #expect(abs(rels[6] - rels[5]) < 0.01, "\(by): no jump at the interruption: \(rels)")
        var overlaps: [String] = [], viewMoves: [String] = []
        stepThroughTheMotion(h) {
            rels.append(rel())
            if let second, let b = h.c.rowDrawnForTesting(sid), let n = h.c.rowDrawnForTesting(second), n.top < b.bottom { overlaps.append("\(n.top) over \(b.bottom)") }
            if by == "touch", let change = h.c.takeExternalScrollChange(), change.offset != -12 { viewMoves.append("\(change)") }
        }
        let steps = zip(rels, rels.dropFirst()).map { $0 - $1 }
        #expect(steps.allSatisfy { $0 >= -0.01 && $0 <= largest + 0.01 }, "\(by): on up to its place, no step larger than before: \(rels)")
        #expect(overlaps.isEmpty && viewMoves.isEmpty, "\(by): \(overlaps) \(viewMoves)")
        let rest = rel()
        try h.draw()
        #expect(h.c.endRise == nil && abs(rel() - rest) < 0.01 && abs(rels[0] - rest) > 20, "\(by): in its place at rest: \(rest), \(rel())")
        if by == "touch" { #expect(h.c.scroll.offset == -12, "touch: where the finger left the view") }
    }
    #endif
}
