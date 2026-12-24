import AppState
import Foundation
import YahuiKit
#if os(macOS)
import AppKit
#else
import UIKit
#endif

/// `ConversationHandle` over YahuiKit's `ConversationWatch`.
final class LiveConversation: ConversationHandle, @unchecked Sendable {
    let watch: ConversationWatch

    init(_ watch: ConversationWatch) { self.watch = watch }

    func next() async -> ConversationSignal? {
        guard let e = await watch.next() else { return nil }
        return switch e {
        case .snapshot: .snapshot
        case .patched: .patched
        case .resync(let r): .resync(r)
        case .closed(let r): .closed(r)
        case .lagged: .lagged
        case .outbox: .outbox
        }
    }

    func header() -> ConversationHeaderValue? {
        guard let h = watch.header() else { return nil }
        return ConversationHeaderValue(conversationId: h.conversationId, agentKind: h.agentKind, agentName: h.agentName,
                                       generation: h.generation, revision: h.revision, parentConversationId: h.parentConversationId,
                                       title: h.title, activity: h.activity, hasMore: h.hasMore, indexState: h.indexState,
                                       itemCount: Int(h.itemCount), conversationJSON: h.conversationJson, turnsJSON: h.turnsJson,
                                       infoJSON: h.infoJson, liveJSON: h.liveJson, capabilitiesJSON: h.capabilitiesJson, kept: h.kept)
    }

    func itemStamps() -> [String: ItemStampValue] { Self.stamps(watch.itemStamps()) }

    func itemChanges(since: UInt64?) -> ItemChangesValue {
        let c = watch.itemChanges(since: since)
        return ItemChangesValue(token: c.token, full: c.full, stamps: Self.stamps(c.stamps), removed: c.removed)
    }

    static func stamps(_ list: [ItemStamp]) -> [String: ItemStampValue] {
        var out: [String: ItemStampValue] = [:]
        for s in list { out[s.id] = ItemStampValue(revision: s.revision, head: s.head) }
        return out
    }

    func items(ids: [String]) -> [String] { ids.isEmpty ? [] : watch.items(ids: ids).map(\.json) }

    func loadEarlier(limit: UInt32?) async throws -> Int { Int(try await watch.loadEarlier(limit: limit, trace: TraceScope.id)) }

    func loadItems(ids: [String], runs: [String], head: Bool, since: String?) async throws -> Int {
        do { return Int(try await watch.loadItems(ids: ids, runs: runs, head: head, since: since, trace: TraceScope.id)) } catch let e as FfiError { throw Self.error(e) }
    }

    func readContent(id: String, version: String, size: UInt64, offset: UInt64, maxBytes: UInt64) async throws -> ContentChunkValue {
        do {
            let c = try await watch.readContentRange(contentId: id, version: version, size: size, offset: offset, maxBytes: maxBytes)
            return ContentChunkValue(data: c.data, nextOffset: c.nextOffset, eof: c.eof, size: c.size)
        } catch let e as FfiError {
            throw Self.contentError(e)
        }
    }

    /// A content read's error with its business code (`content_stale`, `not_found`, …), else `unavailable`.
    static func contentError(_ e: FfiError) -> ChatSendError { ChatSendError(code: e.code ?? "unavailable", message: "\(e)") }

    func outbox() -> [OutboxEntryValue] {
        watch.outbox().map { o in
            OutboxEntryValue(commandId: o.commandId, kind: o.kind, text: o.text, receipt: o.receipt, reason: o.reason,
                             message: o.message, resolved: o.resolved, typed: o.typed, queue: o.queue, unseen: o.unseen, unconfirmed: o.unconfirmed,
                             overridable: o.overridable, diagnosis: o.diagnosis.map(Self.diagnosis))
        }
    }

    func sendPrompt(_ text: String) async throws -> SentValue {
        do { return Self.sent(try await watch.sendPrompt(text: text, trace: TraceScope.id)) } catch let e as FfiError { throw Self.error(e) }
    }

    func stop() async throws -> SentValue {
        do { return Self.sent(try await watch.stop(trace: TraceScope.id)) } catch let e as FfiError { throw Self.error(e) }
    }

    func steer() async throws -> SentValue {
        do { return Self.sent(try await watch.steer()) } catch let e as FfiError { throw Self.error(e) }
    }

    func editQueued(text: String) async throws -> (SentValue, [TakenBackValue]) {
        do {
            let r = try await watch.editQueued(text: text)
            return (Self.sent(r.sent), r.taken.map { TakenBackValue(text: $0.text, attachmentIds: $0.attachmentIds, commandId: $0.commandId) })
        } catch let e as FfiError { throw Self.error(e) }
    }

    func answer(requestId: String, optionId: String, text: String?, answers: [QuestionAnswerValue]) async throws -> SentValue {
        let each = answers.map { QuestionAnswerRecord(questionId: $0.questionId, optionIds: $0.optionIds, text: $0.text) }
        do { return Self.sent(try await watch.answer(requestId: requestId, optionId: optionId, text: text, answers: each, trace: TraceScope.id)) } catch let e as FfiError { throw Self.error(e) }
    }

    func commandsJSON() async throws -> String {
        do { return try await watch.commandsJson() } catch let e as FfiError { throw Self.error(e) }
    }

    func rereadJSON(itemId: String) async throws -> String {
        do { return try await watch.rereadJson(itemId: itemId) } catch let e as FfiError { throw Self.error(e) }
    }

    func setSetting(category: String, value: String) async throws -> SentValue {
        do { return Self.sent(try await watch.setSetting(category: category, value: value)) } catch let e as FfiError { throw Self.error(e) }
    }

    func verifySession() async throws -> SentValue {
        do { return Self.sent(try await watch.verifySession()) } catch let e as FfiError { throw Self.error(e) }
    }

    func attachmentPolicy() -> AttachmentPolicy? {
        watch.attachmentPolicy().map { AttachmentPolicy(mimeTypes: $0.mimeTypes, maxBytes: $0.maxBytes, maxCount: Int($0.maxCount)) }
    }

    func attachFile(path: String) throws -> any AttachmentUpload {
        do { return LiveAttachment(try watch.attachFile(path: path, trace: TraceScope.id)) } catch let e as FfiError { throw Self.error(e) }
    }

    func attachBytes(name: String, data: Data) throws -> any AttachmentUpload {
        do { return LiveAttachment(try watch.attachBytes(name: name, data: data, trace: TraceScope.id)) } catch let e as FfiError { throw Self.error(e) }
    }

    func sendPrompt(_ text: String, attachments: [String]) async throws -> SentValue {
        do { return Self.sent(try await watch.sendPromptWithAttachments(text: text, attachmentIds: attachments, trace: TraceScope.id)) } catch let e as FfiError { throw Self.error(e) }
    }

    func sendPrompt(_ text: String, attachments: [String], force: Bool) async throws -> SentValue {
        do {
            return Self.sent(attachments.isEmpty
                ? try await watch.sendPrompt(text: text, force: force, trace: TraceScope.id)
                : try await watch.sendPromptWithAttachments(text: text, attachmentIds: attachments, force: force, trace: TraceScope.id))
        } catch let e as FfiError { throw Self.error(e) }
    }

    func sendAnyway(commandId: String) async throws -> SentValue {
        do { return Self.sent(try await watch.sendAnyway(commandId: commandId)) } catch let e as FfiError { throw Self.error(e) }
    }

    func check(commandId: String) async throws { try await watch.check(commandId: commandId) }
    func resolve(commandId: String) async throws { try await watch.resolve(commandId: commandId, trace: TraceScope.id) }
    func dismiss(commandId: String) { watch.dismiss(commandId: commandId) }

    func retry(commandId: String) async throws -> SentValue {
        do { return Self.sent(try await watch.retry(commandId: commandId)) } catch let e as FfiError { throw Self.error(e) }
    }
    func close() { watch.close() }

    static func sent(_ s: SentRecord) -> SentValue {
        SentValue(commandId: s.commandId, receipt: s.receipt, reason: s.reason, message: s.message, resultJSON: s.resultJson,
                  overridable: s.overridable, diagnosis: s.diagnosis.map(diagnosis))
    }

    static func diagnosis(_ d: ScreenDiagnosisRecord) -> ScreenDiagnosisValue {
        ScreenDiagnosisValue(screenShape: d.screenShape, agentVersion: d.agentVersion)
    }

    static func error(_ e: FfiError) -> ChatSendError {
        switch e {
        case let .Refused(code, message, _): ChatSendError(code: code, message: message)
        case .NoRoute: ChatSendError(code: "offline", message: "no hub reaches the machine")
        case .NotFound(let m): ChatSendError(code: "not_ready", message: m)
        default: ChatSendError(code: "not_sent", message: "\(e)")
        }
    }
}

extension LiveClient {
    /// The surface view (03.03 §8.1): what is drawn without opening anything; a fold's members and a row's
    /// whole item are read when opened (`loadItems`). Five screens of view entries first (`ConversationPaging`).
    public func watchConversation(machineId: String, conversationId: String) throws -> any ConversationHandle {
        let limit = ConversationPaging.first(visibleHeight: Self.visibleHeight())
        return LiveConversation(try client.watchConversation(machineId: machineId, conversationId: conversationId, limit: limit,
                                                             view: .surface, trace: TraceScope.id))
    }

    /// What is drawn as chat (03.03 §8.2): the order in which each machine's watches ask again after a reconnect.
    public func setVisibleConversations(focused: PreloadTarget?, visible: [PreloadTarget]) {
        func ref(_ t: PreloadTarget) -> ConversationRef { ConversationRef(machineId: t.machineId, conversationId: t.conversationId) }
        client.setVisibleConversations(focused: focused.map(ref), visible: visible.map(ref))
    }

    public func setReadingPlace(_ place: String, machineId: String, conversationId: String, anchor: String?) {
        client.setReadingPlace(machineId: machineId, conversationId: conversationId, place: place, anchorItemId: anchor)
    }

    public func readingPlace(machineId: String, conversationId: String) -> String? {
        client.readingPlace(machineId: machineId, conversationId: conversationId)
    }

    /// The tallest a chat pane can be before its page is laid out: the screen's height (0: not known, off the main thread).
    static func visibleHeight() -> Double {
        guard Thread.isMainThread else { return 0 }
        return MainActor.assumeIsolated {
            #if os(macOS)
            Double(NSScreen.main?.visibleFrame.height ?? 0)
            #else
            Double(UIApplication.shared.connectedScenes.compactMap { ($0 as? UIWindowScene)?.screen.bounds.height }.max() ?? 0)
            #endif
        }
    }
}

/// `AttachmentUpload` over YahuiKit's `AttachmentHandle`.
final class LiveAttachment: AttachmentUpload, @unchecked Sendable {
    let handle: AttachmentHandle
    init(_ h: AttachmentHandle) { handle = h }

    static func progress(_ p: AttachmentProgressRecord) -> AttachmentProgress {
        let state: AttachmentState
        switch p.state {
        case .preparing: state = .preparing
        case .uploading: state = .uploading
        case .cancelled: state = .cancelled
        case .failed(let code, let message): state = .failed(code: code, message: message)
        case .ready(let a): state = .ready(AttachmentInfo(id: a.attachmentId, kind: a.kind, name: a.name, size: a.size, mime: a.mime, path: a.path))
        }
        return AttachmentProgress(name: p.name, size: p.size, sent: p.sent, state: state)
    }

    func progress() -> AttachmentProgress { Self.progress(handle.progress()) }
    func next() async -> AttachmentProgress? { await handle.next().map(Self.progress) }
    func cancel() { handle.cancel() }
}
