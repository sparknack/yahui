import Foundation
import Testing
@testable import AppState

// The chat state: modes from the binding, the composer from capabilities,
// the session telling the view only what changed.

final class FakeConversation: ConversationHandle, @unchecked Sendable {
    var head: ConversationHeaderValue?
    /// Id → revision of the items held; `heads`: those held as heads.
    var stamps: [String: String] = [:]
    var heads: Set<String> = []
    var fetched: [[String]] = []
    var sent: [String] = []
    var box: [OutboxEntryValue] = []
    var closed = false
    private var continuation: AsyncStream<ConversationSignal>.Continuation?
    private lazy var stream: AsyncStream<ConversationSignal> = AsyncStream { self.continuation = $0 }
    private var iterator: AsyncStream<ConversationSignal>.AsyncIterator?

    init() { _ = stream }

    func emit(_ s: ConversationSignal) { continuation?.yield(s) }
    func next() async -> ConversationSignal? {
        if iterator == nil { iterator = stream.makeAsyncIterator() }
        return await iterator?.next()
    }
    func header() -> ConversationHeaderValue? { head }
    func itemStamps() -> [String: ItemStampValue] {
        Dictionary(uniqueKeysWithValues: stamps.map { ($0.key, ItemStampValue(revision: $0.value, head: heads.contains($0.key))) })
    }
    /// Item JSON by id (else a bare item with its stamp).
    var itemJSON: [String: String] = [:]
    func items(ids: [String]) -> [String] {
        fetched.append(ids.sorted())
        return ids.map { itemJSON[$0] ?? "{\"id\":\"\($0)\",\"rev\":\"\(stamps[$0] ?? "")\"}" }
    }
    var earlierLimits: [UInt32?] = []
    func loadEarlier(limit: UInt32?) async throws -> Int { earlierLimits.append(limit); carried.append("older \(TraceScope.id ?? "-")"); return 0 }
    /// `agent.items` reads asked ("runs w:i2 head since 11", "ids i4"), and the revisions each read adds (nil: it
    /// fails), merged as the client library merges: heads when `head`, and a head never in place of the whole
    /// item of the same revision.
    var itemReads: [String] = []
    var itemsRead: [String: String]? = [:]
    func loadItems(ids: [String], runs: [String], head: Bool, since: String?) async throws -> Int {
        var asked: String = runs.isEmpty ? "ids " + ids.joined(separator: ",") : "runs " + runs.joined(separator: ",")
        if head { asked += " head" }
        if let since { asked += " since " + since }
        itemReads.append(asked)
        guard let read = itemsRead else { throw ChatSendError(code: "resync_required", message: "stale generation") }
        for (id, rev) in read {
            let wholeHeld = stamps[id] == rev && !heads.contains(id)
            stamps[id] = rev
            if !head { heads.remove(id) } else if !wholeHeld { heads.insert(id) }
        }
        return read.count
    }
    func readContent(id: String, version: String, size: UInt64, offset: UInt64, maxBytes: UInt64) async throws -> ContentChunkValue {
        ContentChunkValue(data: Data("héllo".utf8), nextOffset: 6, eof: false, size: 100)
    }
    func outbox() -> [OutboxEntryValue] { box }
    /// The trace each call carried (`TraceScope.id`; latency traces): "send tr1", "resolve -", ….
    var carried: [String] = []
    /// `resolve` fails with this code (nil: resolved).
    var resolveError: String?
    func sendPrompt(_ text: String) async throws -> SentValue {
        sent.append(text)
        carried.append("send \(TraceScope.id ?? "-")")
        if text.hasPrefix("/quit") { return SentValue(commandId: "c1", receipt: "refused", reason: "exits_agent") }
        if text.hasPrefix("unknown screen") {
            return SentValue(commandId: "c1", receipt: "refused", reason: "screen_unknown", overridable: true,
                             diagnosis: ScreenDiagnosisValue(screenShape: "rule(─,full) / prompt(›,bold)", agentVersion: "0.174.0"))
        }
        return SentValue(commandId: "c1", receipt: "delivered")
    }
    /// Sends with `force` ("Send anyway"), and the entries sent anyway, in order.
    var forced: [String] = []
    var sentAnyway: [String] = []
    func sendPrompt(_ text: String, attachments: [String], force: Bool) async throws -> SentValue {
        guard force else { return try await sendPrompt(text) }
        forced.append(text)
        return SentValue(commandId: "c7", receipt: "delivered")
    }
    func sendAnyway(commandId: String) async throws -> SentValue {
        sentAnyway.append(commandId)
        if commandId == "c-busy" { throw ChatSendError(code: "not_overridable", message: "not a refusal that may be overridden") }
        return SentValue(commandId: "c8", receipt: "pending")
    }
    func stop() async throws -> SentValue { SentValue(commandId: "c2", receipt: "delivered") }
    func steer() async throws -> SentValue { SentValue(commandId: "c4", receipt: "delivered") }
    var answers: [(String, String)] = []
    /// Each answer's per-question choices (empty for an answer by one option).
    var questionAnswers: [[QuestionAnswerValue]] = []
    /// Each answer's text typed for the option (nil: none).
    var answerTexts: [String?] = []
    var answerReceipt = SentValue(commandId: "c3", receipt: "delivered")
    var dismissed: [String] = []
    func answer(requestId: String, optionId: String, text: String?, answers each: [QuestionAnswerValue]) async throws -> SentValue {
        answers.append((requestId, optionId))
        answerTexts.append(text)
        questionAnswers.append(each)
        if answerReceipt.receipt == "refused" {
            box.append(OutboxEntryValue(commandId: answerReceipt.commandId, kind: "request.answer", receipt: "refused", reason: answerReceipt.reason))
        }
        return answerReceipt
    }
    func check(commandId: String) async throws {}
    func resolve(commandId: String) async throws {
        carried.append("resolve \(TraceScope.id ?? "-")")
        if let resolveError { throw ChatSendError(code: resolveError, message: "") }
    }
    func dismiss(commandId: String) { dismissed.append(commandId); box.removeAll { $0.commandId == commandId } }
    func close() { closed = true; continuation?.finish() }
    /// `agent.reread` answers by gap item id (absent: the protocol's default, not supported).
    var rereads: [String: String] = [:]
    var rereadAsked: [String] = []
    func rereadJSON(itemId: String) async throws -> String {
        rereadAsked.append(itemId)
        guard let j = rereads[itemId] else { throw ChatSendError(code: "not_supported", message: "") }
        return j
    }
    var settings: [(String, String)] = []
    func commandsJSON() async throws -> String { #"{"agent":"codex","table_version":"0.170.0","commands":[{"text":"/model","behavior":"picker","origin":"builtin","provenance":"t"}]}"# }
    func setSetting(category: String, value: String) async throws -> SentValue {
        settings.append((category, value))
        return SentValue(commandId: "c5", receipt: "delivered", resultJSON: #"{"confirmed":true,"observed":"medium","from":"screen"}"#)
    }
    /// `agent.verify_session`'s answers, one per check (nil: refused with draft_present).
    var verifies: [String?] = []
    func verifySession() async throws -> SentValue {
        guard !verifies.isEmpty, let j = verifies.removeFirst() else { throw ChatSendError(code: "draft_present", message: "the input box holds a draft") }
        return SentValue(commandId: "c9", receipt: "delivered", resultJSON: j)
    }
}

@Suite("Chat") @MainActor
struct ChatTests {
    @Test func defaultModeComesFromTheBinding() {
        #expect(PaneModePolicy.defaultMode(.bound(conversationId: "c", token: "t", agentKind: "anything", agentName: nil)) == .chat)
        #expect(PaneModePolicy.defaultMode(.unavailable(reason: "no_agent")) == .terminal)
        #expect(PaneModePolicy.defaultMode(nil) == .terminal)
        let store = ChatStore(storage: MemoryStorage())
        let b = ChatBindingInfo.bound(conversationId: "c", token: "t", agentKind: "claude", agentName: nil)
        #expect(store.mode(machineId: "m", paneId: "p", binding: b) == .chat)
        store.setMode(.terminal, machineId: "m", paneId: "p")
        #expect(store.mode(machineId: "m", paneId: "p", binding: b) == .terminal)
        #expect(store.mode(machineId: "m", paneId: "p", binding: nil) == .terminal, "no conversation: always the terminal")
    }

    @Test func unboundAgentPaneExplainsWhyAndWhatToDo() {
        // No agent: nothing to explain (the toggle stays hidden).
        #expect(ChatUnavailableText.text(reason: "no_agent", remedies: [], agent: nil) == nil)
        let unsupported = ChatUnavailableText.text(reason: "agent_unsupported", remedies: [], agent: "opencode")!
        #expect(unsupported.contains("does not read") && unsupported.contains("opencode"))
        let pi = ChatUnavailableText.text(reason: "awaiting_first_prompt",
                                          remedies: [ChatRemedy(kind: "first_prompt"), ChatRemedy(kind: "install_integration", command: "herdr integration install pi")],
                                          agent: "pi")!
        #expect(pi.contains("first prompt") && pi.contains("herdr integration install pi") && pi.contains("restart pi"))
        let amb = ChatUnavailableText.text(reason: "identity_ambiguous", remedies: [], agent: "omp")!
        #expect(amb.contains("more than one"))
        #expect(ChatUnavailableText.text(reason: "identity_unproven", remedies: [], agent: nil)!.contains("cannot prove"))
    }

    /// The check offered beside the first prompt and the integration: one
    /// hint fits a session that exists (the chat button checks it) and a
    /// new one (its first message in the terminal first); the integration
    /// stays; the plain first-prompt fix ("the chat appears then") does not
    /// show, as the chat may need the check after it. Before: the hint
    /// alone, nothing for a new session, the integration dropped.
    @Test func sessionCheckHintFitsANewAndAnExistingSession() {
        let remedies = [ChatRemedy(kind: "first_prompt"), ChatRemedy(kind: "verify_session"),
                        ChatRemedy(kind: "install_integration", command: "herdr integration install example")]
        let text = ChatUnavailableText.checkHint(remedies: remedies, agent: "Example Agent")!
        #expect(text.contains("chat button"))
        #expect(text.contains("new session") && text.contains("first message in the terminal"))
        #expect(text.contains("herdr integration install example"))
        #expect(!text.contains(L10n.t("chat.unbound.fix.firstPrompt")))
        #expect(ChatUnavailableText.checkHint(remedies: [ChatRemedy(kind: "first_prompt")], agent: nil) == nil)
        // The text of a toggle that cannot run the check does not name it.
        let off = ChatUnavailableText.text(reason: "awaiting_first_prompt", remedies: remedies, agent: "Example Agent")!
        #expect(!off.contains("chat button") && !off.contains("verify_session") && off.contains("herdr integration install example"))
    }

    @Test func agentNamesAsTheAgentsSpellThem() {
        #expect(ChatSession.displayName("opencode") == "opencode")
        #expect(L10n.agentName("opencode") == "opencode")
        #expect(ChatSession.displayName("codex") == "Codex" && ChatSession.displayName("omp") == "Pi")
        #expect(ChatSession.displayName("agy") == "Antigravity CLI" && L10n.agentName("agy") == "Antigravity CLI")
        #expect(ChatSession.displayName("Antigravity CLI") == "Antigravity CLI")
    }

    @Test func composerFromCapabilities() {
        let both = ComposerState.from(capabilitiesJSON: #"{"available":["prompt.submit","agent.interrupt"],"unavailable":{}}"#, viewOnly: false, child: false, agentName: "Claude")
        #expect(both == ComposerState(mode: "send", canSend: true))
        let idle = ComposerState.from(capabilitiesJSON: #"{"available":["prompt.submit"],"unavailable":{"agent.interrupt":"not_working"}}"#, viewOnly: false, child: false, agentName: "Claude")
        #expect(idle == both, "Stop's availability is not the composer state's")
        let busy = ComposerState.from(capabilitiesJSON: #"{"available":[],"unavailable":{"prompt.submit":"outcome_unknown","agent.interrupt":"outcome_unknown"}}"#, viewOnly: false, child: false, agentName: "Claude")
        #expect(busy.mode == "send" && !busy.canSend && busy.sendReason == "outcome_unknown")
        let view = ComposerState.from(capabilitiesJSON: #"{"available":[],"unavailable":{"prompt.submit":"view_only"}}"#, viewOnly: false, child: false, agentName: "Claude")
        #expect(view.mode == "readonly" && view.reason == "View only on this device")
        let none = ComposerState.from(capabilitiesJSON: "{}", viewOnly: false, child: false, agentName: "Ferret")
        #expect(none.mode == "readonly")
        #expect(ComposerState.from(capabilitiesJSON: "{}", viewOnly: true, child: false, agentName: "x").reason == "View only on this device")
    }

    /// The composer state the page is given carries nothing about Stop: the page offers Stop by the
    /// conversation's capabilities (03.03 §7.3). Reading one does not depend on Stop fields, present or absent.
    @Test func theComposerStateHasNoStopFields() throws {
        let s = ComposerState.from(capabilitiesJSON: #"{"available":["prompt.submit","agent.interrupt"],"unavailable":{}}"#, viewOnly: false, child: false, agentName: "Claude")
        let sent = try #require(try JSONSerialization.jsonObject(with: JSONEncoder().encode(s)) as? [String: Any])
        #expect(Set(sent.keys) == ["mode", "reason", "canSend"], "\(sent.keys.sorted())")
        for json in [#"{"mode":"send","reason":"","canSend":true}"#,
                     #"{"mode":"send","reason":"","canSend":true,"canStop":true,"stopReason":"not_working"}"#] {
            #expect(try JSONDecoder().decode(ComposerState.self, from: Data(json.utf8)) == ComposerState(mode: "send", canSend: true), "\(json)")
        }
    }

    /// A watch that ended before the page listened (an iPhone sub-agent sheet whose page was still
    /// loading): a replay tells the page again, so it says why instead of loading forever.
    @Test func aReplayTellsAWatchThatEnded() async throws {
        let fake = FakeConversation()
        let s = ChatSession(machineId: "m", conversationId: "c", handle: fake)
        fake.emit(.closed("runtime_offline"))
        for _ in 0..<50 where s.closedReason == nil { try await Task.sleep(nanoseconds: 10_000_000) }
        #expect(s.closedReason == "runtime_offline")
        var pushes: [ChatPush] = []
        s.sink = { pushes.append($0) }
        #expect(pushes.last == .closed("runtime_offline"), "the sink set: the replay ends with the closure")
        pushes = []
        s.replay()
        #expect(pushes.last == .closed("runtime_offline"), "a page reloaded: again")
    }

    /// A command a chip sends for the user is no entry of any view's outbox: delivered, it stays out while the client
    /// still holds it; refused, it is dismissed (the chip says the reason). Other entries are pushed as they are.
    @Test func aChipCommandIsNotInTheViewsOutbox() async throws {
        let fake = FakeConversation()
        let s = ChatSession(machineId: "m", conversationId: "c", handle: fake)
        var pushes: [ChatPush] = []
        s.sink = { pushes.append($0) }
        let other = OutboxEntryValue(commandId: "c0", kind: "prompt.submit", text: "/model", receipt: "delivered")
        // (The fake's send names the entry `c1`; it is held when the receipt comes.)
        fake.box = [other, OutboxEntryValue(commandId: "c1", kind: "prompt.submit", text: "/model", receipt: "delivered")]
        let r = await s.sendCommand("/model")
        #expect(r.receipt == "delivered")
        pushes = []
        await s.check("c1")
        #expect(pushes == [.outbox([other])], "the user's own /model stays, the chip's does not")
        #expect(s.outbox == [other])
        fake.box = []
        let refused = await s.sendCommand("/quit")
        #expect(refused.receipt == "refused" && fake.dismissed == ["c1"])
    }

    @Test func sessionPushesOnlyWhatChanged() async throws {
        let fake = FakeConversation()
        fake.head = ConversationHeaderValue(conversationId: "c", agentKind: "claude", generation: "g1", revision: "1")
        fake.stamps = ["a": "1", "b": "1"]
        let s = ChatSession(machineId: "m", conversationId: "c", handle: fake)
        var pushes: [ChatPush] = []
        s.sink = { pushes.append($0) }
        #expect(pushes.contains(.reset))
        let firstApply = pushes.compactMap { if case let .apply(_, u, _) = $0 { return u.count } else { return nil } }
        #expect(firstApply == [2])
        pushes = []
        fake.stamps = ["a": "1", "b": "2", "c": "1"]
        s.refresh()
        #expect(fake.fetched.last == ["b", "c"], "only the revised and the new item")
        pushes = []
        fake.stamps = ["a": "1", "c": "1"]
        s.refresh()
        guard case let .apply(_, u, removed)? = pushes.first(where: { if case .apply = $0 { return true }; return false }) else {
            Issue.record("no apply"); return
        }
        #expect(u.isEmpty && removed == ["b"])
        pushes = []
        fake.head?.generation = "g2"
        s.refresh()
        #expect(pushes.first == .reset, "a new generation starts over")
        s.close()
        #expect(fake.closed)
    }

    /// An observer given the held state (a preload's, or what this device kept) holds that generation: the first
    /// refresh pushes only what changed, in place. A refresh that starts the view over (a new generation) pushes the
    /// outbox after the reset: the reset emptied it, and the handle may not signal the outbox again until an entry
    /// changes, so a prompt on its way would vanish from the view meanwhile.
    @Test func aResetByARefreshPushesTheOutboxAgain() {
        let fake = FakeConversation()
        fake.head = ConversationHeaderValue(conversationId: "c", agentKind: "claude", generation: "g1", revision: "1")
        fake.stamps = ["a": "1"]
        let s = ChatSession(machineId: "m", conversationId: "c", handle: fake)
        var pushes: [ChatPush] = []
        s.addObserver { pushes.append($0) }
        let entry = OutboxEntryValue(commandId: "c1", kind: "prompt.submit", text: "hello", receipt: "pending")
        fake.box = [entry]
        func outboxAfterTheLastReset() -> [OutboxEntryValue]? {
            guard let r = pushes.lastIndex(of: .reset) else { return nil }
            return pushes[r...].compactMap { if case let .outbox(o) = $0 { return o } else { return nil } }.last
        }
        pushes = []
        fake.stamps["b"] = "1"
        s.refresh()
        #expect(!pushes.contains(.reset), "the first refresh of the generation the observer holds: \(pushes)")
        #expect(pushes.contains { if case .apply(_, let u, let r) = $0 { return u.count == 1 && r.isEmpty } else { return false } },
                "only the item that came: \(pushes)")
        pushes = []
        fake.head?.generation = "g2"
        s.refresh()
        #expect(outboxAfterTheLastReset() == [entry], "a new generation: \(pushes)")
    }

    /// Earlier pages are read a page at a time with the page size, not hundreds of entries.
    @Test func earlierPagesAreSmall() async throws {
        let fake = FakeConversation()
        fake.head = ConversationHeaderValue(conversationId: "c", agentKind: "codex", generation: "g1", revision: "1", hasMore: true)
        let s = ChatSession(machineId: "m", conversationId: "c", handle: fake)
        s.refresh()
        s.loadEarlier()
        for _ in 0..<50 where fake.earlierLimits.isEmpty { await Task.yield() }
        #expect(fake.earlierLimits == [ConversationPaging.earlier])
    }

    /// The first watch reads at least five screens of view entries, from the visible height, within the floor and the protocol's maximum.
    @Test func firstWatchIsFiveScreens() {
        #expect(ConversationPaging.first(visibleHeight: 0) == 60, "unknown: the floor")
        #expect(ConversationPaging.first(visibleHeight: 400) == 60, "a small view: the floor")
        #expect(ConversationPaging.first(visibleHeight: 1080) == 75, "5 × 1080 / 72")
        #expect(ConversationPaging.first(visibleHeight: 1440) == 100)
        #expect(ConversationPaging.first(visibleHeight: 10_000) == 200, "never more than a watch may ask")
        #expect(ConversationPaging.first(visibleHeight: .infinity) == 60)
    }

    /// Work loaded on demand (03.03 §8.1): a fold's members read with agent.items reach the view as any change.
    @Test func loadItemsPushesWhatWasReadAsAnyChange() async throws {
        let fake = FakeConversation()
        fake.head = ConversationHeaderValue(conversationId: "c", agentKind: "codex", generation: "g1", revision: "4")
        fake.stamps = ["p1": "1", "w:i2": "4"]
        let s = ChatSession(machineId: "m", conversationId: "c", handle: fake)
        var pushes: [ChatPush] = []
        s.sink = { pushes.append($0) }
        pushes = []
        fake.itemsRead = ["i2": "2", "i4": "4"]
        let error = await s.loadItems(ids: [], runs: ["w:i2"], head: true, since: nil)
        #expect(error == nil)
        #expect(fake.itemReads == ["runs w:i2 head"])
        let upserts = pushes.compactMap { if case let .apply(_, u, _) = $0 { return u } else { return nil } }.flatMap { $0 }
        #expect(upserts.count == 2, "the members read, and nothing else")
        #expect(fake.fetched.last == ["i2", "i4"])
        // Read again since a revision, and a read that fails says so (nothing is pushed for it).
        pushes = []
        fake.itemsRead = nil
        let failed = await s.loadItems(ids: [], runs: ["w:i2"], head: true, since: "4")
        #expect(failed != nil)
        #expect(fake.itemReads.last == "runs w:i2 head since 4")
        #expect(pushes.allSatisfy { if case let .apply(_, u, _) = $0 { return u.isEmpty } else { return true } })
    }

    /// The whole item read in place of its head at the same revision (03.03 §8.3) reaches the view, once: a row
    /// opened draws its details instead of "Couldn't load the details".
    @Test func aWholeItemReadAtItsHeadsRevisionReachesTheViewOnce() async throws {
        let fake = FakeConversation()
        fake.head = ConversationHeaderValue(conversationId: "c", agentKind: "claude", generation: "g1", revision: "4")
        fake.stamps = ["w:i4": "4", "i4": "4"]
        fake.heads = ["i4"]
        let head = #"{"id":"i4","kind":"tool_call","revision":"4","head":true}"#
        fake.itemJSON["i4"] = head
        let s = ChatSession(machineId: "m", conversationId: "c", handle: fake)
        var pushes: [ChatPush] = []
        s.sink = { pushes.append($0) }
        func upserts() -> [String] { pushes.compactMap { if case let .apply(_, u, _) = $0 { return u } else { return nil } }.flatMap { $0 } }
        #expect(upserts().contains(head))
        pushes = []
        let whole = #"{"id":"i4","kind":"tool_call","revision":"4","input":{"command":"ls"}}"#
        fake.itemJSON["i4"] = whole
        fake.itemsRead = ["i4": "4"]
        let error = await s.loadItems(ids: ["i4"], runs: [], head: false, since: nil)
        #expect(error == nil)
        #expect(upserts() == [whole], "the whole item, and nothing else")
        // Nothing changed since: nothing is pushed again.
        pushes = []
        s.refresh()
        #expect(upserts().isEmpty)
        // Its run read as heads afterwards keeps it whole: nothing is pushed again either.
        _ = await s.loadItems(ids: [], runs: ["w:i4"], head: true, since: nil)
        #expect(upserts().isEmpty)
    }

    #if DEBUG
    /// The walkthrough's constructed request (debug overlay) stays in every
    /// header the session pushes, refreshes included, until it is cleared.
    @Test func overlayStaysThroughRefreshes() throws {
        let fake = FakeConversation()
        fake.head = ConversationHeaderValue(conversationId: "c", agentKind: "claude", generation: "g1", revision: "1")
        let s = ChatSession(machineId: "m", conversationId: "c", handle: fake)
        var heads: [String] = []
        s.sink = { if case let .apply(h, _, _) = $0 { heads.append(h) } }
        func live(_ h: String) throws -> Any? {
            (try JSONSerialization.jsonObject(with: Data(h.utf8)) as? [String: Any])?["live"]
        }
        s.overlay = (live: #"{"requests":[{"id":"rq"}]}"#, capabilities: #"{"available":["request.answer"]}"#)
        s.refresh()
        let withOverlay = try heads.map { try (live($0) as? [String: Any])?["requests"] as? [[String: Any]] }
        #expect(withOverlay.suffix(2).allSatisfy { $0?.first?["id"] as? String == "rq" }, "the replay and the next refresh")
        heads = []
        s.overlay = nil
        #expect(try heads.last.map { try live($0) is NSNull } == true, "the source's own live state (none) again")
    }
    #endif

    @Test func utf8BoundaryKeepsWholeCharacters() {
        let d = Data("aé".utf8) // 61 c3 a9
        #expect(ChatSession.utf8Boundary(d) == 3)
        #expect(ChatSession.utf8Boundary(d.prefix(2)) == 1, "a cut lead byte waits for the next read")
        #expect(ChatSession.utf8Boundary(Data("😀".utf8).prefix(3)) == 0)
    }

    @Test func sendReturnsTheReceipt() async {
        let fake = FakeConversation()
        fake.head = ConversationHeaderValue(conversationId: "c", agentKind: "claude", generation: "g1", revision: "1")
        let s = ChatSession(machineId: "m", conversationId: "c", handle: fake)
        let ok = await s.send("hello")
        #expect(ok.receipt == "delivered")
        #expect(ok.commandId == "c1", "the page follows its send by the command")
        let command = await s.send("/model x")
        #expect(command.receipt == "delivered" && fake.sent.last == "/model x", "a command is sent as typed")
        let refused = await s.send("/quit")
        #expect(refused.receipt == "refused" && refused.reason == "exits_agent", "the source's refusal is shown as given")
        s.close()
    }

    /// Send anyway (03.03 §9): a refusal that may be overridden reaches the page with its mark and diagnosis;
    /// the composer's text goes again with `force`; a refused entry is sent anyway by its command.
    @Test func sendAnywayGoesWithForceAndARefusalSaysItMayBeOverridden() async {
        let fake = FakeConversation()
        fake.head = ConversationHeaderValue(conversationId: "c", agentKind: "codex", generation: "g1", revision: "1")
        let s = ChatSession(machineId: "m", conversationId: "c", handle: fake)
        let refused = await s.send("unknown screen: list files")
        #expect(refused.receipt == "refused" && refused.reason == "screen_unknown" && refused.overridable)
        #expect(refused.diagnosis == ScreenDiagnosisValue(screenShape: "rule(─,full) / prompt(›,bold)", agentVersion: "0.174.0"))
        let page = refused.page
        #expect(page["overridable"] as? Bool == true)
        #expect(page["diagnosis"] as? [String: String] == ["screen_shape": "rule(─,full) / prompt(›,bold)", "agent_version": "0.174.0"])
        #expect(fake.forced.isEmpty, "never forced by itself")

        let forced = await s.send("unknown screen: list files", force: true)
        #expect(forced.receipt == "delivered" && forced.commandId == "c7")
        #expect(fake.forced == ["unknown screen: list files"])
        #expect(forced.page["overridable"] == nil && forced.page["diagnosis"] == nil, "only a refusal carries them")

        let again = await s.sendAnyway("c1")
        #expect(again.receipt == "pending" && again.commandId == "c8" && fake.sentAnyway == ["c1"])
        let no = await s.sendAnyway("c-busy")
        #expect(no.receipt == "refused" && no.reason == "not_overridable" && !no.overridable)

        // A delivered receipt never says it may be overridden, whatever the value carries.
        #expect(!SendReceipt(SentValue(commandId: "x", receipt: "delivered", overridable: true)).overridable)
        // The outbox entry carries them for the page in the protocol's shape.
        let entry = OutboxEntryValue(commandId: "c1", kind: "prompt.submit", receipt: "refused", reason: "screen_unknown", overridable: true,
                                     diagnosis: ScreenDiagnosisValue(screenShape: "rule(─,full)", agentVersion: nil))
        let json = String(decoding: try! JSONEncoder().encode(entry), as: UTF8.self)
        #expect(json.contains(#""overridable":true"#) && json.contains(#""diagnosis":{"screen_shape":"rule(─,full)"}"#))
        s.close()
    }

    @Test func commandsAndSettingsGoThroughTheSession() async {
        let fake = FakeConversation()
        fake.head = ConversationHeaderValue(conversationId: "c", agentKind: "codex", generation: "g1", revision: "1")
        let s = ChatSession(machineId: "m", conversationId: "c", handle: fake)
        let j = await s.commandsJSON()
        #expect(j?.contains("\"/model\"") == true, "the source's list, passed through as JSON")
        let r = await s.setSetting(category: "effort", value: "medium")
        #expect(r.receipt == "delivered" && r.resultJSON?.contains("\"confirmed\":true") == true)
        #expect(fake.settings.first.map { [$0.0, $0.1] } == ["effort", "medium"])
        s.close()
    }

    @Test func aSessionCheckGoesThroughTheSessionWithItsResult() async {
        let fake = FakeConversation()
        fake.head = ConversationHeaderValue(conversationId: "c", agentKind: "codex", generation: "g1", revision: "1")
        fake.verifies = [#"{"outcome":"verified","conversation_id":"conv-r","binding_token":"bind-2"}"#, nil]
        let s = ChatSession(machineId: "m", conversationId: "c", handle: fake)
        let ok = await s.verifySession()
        #expect(ok.receipt == "delivered" && ok.commandId == "c9" && ok.resultJSON?.contains(#""outcome":"verified""#) == true)
        let no = await s.verifySession()
        #expect(no.receipt == "refused" && no.reason == "draft_present" && no.commandId == nil && no.resultJSON == nil)
        s.close()
    }

    @Test func answerReturnsTheReceiptAndARefusedAnswerLeavesTheOutbox() async {
        let fake = FakeConversation()
        fake.head = ConversationHeaderValue(conversationId: "c", agentKind: "codex", generation: "g1", revision: "1")
        let s = ChatSession(machineId: "m", conversationId: "c", handle: fake)
        var outboxes: [[OutboxEntryValue]] = []
        s.sink = { if case .outbox(let o) = $0 { outboxes.append(o) } }
        let ok = await s.answer(requestId: "rq_1", optionId: "o1")
        #expect(ok.receipt == "delivered" && ok.commandId == "c3")
        #expect(fake.answers.first.map { [$0.0, $0.1] } == ["rq_1", "o1"], "the request and option ids as the source gave them")
        fake.answerReceipt = SentValue(commandId: "c4", receipt: "refused", reason: "request_changed")
        let no = await s.answer(requestId: "rq_1", optionId: "o2")
        #expect(no.receipt == "refused" && no.reason == "request_changed")
        #expect(outboxes.last?.contains { $0.commandId == "c4" } == true, "the view saw the refusal")
        #expect(fake.dismissed == ["c4"] && fake.box.isEmpty, "then it leaves: the card shows it, not a Dismiss line")
        s.close()
    }

    /// Questions answered together (`answer_by: questions`, 03.03 §9): the page posts the submit option and
    /// an entry per question; they reach the handle as given, in order. One option's answer carries none.
    @Test func answerCarriesEachQuestionsChoice() async {
        let fake = FakeConversation()
        fake.head = ConversationHeaderValue(conversationId: "c", agentKind: "claude", generation: "g1", revision: "1")
        let s = ChatSession(machineId: "m", conversationId: "c", handle: fake)
        let page: Any = [["question_id": "q0", "option_ids": ["q0o1"]], ["question_id": "q1", "option_ids": ["q1o0"]]]
        let each = QuestionAnswerValue.list(fromPage: page)
        #expect(each == [QuestionAnswerValue(questionId: "q0", optionIds: ["q0o1"]), QuestionAnswerValue(questionId: "q1", optionIds: ["q1o0"])])
        let r = await s.answer(requestId: "rq_3", optionId: "submit", answers: each)
        #expect(r.receipt == "delivered")
        #expect(fake.answers.first.map { [$0.0, $0.1] } == ["rq_3", "submit"])
        #expect(fake.questionAnswers.first == each)
        _ = await s.answer(requestId: "rq_4", optionId: "o1")
        #expect(fake.questionAnswers.last == [], "one option's answer: no entries")
        s.close()
    }

    /// Text typed on a request card (03.03 §9): the page's `text` for an option that takes it and each question's
    /// `text` reach the handle as given; an empty or non-string text is none.
    @Test func answerCarriesTheTextTyped() async {
        let fake = FakeConversation()
        fake.head = ConversationHeaderValue(conversationId: "c", agentKind: "claude", generation: "g1", revision: "1")
        let s = ChatSession(machineId: "m", conversationId: "c", handle: fake)
        let message: [String: Any] = ["type": "answer", "requestId": "rq_5", "optionId": "o_other", "text": "use the staging bucket"]
        _ = await s.answer(requestId: "rq_5", optionId: "o_other", text: QuestionAnswerValue.pageText(message["text"]))
        let page: [[String: Any]] = [
            ["question_id": "q0", "option_ids": ["q0o1"], "text": "and this"],
            ["question_id": "q1", "option_ids": [String](), "text": "typed"],
            ["question_id": "q2", "option_ids": ["q2o0"], "text": ""],
            ["question_id": "q3", "option_ids": ["q3o0"], "text": 7],
        ]
        let each = QuestionAnswerValue.list(fromPage: page)
        #expect(each == [
            QuestionAnswerValue(questionId: "q0", optionIds: ["q0o1"], text: "and this"),
            QuestionAnswerValue(questionId: "q1", optionIds: [], text: "typed"),
            QuestionAnswerValue(questionId: "q2", optionIds: ["q2o0"]),
            QuestionAnswerValue(questionId: "q3", optionIds: ["q3o0"]),
        ])
        _ = await s.answer(requestId: "rq_6", optionId: "submit", answers: each)
        #expect(fake.answerTexts == ["use the staging bucket", nil], "the option's text; none for the questions' submit")
        #expect(fake.questionAnswers.last == each)
        #expect(QuestionAnswerValue.pageText(nil) == nil)
        #expect(QuestionAnswerValue.pageText("") == nil)
        #expect(QuestionAnswerValue.pageText(3) == nil)
        s.close()
    }

    @Test func questionAnswersFromThePageKeepOnlyWellFormedEntries() {
        #expect(QuestionAnswerValue.list(fromPage: nil) == [])
        #expect(QuestionAnswerValue.list(fromPage: "x") == [])
        let page: Any = [["question_id": "q0", "option_ids": ["a", "b"]], ["option_ids": ["c"]], ["question_id": "q2"], ["question_id": "q3", "option_ids": [7]]]
        #expect(QuestionAnswerValue.list(fromPage: page) == [QuestionAnswerValue(questionId: "q0", optionIds: ["a", "b"])])
    }

    @Test func pendingRequestsBecomeNeedsYouWords() async {
        #expect(ChatSession.requestKinds(liveJSON: nil).isEmpty)
        #expect(ChatSession.requestKinds(liveJSON: #"{"requests":[{"id":"a","kind":"question"},{"id":"b","kind":"permission"}]}"#) == ["question", "permission"])
        #expect(RequestNeed.of(kinds: []) == nil)
        #expect(RequestNeed.of(kinds: ["question", "permission"]) == .approval)
        #expect(RequestNeed.of(kinds: ["plan_approval"]) == .answer)
        #expect(RequestNeed.approval.text == "Needs approval" && RequestNeed.answer.caption == "needs an answer")
        var t = TerminalInfo(id: "t", runtimeId: "r", agentKind: "codex", status: "done")
        #expect(StatusMark.aggregate([t])?.text == "Done")
        t.request = .answer
        let m = StatusMark.aggregate([t, TerminalInfo(id: "u", runtimeId: "r", status: "working")])
        #expect(m?.state == .blocked && m?.text == "Needs an answer" && m?.needsAttention == true, "a dialog Herdr reports as done or working still asks")

        // The store follows the session's live state: no state of its own.
        let fake = FakeConversation()
        fake.head = ConversationHeaderValue(conversationId: "c", agentKind: "codex", generation: "g1", revision: "1",
                                            liveJSON: #"{"requests":[{"id":"rq","kind":"permission"}]}"#)
        let store = ChatStore(storage: MemoryStorage())
        let client = FakeClient()
        client.conversation = fake
        store.client = client
        let s = store.session(machineId: "m", conversationId: "c")
        s?.refresh()
        #expect(store.need(machineId: "m", conversationId: "c") == .approval)
        fake.head?.liveJSON = #"{"requests":[]}"#
        s?.refresh()
        #expect(store.need(machineId: "m", conversationId: "c") == nil, "answered anywhere: the words go")
        store.closeAll()
    }

    /// Watching again (`resync`) may change what the watch holds in place (held as unreachable while no hub
    /// reaches the machine, 03.03 §8 "Unreachable"): the session reads it again and the view gets Send off with
    /// that reason. What the handle holds counts as held before the first refresh (a preload handed over).
    @Test func aResyncPushesWhatTheWatchHoldsNow() async {
        let fake = FakeConversation()
        fake.head = ConversationHeaderValue(conversationId: "c", agentKind: "codex", generation: "g1", revision: "1",
                                            capabilitiesJSON: #"{"available":["prompt.submit"]}"#)
        let s = ChatSession(machineId: "m", conversationId: "c", handle: fake)
        #expect(s.holdsConversation)
        var composers: [ComposerState] = []
        var headers: [String] = []
        s.sink = { p in
            if case .composer(let c) = p { composers.append(c) }
            if case .apply(let h, _, _) = p { headers.append(h) }
        }
        #expect(composers.last == ComposerState(mode: "send", canSend: true))
        fake.head?.capabilitiesJSON = #"{"unavailable":{"prompt.submit":"unreachable","agent.interrupt":"unreachable"}}"#
        fake.emit(.resync("no route to the machine"))
        await settle { composers.last?.sendReason == "unreachable" }
        #expect(composers.last == ComposerState(mode: "send", canSend: false, sendReason: "unreachable"), "typing stays, Send is off")
        #expect(headers.last?.contains(#""agent.interrupt":"unreachable""#) == true, "the page gets every reason")
        #expect(!ChatSession(machineId: "m", conversationId: "c2", handle: FakeConversation()).holdsConversation, "nothing read")
        fake.close()
    }

    @Test func draftsPersistPerConversation() {
        let storage = MemoryStorage()
        let a = ChatStore(storage: storage)
        a.setDraft("half a thought", key: "m/c1")
        a.setDraft("another", key: "m/c2")
        let b = ChatStore(storage: storage)
        #expect(b.draft(key: "m/c1") == "half a thought")
        #expect(b.draft(key: "m/c2") == "another", "each conversation keeps its own")
        b.setDraft("", key: "m/c1")
        #expect(ChatStore(storage: storage).draft(key: "m/c1") == "")
        #expect(ChatStore(storage: storage).draft(key: "m/c2") == "another")
    }

    /// Finished sub-agents dismissed from the strip stay dismissed per conversation, after a restart too.
    @Test func dismissedTasksPersistPerConversation() {
        let storage = MemoryStorage()
        let a = ChatStore(storage: storage)
        a.dismissTasks(["t1"], machineId: "m", conversationId: "c1")
        a.dismissTasks(["t1", "t2", ""], machineId: "m", conversationId: "c1")
        #expect(a.dismissedTasks(machineId: "m", conversationId: "c1") == ["t1", "t2"])
        #expect(a.dismissedTasks(machineId: "m", conversationId: "c2").isEmpty)
        let b = ChatStore(storage: storage)
        #expect(b.dismissedTasks(machineId: "m", conversationId: "c1") == ["t1", "t2"])
    }

    /// Only the most recent conversations' dismissals are kept.
    @Test func dismissedTasksAreBounded() {
        let storage = MemoryStorage()
        let a = ChatStore(storage: storage)
        for i in 0...ChatStore.dismissedConversationsKept {
            a.dismissTasks(["t"], machineId: "m", conversationId: "c\(i)")
        }
        let b = ChatStore(storage: storage)
        #expect(b.dismissedTasks(machineId: "m", conversationId: "c0").isEmpty)
        #expect(b.dismissedTasks(machineId: "m", conversationId: "c\(ChatStore.dismissedConversationsKept)") == ["t"])
    }
}

/// Retry on a gap (`agent.reread`): the session passes the source's answer through as JSON for the
/// page (`yahuiChat.gapRetryResult(id, result)`), and nil (the page's `null`) when it could not ask.
@Suite("Gap retry") @MainActor
struct GapRetryTests {
    @Test func rereadAnswersTheSourcesResultOrNil() async {
        let fake = FakeConversation()
        let s = ChatSession(machineId: "m", conversationId: "c", handle: fake)
        let recovered = #"{"outcome":"recovered","generation":"g2"}"#
        fake.rereads["gap1"] = recovered
        #expect(await s.rereadJSON(itemId: "gap1") == recovered)
        #expect(await s.rereadJSON(itemId: "gap2") == nil)
        #expect(fake.rereadAsked == ["gap1", "gap2"])
    }
}
