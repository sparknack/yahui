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

/// A conversation whose header and items change as the test says: first the state the client kept from an earlier run,
/// then this run's.
private final class KeptConversation: ConversationHandle, @unchecked Sendable {
    private let lock = NSLock()
    private var headerValue: ConversationHeaderValue
    private var order: [String]
    private var itemsById: [String: String]

    init(header: ConversationHeaderValue, items: [(String, String)]) {
        headerValue = header
        order = items.map(\.0)
        itemsById = Dictionary(uniqueKeysWithValues: items)
    }

    /// This run's snapshot: its header, and the items that came since after the kept ones.
    func goLive(_ header: ConversationHeaderValue, adding items: [(String, String)]) {
        lock.withLock {
            headerValue = header
            for (id, json) in items { order.append(id); itemsById[id] = json }
        }
    }

    func next() async -> ConversationSignal? { nil }
    func header() -> ConversationHeaderValue? { lock.withLock { headerValue } }
    func itemStamps() -> [String: ItemStampValue] {
        lock.withLock { Dictionary(uniqueKeysWithValues: order.map { ($0, ItemStampValue(revision: "1", head: false)) }) }
    }
    func items(ids: [String]) -> [String] { lock.withLock { ids.compactMap { itemsById[$0] } } }
    func loadEarlier(limit: UInt32?) async throws -> Int { 0 }
    func loadItems(ids: [String], runs: [String], head: Bool, since: String?) async throws -> Int { 0 }
    func readContent(id: String, version: String, size: UInt64, offset: UInt64, maxBytes: UInt64) async throws -> ContentChunkValue {
        ContentChunkValue(data: Data(), nextOffset: 0, eof: true, size: 0)
    }
    func outbox() -> [OutboxEntryValue] { [] }
    func sendPrompt(_ text: String) async throws -> SentValue { SentValue(commandId: "c1", receipt: "delivered") }
    func sendPrompt(_ text: String, attachments: [String], force: Bool) async throws -> SentValue { try await sendPrompt(text) }
    func stop() async throws -> SentValue { SentValue(commandId: "s1", receipt: "delivered") }
    func steer() async throws -> SentValue { SentValue(commandId: "st1", receipt: "delivered") }
    func answer(requestId: String, optionId: String, text: String?, answers: [QuestionAnswerValue]) async throws -> SentValue {
        SentValue(commandId: "a1", receipt: "delivered")
    }
    func check(commandId: String) async throws {}
    func resolve(commandId: String) async throws {}
    func dismiss(commandId: String) {}
    func close() {}
}

/// A start (01.01 §6.5): the chat opens with the rows this device kept, held as unreachable, and this run's first
/// snapshot replaces them in place: the row at the top stays where it is, and following stays as the kept place had it.
/// While no hub reaches the machine no card lies over the rows.
@Suite("ZeroKit chat: the kept state at a start", .serialized)
@MainActor
struct ZeroKitKeptStateTests {
    nonisolated static func item(_ i: Int) -> (String, String) {
        let kind = i % 2 == 0 ? "user_message" : "assistant_message"
        return ("m\(i)", #"{"id":"m\#(i)","position":"\#(100 + i)","revision":"1","turn_id":"t\#(i / 2)","kind":"\#(kind)","blocks":[{"type":"text","body":{"text":"Note \#(i): the queue drains and the write rate holds steady through the night."}}]}"#)
    }

    /// The kept header (the activity stale, every intent `unreachable`), or this run's.
    nonisolated static func header(kept: Bool, stale: Bool? = nil) -> ConversationHeaderValue {
        let stale = stale ?? kept
        return ConversationHeaderValue(conversationId: "c1", agentKind: "example", agentName: "Example", generation: "g1",
                                       revision: kept ? "3" : "4", title: "Session", infoJSON: #"{"title":"Session"}"#,
                                       liveJSON: #"{"activity":{"state":"idle"\#(stale ? #","freshness":"stale","observed_at":"2026-01-01T10:00:00Z""# : "")}}"#,
                                       capabilitiesJSON: kept ? #"{"available":[],"unavailable":{"prompt.submit":"unreachable","agent.interrupt":"unreachable"}}"#
                                           : #"{"available":["prompt.submit"]}"#,
                                       kept: kept)
    }

    @MainActor
    final class Fixture {
        let model = AppModel(storage: MemoryStorage())
        let controller: ZeroKitChatController
        let canvas: ZeroKitCanvasView
        fileprivate let conversation: KeptConversation
        let session: ChatSession
        let viewport = CGSize(width: 720, height: 520)
        private var now = 10.0

        /// The session holds the kept state before any refresh, as a watch the client seeded at a start does.
        init(header: ConversationHeaderValue = ZeroKitKeptStateTests.header(kept: true)) throws {
            conversation = KeptConversation(header: header, items: (0..<24).map(ZeroKitKeptStateTests.item))
            session = ChatSession(machineId: "m1", conversationId: "c1", handle: conversation)
            controller = ZeroKitChatController(machineId: "m1", paneId: "p1", model: model)
            controller.theme = Theme.system(for: .light)
            canvas = try ZeroKitCanvasView(frame: NSRect(origin: .zero, size: viewport))
            canvas.isLightMode = true
            canvas.controller = controller
            controller.canvasView = canvas
            controller.contentInsetBottom = 90
            controller.attach(session: session, launchJSON: nil)
            canvas.layoutSubtreeIfNeeded()
            try settle()
        }

        func settle() throws {
            _ = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
            for _ in 0..<90 {
                _ = controller.step(dt: 1.0 / 60.0, viewportPt: viewport, now: now)
                now += 1.0 / 60.0
            }
            _ = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
        }

        /// This run's first snapshot, one answer more at the end, refreshed as its signal is.
        func goLive() throws {
            conversation.goLive(ZeroKitKeptStateTests.header(kept: false), adding: [ZeroKitKeptStateTests.item(24)])
            session.refresh()
            try settle()
        }
    }

    @Test func aKeptPlaceAboveTheEndHoldsWhenThisRunsSnapshotTakesOver() throws {
        let f = try Fixture()
        // Reading above the end, as the kept place was.
        f.controller.isAutoFollow = false
        f.controller.scroll.snapTo(f.controller.scroll.maxOffset * 0.4)
        try f.settle()
        let before = try #require(f.controller.rowsOnScreenForTesting().first)
        #expect(f.controller.scroll.maxOffset - f.controller.scroll.offset > 200, "above the end")

        try f.goLive()
        let after = try #require(f.controller.rowsOnScreenForTesting().first)
        #expect(after.id == before.id && abs(after.screenTop - before.screenTop) < 0.5, "the top row stays: \(before.id)@\(before.screenTop) → \(after.id)@\(after.screenTop)")
        #expect(!f.controller.isAutoFollow, "a place above the end does not follow")
        #expect(f.controller.timeline.orderedEntries.last?.id == "m24", "the answer that came is there, below")
    }

    @Test func aKeptPlaceAtTheEndFollowsThisRunsSnapshot() throws {
        let f = try Fixture()
        #expect(f.controller.isAutoFollow && f.controller.scroll.offset == f.controller.scroll.maxOffset, "the kept place is the end")

        try f.goLive()
        #expect(f.controller.isAutoFollow)
        #expect(abs(f.controller.scroll.offset - f.controller.scroll.maxOffset) < 0.5, "at the new end")
        #expect(f.controller.rowsOnScreenForTesting().last?.id == "m24", "the answer that came is in view")
    }

    /// While no hub reaches the machine a stale activity draws no card over the rows; the same stale activity of a
    /// machine that is reached ("Status unknown") does.
    @Test func noCardOverTheRowsWhileTheMachineIsNotReached() throws {
        let f = try Fixture()
        #expect(f.controller.timeline.header.banner != nil, "the kept activity is stale")
        #expect(f.controller.timeline.header.shownBanner == nil && f.controller.bannerSpace == 0)

        let g = try Fixture(header: Self.header(kept: false, stale: true))
        #expect(g.controller.timeline.header.shownBanner != nil && g.controller.bannerSpace > 0)
    }
}
#endif
