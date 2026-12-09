#if os(iOS) && DEBUG
import AppState
import Foundation

/// The demo fleet's one conversation (DemoClient: kingfish's agent on build-box), for the chat page and
/// the native message box without a hub (PhoneComposerTests and their screenshots). Made-up content;
/// the protocol's shapes. A prompt is pending for a few seconds, then delivered and in the transcript;
/// one with "unknown" in it gets no result (Result unknown), one with "refuse" is refused (the terminal's
/// input box has text). The model and the effort change by `setting.set`; attachments upload at once.
final class DemoConversation: ConversationHandle, @unchecked Sendable {
    static let id = "demo-conversation"
    static let delivery: Duration = .seconds(4)

    private let lock = NSLock()
    private var continuation: AsyncStream<ConversationSignal>.Continuation?
    private var iterator: AsyncStream<ConversationSignal>.AsyncIterator?
    private var items: [String: String] = [:]
    private var order: [String] = []
    /// Turn ids and positions (each just before its first item).
    private var turns: [(id: String, position: Int)] = []
    private var box: [OutboxEntryValue] = []
    private var revision = 1
    private var seq = 0
    private var model = "opus"
    private var effort = "medium"
    private var working = false

    init() {
        let stream = AsyncStream<ConversationSignal> { c in lock.withLock { continuation = c } }
        iterator = stream.makeAsyncIterator()
        add(id: "u1", kind: "user_message", turn: "T1", text: "Why does the index build take longer on the second run?")
        add(id: "a1", kind: "assistant_message", turn: "T1",
            text: "The second run rebuilds the segments the first one left sealed, so it reads every vector again. "
                + "Keeping the sealed segments, the build only reads the new ones.")
    }

    private func add(id: String, kind: String, turn: String, text: String) {
        let n = order.count + 1
        let phase = kind == "assistant_message" ? ",\"phase\":\"answer\"" : ""
        let body = String(decoding: (try? JSONSerialization.data(withJSONObject: [text])) ?? Data(), as: UTF8.self).dropFirst().dropLast()
        items[id] = "{\"id\":\"\(id)\",\"kind\":\"\(kind)\",\"turn_id\":\"\(turn)\",\"position\":\"\(n * 256)\",\"revision\":\"1\","
            + "\"created_at\":\"2026-12-01T10:0\(min(n, 9)):00Z\"\(phase),\"blocks\":[{\"type\":\"text\",\"body\":{\"text\":\(body)}}]}"
        order.append(id)
        if !turns.contains(where: { $0.id == turn }) { turns.append((turn, n * 256 - 1)) }
    }

    private func emit(_ s: ConversationSignal) { _ = lock.withLock { continuation }?.yield(s) }

    /// One reader (the session's loop), as the library's handle.
    func next() async -> ConversationSignal? { await iterator?.next() }

    func header() -> ConversationHeaderValue? {
        lock.withLock {
            let turnsJSON = "[" + turns.map { t in
                "{\"id\":\"\(t.id)\",\"position\":\"\(t.position)\",\"revision\":\"1\",\"state\":\"ended\",\"outcome\":\"completed\",\"duration_ms\":4000}"
            }.joined(separator: ",") + "]"
            return ConversationHeaderValue(
                conversationId: Self.id, agentKind: "claude", generation: "g1", revision: "\(revision)", title: "Index build",
                activity: working ? "working" : "idle", itemCount: order.count, turnsJSON: turnsJSON,
                infoJSON: "{\"cwd\":\"/Users/example/src/kingfish\",\"settings\":[{\"category\":\"model\",\"value\":\"\(model)\"},{\"category\":\"effort\",\"value\":\"\(effort)\"}],"
                    + "\"context\":{\"used_tokens\":52000,\"window_tokens\":200000}}",
                liveJSON: "{\"activity\":{\"state\":\"\(working ? "working" : "idle")\"},\"requests\":[],\"queue\":[],\"schedules\":[],\"settings\":[],\"tasks\":[]}",
                // Stop only while it works, as a source says it (03.03 §7.3).
                capabilitiesJSON: working
                    ? "{\"available\":[\"prompt.submit\",\"agent.interrupt\",\"setting.set\"],\"unavailable\":{}}"
                    : "{\"available\":[\"prompt.submit\",\"setting.set\"],\"unavailable\":{\"agent.interrupt\":\"not_working\"}}")
        }
    }

    func itemStamps() -> [String: String] { lock.withLock { Dictionary(uniqueKeysWithValues: order.map { ($0, "1") }) } }
    func items(ids: [String]) -> [String] { lock.withLock { ids.compactMap { items[$0] } } }
    func loadEarlier(limit: UInt32?) async throws -> Int { 0 }
    func readContent(id: String, version: String, size: UInt64, offset: UInt64, maxBytes: UInt64) async throws -> ContentChunkValue {
        throw ChatSendError(code: "not_found", message: "")
    }
    func outbox() -> [OutboxEntryValue] { lock.withLock { box } }

    func sendPrompt(_ text: String) async throws -> SentValue { try await sendPrompt(text, attachments: []) }

    func sendPrompt(_ text: String, attachments: [String]) async throws -> SentValue {
        let id: String = lock.withLock { seq += 1; return "c\(seq)" }
        let lower = text.lowercased()
        if lower.contains("refuse") {
            return SentValue(commandId: id, receipt: "refused", reason: "draft_present")
        }
        let receipt = lower.contains("unknown") ? "unknown" : "pending"
        lock.withLock { box.append(OutboxEntryValue(commandId: id, kind: "prompt.submit", text: text, receipt: receipt)) }
        if receipt == "pending" {
            Task { [weak self] in
                try? await Task.sleep(for: Self.delivery)
                self?.deliver(id, text)
            }
        }
        return SentValue(commandId: id, receipt: receipt)
    }

    private func deliver(_ id: String, _ text: String) {
        lock.withLock {
            guard let i = box.firstIndex(where: { $0.commandId == id }) else { return }
            box[i].receipt = "delivered"
            add(id: "u-\(id)", kind: "user_message", turn: "T-\(id)", text: text)
            revision += 1
        }
        emit(.outbox)
        emit(.patched)
    }

    func stop() async throws -> SentValue {
        lock.withLock { working = false; revision += 1 }
        emit(.patched)
        return SentValue(commandId: "stop", receipt: "delivered")
    }
    func steer() async throws -> SentValue { throw ChatSendError(code: "not_supported", message: "") }
    func answer(requestId: String, optionId: String, text: String?, answers: [QuestionAnswerValue]) async throws -> SentValue {
        throw ChatSendError(code: "not_supported", message: "")
    }
    func check(commandId: String) async throws {}
    func resolve(commandId: String) async throws {
        lock.withLock { box.removeAll { $0.commandId == commandId } }
        emit(.outbox)
    }
    func dismiss(commandId: String) {
        lock.withLock { box.removeAll { $0.commandId == commandId } }
        emit(.outbox)
    }
    func close() { lock.withLock { continuation?.finish(); continuation = nil } }

    func commandsJSON() async throws -> String {
        "{\"agent\":\"claude\",\"commands\":["
            + "{\"text\":\"/compact\",\"origin\":\"builtin\",\"description\":\"Compact the conversation\"},"
            + "{\"text\":\"/context\",\"origin\":\"builtin\",\"description\":\"Show the context window\"},"
            + "{\"text\":\"/model\",\"behavior\":\"picker\",\"origin\":\"builtin\",\"description\":\"Choose the model\"}],"
            + "\"settings\":["
            + "{\"category\":\"model\",\"switch\":\"command\",\"terminal_command\":\"/model\",\"options\":["
            + "{\"value\":\"opus\",\"label\":\"Opus 5.5\",\"description\":\"For complex work and everyday tasks\"},"
            + "{\"value\":\"sonnet\",\"label\":\"Sonnet 5.5\",\"description\":\"Most efficient for simpler tasks\"},"
            + "{\"value\":\"haiku\",\"label\":\"Haiku 5.5\"}]},"
            + "{\"category\":\"effort\",\"switch\":\"command\",\"options\":["
            + "{\"value\":\"low\",\"label\":\"Low\"},{\"value\":\"medium\",\"label\":\"Medium\"},{\"value\":\"high\",\"label\":\"High\"}]}],"
            + "\"notes\":[]}"
    }

    func setSetting(category: String, value: String) async throws -> SentValue {
        try? await Task.sleep(for: .milliseconds(600))
        lock.withLock {
            if category == "model" { model = value } else if category == "effort" { effort = value }
            revision += 1
        }
        emit(.patched)
        return SentValue(commandId: "set-\(category)-\(value)", receipt: "delivered", resultJSON: "{\"confirmed\":true,\"observed\":\"\(value)\",\"from\":\"screen\"}")
    }

    func attachmentPolicy() -> AttachmentPolicy? { AttachmentPolicy(maxBytes: 10 * 1024 * 1024, maxCount: 4) }
    func attachBytes(name: String, data: Data) throws -> any AttachmentUpload { DemoUpload(name: name, size: UInt64(data.count)) }
}

/// An upload that is ready at once.
private final class DemoUpload: AttachmentUpload, @unchecked Sendable {
    let name: String
    let size: UInt64
    private var done = false
    init(name: String, size: UInt64) { self.name = name; self.size = size }
    private var ready: AttachmentProgress {
        AttachmentProgress(name: name, size: size, sent: size,
                           state: .ready(AttachmentInfo(id: "att-\(name)", kind: "upload", name: name, size: size, mime: nil, path: "/tmp/\(name)")))
    }
    func progress() -> AttachmentProgress { AttachmentProgress(name: name, size: size, sent: 0, state: .uploading) }
    func next() async -> AttachmentProgress? {
        if done { return nil }
        done = true
        try? await Task.sleep(for: .milliseconds(300))
        return ready
    }
    func cancel() {}
}
#endif
