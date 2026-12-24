#if os(macOS)
import AppKit
import AppState
import CoreGraphics
import DesignSystem
import Foundation
import Testing
@testable import ChatHost
import ZeroKitCore
import ZeroKitMac

/// A conversation whose edits (and a reasoning item) are held as heads until read: `agent.items` by ids answers each
/// as asked (its whole item, nothing, a failure, or, once released, what the release says); a read of runs answers
/// by its runs the same way (the members are held from the start, so whole and nothing are alike).
final class EditsConversation: ConversationHandle, @unchecked Sendable {
    enum Answer { case whole, nothing, fail, hold }

    private let lock = NSLock()
    private let headerValue: ConversationHeaderValue
    private let order: [String]
    private let heads: [String: String]
    private let wholes: [String: String]
    private var held: Set<String>
    private var answers: [String: Answer] = [:]
    private var reads: [String] = []
    private var ended = 0
    private var waiting: [CheckedContinuation<Void, Never>] = []
    private var afterHold: Answer = .whole

    /// `items`: id → JSON; `edits`: id → (head JSON, whole JSON), held as heads unless in `whole`.
    init(header: ConversationHeaderValue, items: [(String, String)], edits: [String: (head: String, whole: String)], whole: Set<String>) {
        headerValue = header
        order = items.map(\.0)
        var h: [String: String] = [:]
        for (id, json) in items { h[id] = json }
        for (id, e) in edits { h[id] = e.head }
        heads = h
        wholes = edits.mapValues(\.whole)
        held = Set(edits.keys).subtracting(whole)
    }

    private func locked<T>(_ body: () -> T) -> T { lock.lock(); defer { lock.unlock() }; return body() }

    func answer(_ id: String, with a: Answer) { locked { answers[id] = a } }
    /// The item as held now (its head until read whole).
    func held(_ id: String) -> String? { items(ids: [id]).first }
    var readsAsked: [String] { locked { reads } }
    /// How many reads have ended (answered or failed).
    var readsEnded: Int { locked { ended } }
    var holding: Bool { locked { !waiting.isEmpty } }
    /// Ends the held reads with `answer` (the whole item, nothing, or a failure).
    func release(as answer: Answer = .whole) {
        let w: [CheckedContinuation<Void, Never>] = locked { afterHold = answer; let w = waiting; waiting = []; return w }
        for c in w { c.resume() }
    }

    func next() async -> ConversationSignal? { nil }
    func header() -> ConversationHeaderValue? { headerValue }
    func itemStamps() -> [String: ItemStampValue] {
        locked { Dictionary(uniqueKeysWithValues: order.map { ($0, ItemStampValue(revision: "2", head: held.contains($0))) }) }
    }
    func items(ids: [String]) -> [String] {
        locked { ids.compactMap { held.contains($0) ? heads[$0] : (wholes[$0] ?? heads[$0]) } }
    }
    func loadEarlier(limit: UInt32?) async throws -> Int { 0 }
    func loadItems(ids: [String], runs: [String], head: Bool, since: String?) async throws -> Int {
        defer { locked { ended += 1 } }
        guard runs.isEmpty else {
            let asked: [Answer] = locked {
                reads.append("runs " + runs.joined(separator: ","))
                return runs.map { answers[$0] ?? .whole }
            }
            for a in asked {
                switch a {
                case .whole, .nothing: break
                case .fail: throw ChatSendError(code: "not_found", message: "no such item")
                case .hold:
                    await withCheckedContinuation { c in locked { waiting.append(c) } }
                    if case .fail = locked({ afterHold }) { throw ChatSendError(code: "not_found", message: "no such item") }
                }
            }
            return 0
        }
        let asked: [(String, Answer)] = locked {
            reads.append("ids " + ids.joined(separator: ","))
            return ids.map { ($0, answers[$0] ?? .whole) }
        }
        for (id, a) in asked {
            switch a {
            case .whole: locked { _ = held.remove(id) }
            case .nothing: break
            case .fail: throw ChatSendError(code: "not_found", message: "no such item")
            case .hold:
                await withCheckedContinuation { c in locked { waiting.append(c) } }
                switch locked({ afterHold }) {
                case .fail: throw ChatSendError(code: "not_found", message: "no such item")
                case .nothing, .hold: break
                case .whole: locked { _ = held.remove(id) }
                }
            }
        }
        return ids.count
    }
    func readContent(id: String, version: String, size: UInt64, offset: UInt64, maxBytes: UInt64) async throws -> ContentChunkValue {
        ContentChunkValue(data: Data(), nextOffset: 0, eof: true, size: 0)
    }
    func outbox() -> [OutboxEntryValue] { [] }
    func sendPrompt(_ text: String) async throws -> SentValue { SentValue(commandId: "c1", receipt: "delivered") }
    func stop() async throws -> SentValue { SentValue(commandId: "c2", receipt: "delivered") }
    func steer() async throws -> SentValue { SentValue(commandId: "c3", receipt: "delivered") }
    func answer(requestId: String, optionId: String, text: String?, answers: [QuestionAnswerValue]) async throws -> SentValue {
        SentValue(commandId: "c4", receipt: "delivered")
    }
    func check(commandId: String) async throws {}
    func resolve(commandId: String) async throws {}
    func dismiss(commandId: String) {}
    func close() {}
}

/// The card of what a turn changed ("Edited N files"): a file opened reads its edits' whole items, shows their diff
/// or that the read failed, and the card is laid out again at every stage, so nothing below it is overlapped.
@Suite("ZeroKit turn changes card", .serialized)
@MainActor
struct ZeroKitTurnChangesTests {
    static let outsidePath = "/Users/example/.config/tool/settings.json"
    static let repoPath = "Sources/App.swift"
    static let heldPath = "Sources/Held.swift"

    @MainActor
    final class Fixture {
        let turnId: String
        /// Held here: the controller holds its model weakly, and with a model the card offers Open in Diff.
        let model = AppModel(storage: MemoryStorage())
        let controller: ZeroKitChatController
        let canvas: ZeroKitCanvasView
        let conversation: EditsConversation
        let session: ChatSession
        let viewport: CGSize
        private var now = 10.0

        /// `before`, `after`: messages of other turns before the turn and after the next one (a conversation longer
        /// than the view). `next`: the next turn's question and answer follow the turn (else the card ends the
        /// conversation).
        init(turnId: String, light: Bool = true, before: Int = 0, after: Int = 0, next hasNext: Bool = true, height: CGFloat = 1400) throws {
            self.turnId = turnId
            viewport = CGSize(width: 900, height: height)
            let next = turnId + "-next"
            func edit(_ id: String, _ pos: String, _ path: String, _ diff: String, head: Bool) -> String {
                let headField = head ? #""head":true,"# : ""
                let diffField = head ? "" : #","diff":{"text":"\#(diff)"}"#
                return #"{"id":"\#(id)","position":"\#(pos)","revision":"2","turn_id":"\#(turnId)",\#(headField)"kind":"tool_call","call_id":"call-\#(id)","name":"Edit","tool_kind":"edit","state":"succeeded","summary":"\#(path)","display":{"type":"diff","files":[{"path":"\#(path)","op":"modify","added":2,"removed":2\#(diffField)}]}}"#
            }
            let diffA = #"@@ -1,2 +1,2 @@\n-old one\n-old two\n+new one\n+new two"#
            let diffB = #"@@ -1,2 +1,2 @@\n-let value = 1\n-let other = 1\n+let value = 2\n+let other = 2"#
            let diffC = #"@@ -1,2 +1,2 @@\n-held old\n-held old two\n+held new\n+held new two"#
            var items: [(String, String)] = [
                ("u1", #"{"id":"u1","position":"100","revision":"2","turn_id":"\#(turnId)","kind":"user_message","blocks":[{"type":"text","body":{"text":"Change the settings and the app"}}]}"#),
                ("w:e1", #"{"id":"w:e1","position":"200","revision":"2","turn_id":"\#(turnId)","kind":"work","last_position":"230","tool_calls":3,"files_changed":3,"added_lines":6,"removed_lines":6}"#),
                ("r1", ""), ("tc-a", ""), ("tc-b", ""), ("tc-c", ""),
                ("a1", #"{"id":"a1","position":"300","revision":"2","turn_id":"\#(turnId)","kind":"assistant_message","blocks":[{"type":"text","body":{"text":"The edits are done."}}]}"#),
                ("u2", #"{"id":"u2","position":"400","revision":"2","turn_id":"\#(next)","kind":"user_message","blocks":[{"type":"text","body":{"text":"Next question"}}]}"#),
                ("a2", #"{"id":"a2","position":"500","revision":"2","turn_id":"\#(next)","kind":"assistant_message","blocks":[{"type":"text","body":{"text":"Next answer."}}]}"#)
            ]
            func pad(_ id: String, _ pos: Int, turn: String) -> (String, String) {
                (id, #"{"id":"\#(id)","position":"\#(String(format: "%03d", pos))","revision":"2","turn_id":"\#(turn)","kind":"assistant_message","blocks":[{"type":"text","body":{"text":"Earlier or later notes \#(id): the build passes and the docs are up to date."}}]}"#)
            }
            if !hasNext { items.removeAll { $0.0 == "u2" || $0.0 == "a2" } }
            items = (0..<before).map { pad("p\($0)", 10 + $0, turn: "\(turnId)-before") } + items + (0..<after).map { pad("q\($0)", 600 + $0, turn: next) }
            let thought = #"{"id":"r1","position":"205","revision":"2","turn_id":"\#(turnId)","kind":"reasoning","visibility":"summary","duration_ms":3000"#
            let edits: [String: (head: String, whole: String)] = [
                "r1": (thought + #","head":true}"#, thought + #","body":{"text":"Read the settings first.\nThen the app."}}"#),
                "tc-a": (edit("tc-a", "210", ZeroKitTurnChangesTests.outsidePath, diffA, head: true), edit("tc-a", "210", ZeroKitTurnChangesTests.outsidePath, diffA, head: false)),
                "tc-b": (edit("tc-b", "220", ZeroKitTurnChangesTests.repoPath, diffB, head: true), edit("tc-b", "220", ZeroKitTurnChangesTests.repoPath, diffB, head: false)),
                "tc-c": (edit("tc-c", "230", ZeroKitTurnChangesTests.heldPath, diffC, head: true), edit("tc-c", "230", ZeroKitTurnChangesTests.heldPath, diffC, head: false))
            ]
            let turns = #"[{"id":"\#(turnId)","position":"300","revision":"2","state":"ended","outcome":"completed","started_at":"2000-01-01T00:00:00Z","duration_ms":8000,"summary":{"tool_calls":3,"files_changed":3,"added_lines":6,"removed_lines":6}},{"id":"\#(next)","position":"500","revision":"2","state":"ended","outcome":"completed","started_at":"2000-01-01T00:01:00Z","duration_ms":2000}]"#
            let header = ConversationHeaderValue(conversationId: "c1", agentKind: "example", generation: "g1", revision: "2",
                                                 title: "Edits", turnsJSON: turns,
                                                 infoJSON: #"{"title":"Edits","cwd":"/Users/example/project"}"#,
                                                 liveJSON: #"{"activity":{"state":"idle"}}"#)
            conversation = EditsConversation(header: header, items: items, edits: edits, whole: ["tc-c"])
            session = ChatSession(machineId: "m1", conversationId: "c1", handle: conversation)
            controller = ZeroKitChatController(machineId: "m1", paneId: "p1", model: model)
            controller.theme = Theme.system(for: light ? .light : .dark)
            canvas = try ZeroKitCanvasView(frame: NSRect(origin: .zero, size: viewport))
            canvas.isLightMode = light
            canvas.controller = controller
            controller.canvasView = canvas
            // The session has read the conversation before a view attaches.
            session.refresh()
            controller.attach(session: session, launchJSON: nil)
            canvas.layoutSubtreeIfNeeded()
            _ = try settle()
        }

        /// Draws until every motion has ended, at the top; the hit regions of the last frame. `shot`: also writes
        /// the frame when `YAHUI_CHANGES_SHOTS_DIR` is set, cut to the hit regions `crop` picks (and what lies
        /// between them) when it is given.
        @discardableResult
        func settle(shot: String? = nil, crop: ((String) -> Bool)? = nil) throws -> [HitRegion] {
            _ = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
            for _ in 0..<90 {
                _ = controller.step(dt: 1.0 / 60.0, viewportPt: viewport, now: now)
                now += 1.0 / 60.0
            }
            controller.isAutoFollow = false
            controller.scroll.snapTo(0)
            let snap = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
            if let shot {
                var image = snap.image
                if let crop {
                    let rects = snap.scene.hitRegions.filter { crop($0.id) }.map(\.rectPt)
                    if let first = rects.first {
                        let r = rects.dropFirst().reduce(first) { $0.union($1) }.insetBy(dx: -12, dy: -10)
                        let px = CGRect(x: r.minX * 2, y: r.minY * 2, width: r.width * 2, height: r.height * 2).integral
                        image = image.cropping(to: px) ?? image
                    }
                }
                Self.saveShot(image, name: shot)
            }
            return snap.scene.hitRegions
        }

        func click(_ id: String) { controller.handleAction(id: id, pointPt: .zero, modifiers: [], clickCount: 1) }

        /// One frame drawn with nothing stepped, the scroll left where it is (`shot`: written as `settle` writes it).
        @discardableResult
        func frame(shot: String? = nil) throws -> [HitRegion] {
            let snap = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
            if let shot { Self.saveShot(snap.image, name: shot) }
            return snap.scene.hitRegions
        }

        /// `n` steps at 60 Hz, a frame drawn after each, the scroll left where it is; the last frame's hit regions.
        @discardableResult
        func run(_ n: Int, shot: String? = nil) throws -> [HitRegion] {
            var hits: [HitRegion] = []
            for i in 0..<n {
                now += 1.0 / 60.0
                _ = controller.step(dt: 1.0 / 60.0, viewportPt: viewport, now: now)
                hits = try frame(shot: i == n - 1 ? shot : nil)
            }
            return hits
        }

        func fileHit(_ path: String) -> String { "chg-file:\(turnId):\(path)" }

        /// Waits (on the main actor's turns) until `cond` holds; records an issue when it never does.
        func wait(_ what: String, _ cond: () -> Bool) async {
            for _ in 0..<300 {
                if cond() { return }
                try? await Task.sleep(for: .milliseconds(10))
            }
            Issue.record("timed out: \(what)")
        }

        /// Waits until every read asked has ended and the controller has taken its end.
        func readsSettled(_ what: String) async {
            await wait(what) {
                conversation.readsEnded == conversation.readsAsked.count && controller.timeline.loadingItemIds.isEmpty
            }
        }

        /// The drawn diff lines of the card.
        var cardLines: [String] {
            controller.textSelection.lines.filter { $0.blockID == "changes:\(turnId)" }.map(\.text)
        }

        /// Where the next turn's first line is drawn.
        var nextRowTop: CGFloat? {
            controller.textSelection.lines.filter { $0.blockID == "u2" }.map(\.rectPt.minY).min()
        }

        /// The card's controls and diff lines end above the next row's first line.
        func expectNothingOverlapsTheNextRow(_ hits: [HitRegion], _ stage: String, sourceLocation: SourceLocation = #_sourceLocation) {
            guard let top = nextRowTop else {
                Issue.record("\(stage): the next row is not drawn", sourceLocation: sourceLocation)
                return
            }
            let controls = hits.filter { $0.id.hasPrefix("chg") }.map(\.rectPt.maxY)
            let lines = controller.textSelection.lines.filter { $0.blockID == "changes:\(turnId)" }.map(\.rectPt.maxY)
            #expect(hits.contains { $0.id.hasPrefix("chg-open:") } == !controller.timeline.expandedTurnChangeFileKeys.isEmpty,
                    "\(stage): Open in Diff under each open file", sourceLocation: sourceLocation)
            let cardBottom = (controls + lines).max() ?? 0
            #expect(cardBottom <= top, "\(stage): the card's controls end at \(cardBottom), the next row starts at \(top)", sourceLocation: sourceLocation)
        }

        private static func saveShot(_ image: CGImage, name: String) {
            guard let dir = ProcessInfo.processInfo.environment["YAHUI_CHANGES_SHOTS_DIR"], !dir.isEmpty,
                  let ctx = CGContext(data: nil, width: image.width, height: image.height, bitsPerComponent: 8, bytesPerRow: 0,
                                      space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue) else { return }
            ctx.setFillColor(CGColor(red: 1, green: 1, blue: 1, alpha: 1))
            ctx.fill(CGRect(x: 0, y: 0, width: image.width, height: image.height))
            ctx.draw(image, in: CGRect(x: 0, y: 0, width: image.width, height: image.height))
            guard let flat = ctx.makeImage(), let png = ZeroKitRichBlockRasterizer.encodePNG(flat) else { return }
            try? FileManager.default.createDirectory(atPath: dir, withIntermediateDirectories: true)
            try? png.write(to: URL(fileURLWithPath: dir).appendingPathComponent("\(name).png"))
        }
    }

    /// Turn ids may hold `:` (as paths may): a file opened reads its edits by the card's own turn and path, for a file
    /// outside any repository as for one inside it.
    @Test func editedFileReadsAndShowsItsDiffWhenTheTurnIdHoldsAColon() async throws {
        let f = try Fixture(turnId: "turn:1")
        f.click("chg:turn:1")
        await f.readsSettled("the card's runs")
        try f.settle()
        for (path, edit, line) in [(Self.outsidePath, "tc-a", "+new one"), (Self.repoPath, "tc-b", "+let value = 2")] {
            f.click(f.fileHit(path))
            await f.wait("the read of \(edit)") { f.conversation.readsAsked.contains("ids \(edit)") }
            await f.readsSettled("\(edit) held whole")
            let hits = try f.settle()
            #expect(f.cardLines.contains(line), "\(path): its diff is drawn")
            #expect(!hits.contains { $0.id == "chg-retry:turn:1" })
            f.expectNothingOverlapsTheNextRow(hits, path)
        }
    }

    /// The card's height follows a file opened with its edit already held, a read on its way, the diff arrived, a
    /// failed read and a file closed; the next row moves with it and is never overlapped.
    @Test(arguments: ["t1", "turn:1"])
    func changesCardIsLaidOutAgainAtEveryStage(turnId: String) async throws {
        let shots = turnId.contains(":")
        let f = try Fixture(turnId: turnId)
        f.click("chg:\(turnId)")
        await f.readsSettled("the card's runs")
        var hits = try f.settle(shot: shots ? "1-list-collapsed" : nil)
        f.expectNothingOverlapsTheNextRow(hits, "list")
        let listTop = try #require(f.nextRowTop)

        // An edit already held whole: no read, the diff at once.
        f.click(f.fileHit(Self.heldPath))
        hits = try f.settle()
        #expect(f.cardLines.contains("+held new"))
        f.expectNothingOverlapsTheNextRow(hits, "held file open")
        #expect((f.nextRowTop ?? 0) > listTop + 20, "the next row moves down under the open file")
        f.click(f.fileHit(Self.heldPath))
        hits = try f.settle()
        f.expectNothingOverlapsTheNextRow(hits, "held file closed")
        #expect(abs((f.nextRowTop ?? 0) - listTop) < 0.5, "the next row moves back up")

        // A read on its way, then its answer.
        f.conversation.answer("tc-a", with: .hold)
        f.click(f.fileHit(Self.outsidePath))
        await f.wait("the read of tc-a held") { f.conversation.holding }
        hits = try f.settle(shot: shots ? "2-file-loading" : nil)
        #expect(f.controller.timeline.loadingItemIds.contains("tc-a"))
        f.expectNothingOverlapsTheNextRow(hits, "loading")
        let loadingTop = f.nextRowTop ?? 0
        #expect(loadingTop > listTop + 20)
        f.conversation.release()
        await f.readsSettled("tc-a held whole")
        hits = try f.settle(shot: shots ? "3-file-diff" : nil)
        #expect(f.cardLines.contains("+new one"))
        f.expectNothingOverlapsTheNextRow(hits, "diff shown")
        #expect((f.nextRowTop ?? 0) > loadingTop, "the diff is taller than the wait line")

        // A read that fails.
        f.click(f.fileHit(Self.outsidePath))
        f.conversation.answer("tc-b", with: .fail)
        f.click(f.fileHit(Self.repoPath))
        await f.wait("the read of tc-b") { f.conversation.readsAsked.contains("ids tc-b") }
        await f.readsSettled("the read of tc-b ended")
        hits = try f.settle(shot: shots ? "4-file-failed" : nil)
        #expect(hits.contains { $0.id == "chg-retry:\(turnId)" }, "the failure offers Retry")
        f.expectNothingOverlapsTheNextRow(hits, "failed")

        f.click(f.fileHit(Self.repoPath))
        hits = try f.settle()
        f.expectNothingOverlapsTheNextRow(hits, "all files closed")
        #expect(abs((f.nextRowTop ?? 0) - listTop) < 0.5)
    }

    /// A read that ends and leaves the edit a head says it could not load the diff (not an endless Loading…), and
    /// Retry reads it again.
    @Test func editedFileReadThatEndsWithoutItsDiffOffersRetry() async throws {
        let f = try Fixture(turnId: "t1")
        f.click("chg:t1")
        await f.readsSettled("the card's runs")
        try f.settle()
        f.conversation.answer("tc-a", with: .nothing)
        f.click(f.fileHit(Self.outsidePath))
        await f.wait("the read of tc-a") { f.conversation.readsAsked.contains("ids tc-a") }
        await f.readsSettled("the read of tc-a ended")
        var hits = try f.settle()
        #expect(hits.contains { $0.id == "chg-retry:t1" }, "the read that brought nothing offers Retry")
        f.expectNothingOverlapsTheNextRow(hits, "nothing read")

        f.conversation.answer("tc-a", with: .whole)
        let asked = f.conversation.readsAsked.filter { $0 == "ids tc-a" }.count
        f.click("chg-retry:t1")
        await f.wait("tc-a read again") { f.conversation.readsAsked.filter { $0 == "ids tc-a" }.count > asked }
        await f.readsSettled("tc-a held whole")
        hits = try f.settle()
        #expect(f.cardLines.contains("+new one"))
        #expect(!hits.contains { $0.id == "chg-retry:t1" })
        f.expectNothingOverlapsTheNextRow(hits, "read again")
    }

    /// An opened tool or reasoning row held only as its head reads its whole item: Loading… while the read is on its
    /// way; a read that fails, or ends and leaves it a head, says it could not load the details and offers Retry;
    /// Retry reads it again and the details come. The row is laid out again at every stage and the row under it moves
    /// with it, never overlapped.
    @Test(arguments: ["tool:tc-a", "reason:r1"], ["fail", "nothing"])
    func openedHeadOffersRetryWhenItsReadEndsWithoutIt(hit: String, ending: String) async throws {
        let id = String(hit.split(separator: ":", maxSplits: 1)[1])
        let below = id == "r1" ? "tool:tc-a" : "tool:tc-b"
        let shot: (String) -> String? = { ending == "fail" ? "\(id)-\($0)" : nil }
        let crop: (String) -> Bool = { $0 == hit || $0 == below || $0 == "head-retry:\(id)" }
        let f = try Fixture(turnId: "t1")
        f.click("work:w:e1")
        await f.readsSettled("the fold's runs")
        var hits = try f.settle()
        func gap(_ hits: [HitRegion], sourceLocation: SourceLocation = #_sourceLocation) throws -> CGFloat {
            let row = try #require(hits.first { $0.id == hit }, "\(hit) drawn", sourceLocation: sourceLocation)
            let next = try #require(hits.first { $0.id == below }, "\(below) drawn", sourceLocation: sourceLocation)
            return next.rectPt.minY - row.rectPt.minY
        }
        let closedGap = try gap(hits)

        // Opened: Loading… while the read is on its way.
        f.conversation.answer(id, with: .hold)
        f.click(hit)
        await f.wait("the read of \(id) held") { f.conversation.holding }
        hits = try f.settle(shot: shot("1-loading"), crop: crop)
        #expect(f.controller.timeline.loadingItemIds.contains(id))
        #expect(!hits.contains { $0.id == "head-retry:\(id)" }, "no Retry while the read is on its way")
        let loadingGap = try gap(hits)
        #expect(loadingGap > closedGap + 20, "the row grows by the loading line")

        // The read ends without the details: the failure line with Retry, in the loading line's place.
        f.conversation.release(as: ending == "fail" ? .fail : .nothing)
        await f.readsSettled("the read of \(id) ended")
        hits = try f.settle(shot: shot("2-failed"), crop: crop)
        let retry = try #require(hits.first { $0.id == "head-retry:\(id)" }, "the read that ended without the details offers Retry")
        let next = try #require(hits.first { $0.id == below })
        #expect(retry.rectPt.maxY <= next.rectPt.minY, "Retry ends at \(retry.rectPt.maxY), the row below starts at \(next.rectPt.minY)")
        let failedGap = try gap(hits)
        #expect(abs(failedGap - loadingGap) < 0.5, "the failure line takes the loading line's place")

        // Retry reads it again: Loading… again, then the details.
        f.conversation.answer(id, with: .hold)
        let asked = f.conversation.readsAsked.filter { $0 == "ids \(id)" }.count
        f.click("head-retry:\(id)")
        await f.wait("\(id) read again") { f.conversation.holding }
        hits = try f.settle(shot: shot("3-retry-loading"), crop: crop)
        #expect(f.conversation.readsAsked.filter { $0 == "ids \(id)" }.count == asked + 1)
        #expect(!hits.contains { $0.id == "head-retry:\(id)" }, "Loading… while the read is on its way, no Retry")
        let retryGap = try gap(hits)
        #expect(abs(retryGap - loadingGap) < 0.5)

        f.conversation.release()
        await f.readsSettled("\(id) held whole")
        hits = try f.settle(shot: shot("4-retry-loaded"), crop: crop)
        #expect(!hits.contains { $0.id == "head-retry:\(id)" })
        // An opened edit's diff line is its text alone, its sign drawn beside it.
        let detail = f.controller.textSelection.lines.filter { $0.blockID == id }
        #expect(detail.contains { $0.text == (id == "r1" ? "Then the app." : "new one") }, "the details are drawn")
        let lowest = try #require(detail.map(\.rectPt.maxY).max())
        let nextTop = try #require(hits.first { $0.id == below }).rectPt.minY
        #expect(lowest <= nextTop, "the details end at \(lowest), the row below starts at \(nextTop)")
    }

    /// An opened fold reads its runs: Loading… under its summary while the read is on its way; a read that fails says
    /// it could not load the steps and offers Retry; Retry reads the runs again, and once that read ends the line goes.
    /// The fold is laid out again at every stage and its first step moves with it, never overlapped.
    @Test func openedFoldOffersRetryWhenItsReadFails() async throws {
        let fold = "work:w:e1", first = "reason:r1", retryId = "fold-retry:w:e1"
        let crop: (String) -> Bool = { $0 == fold || $0 == first || $0 == retryId }
        let f = try Fixture(turnId: "t1")
        func gap(_ hits: [HitRegion], sourceLocation: SourceLocation = #_sourceLocation) throws -> CGFloat {
            let row = try #require(hits.first { $0.id == fold }, "the fold drawn", sourceLocation: sourceLocation)
            let next = try #require(hits.first { $0.id == first }, "its first step drawn", sourceLocation: sourceLocation)
            return next.rectPt.minY - row.rectPt.minY
        }
        func runReads() -> Int { f.conversation.readsAsked.filter { $0 == "runs w:e1" }.count }

        // Opened: Loading… while the read is on its way.
        f.conversation.answer("w:e1", with: .hold)
        f.click(fold)
        await f.wait("the read of the fold's runs held") { f.conversation.holding }
        var hits = try f.settle(shot: "fold-1-loading", crop: crop)
        #expect(f.controller.timeline.loadingItemIds.contains("w:e1"))
        #expect(!hits.contains { $0.id == retryId }, "no Retry while the read is on its way")
        let loadingGap = try gap(hits)

        // The read fails: the failure line with Retry, in the loading line's place.
        f.conversation.release(as: .fail)
        await f.readsSettled("the read of the fold's runs ended")
        hits = try f.settle(shot: "fold-2-failed", crop: crop)
        let retry = try #require(hits.first { $0.id == retryId }, "the failed read offers Retry")
        let next = try #require(hits.first { $0.id == first })
        #expect(retry.rectPt.maxY <= next.rectPt.minY, "Retry ends at \(retry.rectPt.maxY), the first step starts at \(next.rectPt.minY)")
        let failedGap = try gap(hits)
        #expect(abs(failedGap - loadingGap) < 0.5, "the failure line takes the loading line's place")

        // Retry reads the runs again: Loading… again, then the line goes.
        f.conversation.answer("w:e1", with: .hold)
        let asked = runReads()
        f.click(retryId)
        await f.wait("the fold's runs read again") { f.conversation.holding }
        hits = try f.settle(shot: "fold-3-retry-loading", crop: crop)
        #expect(runReads() == asked + 1)
        #expect(!hits.contains { $0.id == retryId }, "Loading… while the read is on its way, no Retry")
        let retryGap = try gap(hits)
        #expect(abs(retryGap - loadingGap) < 0.5)

        f.conversation.release()
        await f.readsSettled("the fold's runs read")
        hits = try f.settle(shot: "fold-4-retry-loaded", crop: crop)
        #expect(!hits.contains { $0.id == retryId })
        let loadedGap = try gap(hits)
        #expect(loadedGap < loadingGap - 20, "the fold shrinks to its summary once the read ended: \(loadedGap) against \(loadingGap)")
        #expect(loadedGap >= 28, "the first step starts under the summary")
    }

    /// A read is in flight until it ends: an update that delivers the item meanwhile (still a head) leaves it
    /// Loading…, under an open file of the changes card and under its opened row, not the failure line. Opening the
    /// row leaves the item to the read already on its way.
    @Test func anUpdateDuringAReadKeepsItLoadingUntilTheReadEnds() async throws {
        let f = try Fixture(turnId: "t1")
        f.click("chg:t1")
        await f.readsSettled("the card's runs")
        f.click("work:w:e1")
        await f.readsSettled("the fold's runs")
        try f.settle()
        f.conversation.answer("tc-a", with: .hold)
        f.click(f.fileHit(Self.outsidePath))
        await f.wait("the read of tc-a held") { f.conversation.holding }
        f.click("tool:tc-a")
        let cardCrop: (String) -> Bool = { $0.hasPrefix("chg") }
        var hits = try f.settle(shot: "card-1-loading", crop: cardCrop)
        try await Task.sleep(for: .milliseconds(100))
        #expect(f.conversation.readsAsked.filter { $0 == "ids tc-a" }.count == 1, "the row's read is the one on its way")

        let head = try #require(f.conversation.held("tc-a"))
        f.controller.applyPush(.apply(headerJSON: "", upserts: [head], removed: []))
        hits = try f.settle(shot: "card-2-update-during-read", crop: cardCrop)
        #expect(f.controller.timeline.loadingItemIds.contains("tc-a"), "the read has not ended")
        #expect(!hits.contains { $0.id == "chg-retry:t1" }, "the card's file still says Loading…")
        #expect(!hits.contains { $0.id == "head-retry:tc-a" }, "the row still says Loading…")
        f.expectNothingOverlapsTheNextRow(hits, "update during the read")

        f.conversation.release()
        await f.readsSettled("tc-a held whole")
        hits = try f.settle(shot: "card-3-read-ended", crop: cardCrop)
        #expect(f.cardLines.contains("+new one"))
        #expect(f.controller.textSelection.lines.contains { $0.blockID == "tc-a" && $0.text == "new one" }, "the opened row draws the diff")
        #expect(!hits.contains { $0.id == "chg-retry:t1" || $0.id == "head-retry:tc-a" })
        f.expectNothingOverlapsTheNextRow(hits, "read ended")
    }
}
#endif
