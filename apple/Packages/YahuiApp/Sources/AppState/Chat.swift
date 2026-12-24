import Foundation
import Observation

// The chat pane's state (03.03):
// which terminal has a conversation, which mode a pane shows, one
// watched conversation per chat pane, the composer's availability from the
// conversation's capabilities, and drafts. The items stay in the client
// library; a session only keeps their ids and revisions to tell the view
// what changed. The view (a web view) renders; nothing here depends on it.

// MARK: - Seam

/// `Terminal.chat_binding`: the conversation a terminal's agent process is bound to.
public enum ChatBindingInfo: Equatable, Hashable, Sendable {
    case bound(conversationId: String, token: String, agentKind: String, agentName: String?)
    /// `reason` (03.03 §2.1) and what the user can do about it.
    case unavailable(reason: String, remedies: [ChatRemedy] = [])

    public var conversationId: String? {
        if case .bound(let c, _, _, _) = self { return c }
        return nil
    }
}

/// `BindingRemedy`: what would let the source prove the agent's session
/// (`first_prompt`, `install_integration` with Herdr's command, …). The
/// command is the user's to run; the app only offers to copy it.
public struct ChatRemedy: Equatable, Hashable, Sendable {
    public var kind: String
    public var command: String?
    public init(kind: String, command: String? = nil) { self.kind = kind; self.command = command }
}

/// Why an agent pane has no chat, in words (the disabled chat toggle's
/// help and the pane menu): the reason's group, the agent, and the remedy.
public enum ChatUnavailableText {
    static func verificationFailure(_ result: String?) -> String {
        guard let data = result?.data(using: .utf8),
              let json = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              let reason = json["reason"] as? String,
              ["panel_not_seen", "session_unreadable", "no_match"].contains(reason)
        else { return L10n.t("chat.check.failed") }
        return L10n.t("chat.check." + reason)
    }

    /// What a click on the chat toggle does where it runs the session check
    /// (`verify_session` among the remedies; nil without it). The hint covers
    /// the first prompt too (a new session needs it before the check); the
    /// other remedies follow.
    public static func checkHint(remedies: [ChatRemedy], agent: String?) -> String? {
        guard remedies.contains(where: { $0.kind == "verify_session" }) else { return nil }
        let name = agent ?? L10n.t("chat.unbound.theAgent")
        let rest = remedies.filter { $0.kind != "verify_session" && $0.kind != "first_prompt" }.map { fix($0, name) }
        return ([L10n.t("chat.check.hint")] + rest).joined(separator: " ")
    }

    /// nil: no agent in the terminal (the toggle stays hidden). The session
    /// check is not among the fixes: this is the text of a toggle that
    /// cannot run it.
    public static func text(reason: String, remedies: [ChatRemedy], agent: String?) -> String? {
        let name = agent ?? L10n.t("chat.unbound.theAgent")
        let remedies = remedies.filter { $0.kind != "verify_session" }
        let why: String
        switch reason {
        case "no_agent", "resolving": return nil
        case "agent_unsupported", "no_adapter": why = L10n.t("chat.unbound.unsupported", name)
        case "awaiting_first_prompt", "session_not_started": why = L10n.t("chat.unbound.awaiting", name)
        case "identity_ambiguous": why = L10n.t("chat.unbound.ambiguous", name)
        default: why = L10n.t("chat.unbound.unproven", name)
        }
        return ([why] + remedies.map { fix($0, name) }).joined(separator: " ")
    }

    private static func fix(_ r: ChatRemedy, _ name: String) -> String {
        switch r.kind {
        case "first_prompt": return L10n.t("chat.unbound.fix.firstPrompt")
        case "install_integration": return L10n.t("chat.unbound.fix.integration", r.command ?? "", name)
        case "restart_agent": return L10n.t("chat.unbound.fix.restart", name)
        default: return r.command ?? r.kind
        }
    }
}

public enum ConversationSignal: Equatable, Sendable {
    case snapshot, patched, lagged, outbox
    case resync(String)
    case closed(String)
}

/// Everything of a conversation but its items (`ConversationHeader`).
/// A message's time as drawn with it: the item's `created_at` (RFC 3339) in the user's locale, the time
/// alone today, else the date and the time.
public enum MessageTimeText {
    /// nil: no timestamp, or one that does not parse.
    public static func label(_ createdAt: String?, now: Date = Date(), locale: Locale = .current,
                                 timeZone: TimeZone = .current) -> String? {
        guard let s = createdAt, let d = parse(s) else { return nil }
        var cal = Calendar(identifier: .gregorian)
        cal.timeZone = timeZone
        let f = DateFormatter()
        f.locale = locale
        f.timeZone = timeZone
        f.timeStyle = .short
        f.dateStyle = cal.isDate(d, inSameDayAs: now) ? .none : .medium
        return f.string(from: d)
    }

    static func parse(_ s: String) -> Date? {
        let f = ISO8601DateFormatter()
        f.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        if let d = f.date(from: s) { return d }
        f.formatOptions = [.withInternetDateTime]
        return f.date(from: s)
    }
}

public struct ConversationHeaderValue: Equatable, Sendable {
    public var conversationId: String
    public var agentKind: String
    public var agentName: String?
    public var generation: String
    public var revision: String
    public var parentConversationId: String?
    public var title: String?
    public var activity: String?
    public var hasMore: Bool
    public var indexState: String
    public var itemCount: Int
    public var conversationJSON: String
    public var turnsJSON: String
    public var infoJSON: String
    public var liveJSON: String?
    public var capabilitiesJSON: String
    /// The state this device kept from an earlier run (01.01 §6.5), held as unreachable until this run's first
    /// snapshot replaces it: drawn as last seen, nothing acts on it.
    public var kept: Bool

    public init(conversationId: String, agentKind: String, agentName: String? = nil, generation: String, revision: String,
                parentConversationId: String? = nil, title: String? = nil, activity: String? = nil, hasMore: Bool = false,
                indexState: String = "ready", itemCount: Int = 0, conversationJSON: String = "{}", turnsJSON: String = "[]",
                infoJSON: String = "{}", liveJSON: String? = nil, capabilitiesJSON: String = "{}", kept: Bool = false) {
        self.conversationId = conversationId; self.agentKind = agentKind; self.agentName = agentName; self.generation = generation
        self.revision = revision; self.parentConversationId = parentConversationId; self.title = title; self.activity = activity
        self.hasMore = hasMore; self.indexState = indexState; self.itemCount = itemCount; self.conversationJSON = conversationJSON
        self.turnsJSON = turnsJSON; self.infoJSON = infoJSON; self.liveJSON = liveJSON; self.capabilitiesJSON = capabilitiesJSON
        self.kept = kept
    }
}

/// What the session compares to know whether the view holds an item as it is now (`ItemStamp`): equal stamps,
/// the same item.
public struct ItemStampValue: Equatable, Sendable {
    public var revision: String
    /// Held as its head (its bodies left out, 03.03 §8.1). The whole item read later replaces its head at the
    /// same revision (§8.3), so the revision alone does not tell the two apart.
    public var head: Bool
    public init(revision: String, head: Bool = false) { self.revision = revision; self.head = head }
}

/// The items changed since a reader's token (`ConversationHandle.itemChanges`).
public struct ItemChangesValue: Equatable, Sendable {
    /// Pass it as `since` next time (nil: the handle keeps no log; every call is full).
    public var token: UInt64?
    /// `stamps` holds every item; items held and not among them are gone.
    public var full: Bool
    /// Id → stamp of the items changed (all of them when `full`).
    public var stamps: [String: ItemStampValue]
    /// Changed items that are gone (not `full`).
    public var removed: [String]
    public init(token: UInt64?, full: Bool, stamps: [String: ItemStampValue], removed: [String] = []) {
        self.token = token; self.full = full; self.stamps = stamps; self.removed = removed
    }
}

public struct ContentChunkValue: Equatable, Sendable {
    public var data: Data
    public var nextOffset: UInt64
    public var eof: Bool
    public var size: UInt64
    public init(data: Data, nextOffset: UInt64, eof: Bool, size: UInt64) {
        self.data = data; self.nextOffset = nextOffset; self.eof = eof; self.size = size
    }
}

/// One outbox entry: something this client sent that the agent's state does not show yet (03.03 §9).
public struct OutboxEntryValue: Equatable, Sendable, Codable {
    public var commandId: String
    /// `prompt.submit`, `agent.interrupt` or `request.answer`.
    public var kind: String
    public var text: String?
    /// `pending`, `delivered`, `refused`, `unknown`.
    public var receipt: String
    public var reason: String?
    public var message: String?
    public var resolved: Bool
    /// `unknown` whose text was typed into the agent's input box and not submitted: it waits there (03.03 §7.3).
    public var typed: Bool
    /// A delivered prompt the agent holds now: `queued` (until its turn ends) or `steer` (at its turn's next opening).
    public var queue: String?
    /// A delivered prompt the agent neither holds nor shows after it worked and waits again (dismissable).
    public var unseen: Bool
    /// The client stopped following the send without a final record (`source_lost`, `limit_passed`, …):
    /// "Couldn't confirm delivery", with Retry and Dismiss (03.03 §9). Nil otherwise.
    public var unconfirmed: String?
    /// A refused message that may be sent anyway (`error.details.overridable`, 03.03 §9 "Send anyway").
    public var overridable: Bool
    /// A refusal for a screen not recognised: its shape and the agent's version (the refusal's Details).
    public var diagnosis: ScreenDiagnosisValue?
    public init(commandId: String, kind: String, text: String? = nil, receipt: String, reason: String? = nil, message: String? = nil, resolved: Bool = false,
                typed: Bool = false, queue: String? = nil, unseen: Bool = false, unconfirmed: String? = nil,
                overridable: Bool = false, diagnosis: ScreenDiagnosisValue? = nil) {
        self.commandId = commandId; self.kind = kind; self.text = text; self.receipt = receipt; self.reason = reason
        self.message = message; self.resolved = resolved; self.typed = typed; self.queue = queue; self.unseen = unseen; self.unconfirmed = unconfirmed
        self.overridable = overridable; self.diagnosis = diagnosis
    }
}

/// What a screen the agent's reader did not recognise looked like, without its text, and the agent's version
/// (`ScreenDiagnosis`, 03.03 §9 "Send anyway"). Encoded for the chat page in the protocol's shape.
public struct ScreenDiagnosisValue: Equatable, Sendable, Codable {
    public var screenShape: String
    public var agentVersion: String?
    public init(screenShape: String, agentVersion: String? = nil) { self.screenShape = screenShape; self.agentVersion = agentVersion }

    enum CodingKeys: String, CodingKey {
        case screenShape = "screen_shape"
        case agentVersion = "agent_version"
    }

    /// For the page's JSON (`[String: Any]` fields): the protocol's shape.
    public var page: [String: Any] {
        var d: [String: Any] = ["screen_shape": screenShape]
        if let agentVersion { d["agent_version"] = agentVersion }
        return d
    }
}

/// A submission's receipt when the submission returned.
public struct SentValue: Equatable, Sendable {
    public var commandId: String
    public var receipt: String
    public var reason: String?
    public var message: String?
    /// The command's result (JSON) when the record was final: `SettingResult` for a setting change.
    public var resultJSON: String?
    /// Refused, and it may be sent anyway (`error.details.overridable`).
    public var overridable: Bool
    /// Refused for a screen not recognised: its shape and the agent's version.
    public var diagnosis: ScreenDiagnosisValue?
    public init(commandId: String, receipt: String, reason: String? = nil, message: String? = nil, resultJSON: String? = nil,
                overridable: Bool = false, diagnosis: ScreenDiagnosisValue? = nil) {
        self.commandId = commandId; self.receipt = receipt; self.reason = reason; self.message = message; self.resultJSON = resultJSON
        self.overridable = overridable; self.diagnosis = diagnosis
    }
}

/// Why a send failed before it had a receipt (the conversation not loaded,
/// no bound process, a refusal of the submission itself).
/// A message `agent.edit_queued` took back, for the composer: this client's prompt (its attachments as sent) or one typed in the terminal.
public struct TakenBackValue: Equatable, Sendable {
    public var text: String
    /// Attachment ids (`AttachmentInfo.id`) of the prompt as sent, in order.
    public var attachmentIds: [String]
    /// The outbox entry it was (gone now), if it was this client's prompt.
    public var commandId: String?
    public init(text: String, attachmentIds: [String] = [], commandId: String? = nil) {
        self.text = text; self.attachmentIds = attachmentIds; self.commandId = commandId
    }
}

/// One question's answer when a request takes every question together (`answer_by: questions`, 03.03 §9):
/// the question's id, the ids of the options chosen and the text typed (where the question `allows_text`).
public struct QuestionAnswerValue: Equatable, Sendable {
    public var questionId: String
    public var optionIds: [String]
    public var text: String?
    public init(questionId: String, optionIds: [String], text: String? = nil) {
        self.questionId = questionId; self.optionIds = optionIds; self.text = text
    }

    /// The page's `answers` (`[{question_id, option_ids, text?}]`), in order; an entry without both ids is left
    /// out (the source refuses an answer whose entries do not fit the request: `option_gone`). `text`: only a
    /// non-empty string.
    public static func list(fromPage value: Any?) -> [QuestionAnswerValue] {
        guard let entries = value as? [[String: Any]] else { return [] }
        return entries.compactMap { e in
            guard let q = e["question_id"] as? String, let o = e["option_ids"] as? [String] else { return nil }
            return QuestionAnswerValue(questionId: q, optionIds: o, text: pageText(e["text"]))
        }
    }

    /// A text field from the page: a non-empty string, else nil.
    public static func pageText(_ value: Any?) -> String? {
        guard let t = value as? String, !t.isEmpty else { return nil }
        return t
    }
}

public struct ChatSendError: Error, Equatable, Sendable {
    public var code: String
    public var message: String
    public init(code: String, message: String) { self.code = code; self.message = message }

    /// A content read whose bytes are not there any more (`content_stale`: the version is no longer
    /// current; `not_found`: none): no retry brings them back, so an image shows as gone.
    public var contentGone: Bool { code == "content_stale" || code == "not_found" }
}

/// One watched conversation (the seam over YahuiKit's `ConversationWatch`).
public protocol ConversationHandle: AnyObject, Sendable {
    /// The next change; nil once closed.
    func next() async -> ConversationSignal?
    func header() -> ConversationHeaderValue?
    /// Every item's id → stamp.
    func itemStamps() -> [String: ItemStampValue]
    /// The items changed since `since` (a token of an earlier call; nil: every item).
    func itemChanges(since: UInt64?) -> ItemChangesValue
    /// The items with these ids as JSON (the protocol's own shape).
    func items(ids: [String]) -> [String]
    func loadEarlier(limit: UInt32?) async throws -> Int
    /// `agent.items` (03.03 §8.1): `ids` (those items) or `runs` (the members of these `work` items), exactly
    /// one; `head`: heads instead of whole items; `since`: only revisions above it. Every page is read and
    /// merged into the held conversation; the items changed come through `itemChanges` as any change.
    /// Returns how many items were read.
    func loadItems(ids: [String], runs: [String], head: Bool, since: String?) async throws -> Int
    func readContent(id: String, version: String, size: UInt64, offset: UInt64, maxBytes: UInt64) async throws -> ContentChunkValue
    func outbox() -> [OutboxEntryValue]
    func sendPrompt(_ text: String) async throws -> SentValue
    func stop() async throws -> SentValue
    /// `agent.steer`: the agent's own gesture that sends the messages it holds at its turn's next opening.
    func steer() async throws -> SentValue
    /// `agent.edit_queued`: the agent's own take-back gesture, then its input box emptied; what came back, in the agent's order.
    func editQueued(text: String) async throws -> (SentValue, [TakenBackValue])
    /// `request.answer`: one of a pending request's options (03.03 §9); `text`: what was typed for an option that
    /// `takes_text`; `answers`: empty, or for a request that takes every question together, one entry per
    /// question (`optionId` its submit option).
    func answer(requestId: String, optionId: String, text: String?, answers: [QuestionAnswerValue]) async throws -> SentValue
    func check(commandId: String) async throws
    func resolve(commandId: String) async throws
    func dismiss(commandId: String)
    /// "Retry" on an entry whose delivery could not be confirmed: the same intent as a new command, in its place.
    func retry(commandId: String) async throws -> SentValue
    func close()
    /// `agent.commands` as JSON: the agent's slash commands and its model / effort choices.
    func commandsJSON() async throws -> String
    /// `agent.reread` as JSON (`AgentRereadResult`): Retry on the gap item `itemId`.
    func rereadJSON(itemId: String) async throws -> String
    /// `setting.set`: the conversation's model or effort, by the agent's own session-scoped command.
    func setSetting(category: String, value: String) async throws -> SentValue
    /// `agent.verify_session`: the agent's own command that names its session, and the terminal bound to that
    /// session when it is exactly one its process holds; the result (`VerifySessionResult`) in `resultJSON`.
    func verifySession() async throws -> SentValue
    /// Attachments (docs/01-overview/01.07): nil hides "+".
    func attachmentPolicy() -> AttachmentPolicy?
    func attachFile(path: String) throws -> any AttachmentUpload
    func attachBytes(name: String, data: Data) throws -> any AttachmentUpload
    func sendPrompt(_ text: String, attachments: [String]) async throws -> SentValue
    /// "Send anyway" (03.03 §9): a prompt with `force`, the source skipping its screen and state gates.
    func sendPrompt(_ text: String, attachments: [String], force: Bool) async throws -> SentValue
    /// "Send anyway" on a refused entry whose refusal may be overridden: its text and attachments again as a
    /// new command with `force`, in its place.
    func sendAnyway(commandId: String) async throws -> SentValue
}

extension ConversationHandle {
    public func itemChanges(since: UInt64?) -> ItemChangesValue {
        ItemChangesValue(token: nil, full: true, stamps: itemStamps())
    }

    public func loadItems(ids: [String], runs: [String], head: Bool, since: String?) async throws -> Int {
        throw ChatSendError(code: "not_supported", message: "this conversation cannot read items on demand")
    }

    public func retry(commandId: String) async throws -> SentValue {
        throw ChatSendError(code: "not_supported", message: "this conversation cannot retry a send")
    }

    public func sendPrompt(_ text: String, attachments: [String], force: Bool) async throws -> SentValue {
        guard force else { return attachments.isEmpty ? try await sendPrompt(text) : try await sendPrompt(text, attachments: attachments) }
        throw ChatSendError(code: "not_supported", message: "this conversation cannot send anyway")
    }

    public func sendAnyway(commandId: String) async throws -> SentValue {
        throw ChatSendError(code: "not_supported", message: "this conversation cannot send anyway")
    }

    public func editQueued(text: String) async throws -> (SentValue, [TakenBackValue]) {
        throw ChatSendError(code: "not_supported", message: "this agent has no gesture to take a held message back")
    }

    public func commandsJSON() async throws -> String {
        throw ChatSendError(code: "not_supported", message: "this conversation lists no commands")
    }
    public func rereadJSON(itemId: String) async throws -> String {
        throw ChatSendError(code: "not_supported", message: "this conversation cannot read its record again")
    }
    public func setSetting(category: String, value: String) async throws -> SentValue {
        throw ChatSendError(code: "not_supported", message: "this conversation's settings are changed in the terminal")
    }
    public func verifySession() async throws -> SentValue {
        throw ChatSendError(code: "not_supported", message: "this conversation cannot check its session")
    }
}

extension ClientAPI {
    public func watchConversation(machineId: String, conversationId: String) throws -> any ConversationHandle {
        throw ChatSendError(code: "not_supported", message: "this client cannot watch conversations")
    }
    public func readingPlace(machineId: String, conversationId: String) -> String? { nil }
    public func setReadingPlace(_ place: String, machineId: String, conversationId: String, anchor: String?) {}
}

// MARK: - Pane mode

/// What a plate shows (Pane plates: the chat/terminal mode toggle).
public enum PaneMode: String, Equatable, Sendable, Codable { case chat, terminal }

/// Which GUI renderer draws a chat pane while in `.chat` mode.
public enum ChatRenderer: String, Equatable, Sendable, Codable, CaseIterable {
    case web
    case zerokit
    case split
}

/// A pane's chat binding and its default mode: a terminal bound to a
/// conversation opens in chat, and so does one an agent is being started in
/// (`launch`: the chat page draws the launch); anything else is a terminal, so
/// a launch that ends without a session (declined) leaves the terminal shown.
/// Derived from the binding and the launch (the source binds only agents it
/// can read), never from names.
public enum PaneModePolicy {
    public static func defaultMode(_ binding: ChatBindingInfo?, launching: Bool = false) -> PaneMode {
        launching || binding?.conversationId != nil ? .chat : .terminal
    }
}

// MARK: - Composer availability

/// What the composer can do now, from the conversation's capabilities. Nothing about Stop: the page offers it
/// by the conversation's capabilities (03.03 §7.3).
public struct ComposerState: Equatable, Sendable, Codable {
    /// `send` (a composer), `readonly` (the reason in place of the text), `disabled` (drawn, not usable).
    public var mode: String
    public var reason: String
    public var canSend: Bool
    public var sendReason: String?

    public init(mode: String, reason: String = "", canSend: Bool = false, sendReason: String? = nil) {
        self.mode = mode; self.reason = reason; self.canSend = canSend; self.sendReason = sendReason
    }

    /// From `capabilities` (`available[]`, `unavailable{intent: reason}`) and the device.
    public static func from(capabilitiesJSON: String, viewOnly: Bool, child: Bool, agentName: String) -> ComposerState {
        if viewOnly { return ComposerState(mode: "readonly", reason: "View only on this device") }
        if child { return ComposerState(mode: "readonly", reason: "Subagents are read-only") }
        let obj = (try? JSONSerialization.jsonObject(with: Data(capabilitiesJSON.utf8))) as? [String: Any] ?? [:]
        let available = Set(obj["available"] as? [String] ?? [])
        let unavailable = obj["unavailable"] as? [String: String] ?? [:]
        let send = available.contains("prompt.submit")
        let sendWhy = unavailable["prompt.submit"]
        if sendWhy == "view_only" { return ComposerState(mode: "readonly", reason: "View only on this device") }
        if sendWhy == "read_only_child" { return ComposerState(mode: "readonly", reason: "Subagents are read-only") }
        if !send && sendWhy == nil {
            // Not listed: this agent cannot take messages from Yahui.
            return ComposerState(mode: "readonly", reason: "\(agentName) can't take messages from Yahui · use the terminal")
        }
        return ComposerState(mode: "send", canSend: send, sendReason: sendWhy)
    }
}

/// A prompt's receipt as the chat page reads it: delivered, refused (the word, whether it may be sent anyway,
/// what an unrecognised screen looked like), unknown or pending, and its command (nil: refused before there
/// was one).
public struct SendReceipt: Equatable, Sendable {
    public var receipt: String
    public var reason: String?
    public var message: String?
    public var commandId: String?
    public var overridable: Bool
    public var diagnosis: ScreenDiagnosisValue?

    public init(receipt: String, reason: String? = nil, message: String? = nil, commandId: String? = nil,
                overridable: Bool = false, diagnosis: ScreenDiagnosisValue? = nil) {
        self.receipt = receipt; self.reason = reason; self.message = message; self.commandId = commandId
        self.overridable = overridable; self.diagnosis = diagnosis
    }

    init(_ r: SentValue) {
        self.init(receipt: r.receipt, reason: r.reason, message: r.message, commandId: r.commandId,
                  overridable: r.receipt == "refused" && r.overridable, diagnosis: r.receipt == "refused" ? r.diagnosis : nil)
    }

    /// The page's `sendResult` fields (absent: left out).
    public var page: [String: Any] {
        var f: [String: Any] = ["receipt": receipt]
        if let reason { f["reason"] = reason }
        if let message { f["message"] = message }
        if let commandId { f["commandId"] = commandId }
        if overridable { f["overridable"] = true }
        if let diagnosis { f["diagnosis"] = diagnosis.page }
        return f
    }
}

// MARK: - A watched conversation

/// How much of a conversation is read at a time (03.03 §8.1: what is drawn travels first, a fold's contents
/// only when it opens). Readers scroll up a lot, so the first watch reads at least five screens of view
/// entries (items and runs of work), from the visible height and an entry's typical height; earlier pages
/// are read before the reader reaches the top (the page asks once fewer than two screens are loaded above).
public enum ConversationPaging {
    /// A surface-view entry's typical height on the page, in points (a prompt, a fold's line, an answer's first lines).
    static let entryHeight = 72.0
    static let screens = 5.0
    /// Never fewer (a small or unknown view), never more than a watch may ask (200).
    static let floor: UInt32 = 60, ceiling: UInt32 = 200
    public static let earlier: UInt32 = 60

    /// The first watch's `limit` for a view `visibleHeight` points tall (0: unknown).
    public static func first(visibleHeight: Double) -> UInt32 {
        guard visibleHeight.isFinite, visibleHeight > 0 else { return floor }
        let n = (screens * visibleHeight / entryHeight).rounded(.up)
        return n >= Double(ceiling) ? ceiling : max(floor, UInt32(n))
    }
}

/// What the view applies, in order.
public enum ChatPush: Equatable, Sendable {
    /// A new conversation or generation: drop everything.
    case reset
    /// Header fields (JSON object) and items (JSON) that changed; removed ids.
    case apply(headerJSON: String, upserts: [String], removed: [String])
    case loading(Bool, error: String?)
    case outbox([OutboxEntryValue])
    case composer(ComposerState)
    case closed(String)
}

/// One watched conversation for one chat view: pulls the watch's changes,
/// keeps the ids and revisions the view holds, and pushes only what changed.
@MainActor public final class ChatSession {
    public let machineId: String
    public let conversationId: String
    public private(set) var header: ConversationHeaderValue?
    public private(set) var closedReason: String?
    public private(set) var loadingEarlier = false
    /// Refreshes applied, and items pushed in total (diagnostics).
    public private(set) var refreshes = 0
    #if DEBUG
    /// The walkthrough's constructed live state and capabilities (JSON;
    /// control op `chat_overlay`), laid over the source's in every header
    /// this session pushes, as the source's own would be: a refresh (the
    /// source's next patch) keeps them. nil: the source's own.
    public var overlay: (live: String, capabilities: String)? {
        didSet { replay() }
    }
    #endif
    public private(set) var pushedItems = 0
    public private(set) var lastRefreshMs: Double = 0
    public var viewOnly = false { didSet { if viewOnly != oldValue { pushComposer() } } }
    /// Receives what to apply. Set by the view; the session replays everything when it changes.
    public var sink: ((ChatPush) -> Void)? { didSet { replay() } }
    private var observers: [UUID: (ChatPush) -> Void] = [:]

    private func emit(_ push: ChatPush) {
        sink?(push)
        for observer in observers.values { observer(push) }
    }

    /// Registers an additional chat view observer (e.g. an experimental renderer beside the web view)
    /// and immediately replays the current held snapshot to it without disturbing `sink`.
    @discardableResult
    public func addObserver(_ handler: @escaping (ChatPush) -> Void) -> UUID {
        let id = UUID()
        observers[id] = handler
        replay(to: handler)
        return id
    }

    public func removeObserver(_ id: UUID) {
        observers.removeValue(forKey: id)
    }

    private func replay(to handler: (ChatPush) -> Void) {
        handler(.reset)
        if let h = header ?? handle.header() {
            var head = Self.headerJSON(h, turns: true)
            #if DEBUG
            if let o = overlay { head = Self.headerJSON(h, live: o.live, capabilities: o.capabilities, turns: true) }
            #endif
            let allIds: [String]
            if generation == nil {
                // Before the first refresh (what the handle held from the start: a preload's state, or the one this
                // device kept) the views hold what is replayed here: the first refresh pushes only what changed since,
                // in place, and starts the views over only for another generation.
                let changes = handle.itemChanges(since: nil)
                generation = h.generation
                header = h
                known = changes.stamps
                changesToken = changes.token
                sentTurns = h.turnsJSON
                allIds = Array(changes.stamps.keys)
            } else {
                allIds = Array(handle.itemStamps().keys)
            }
            let items = handle.items(ids: allIds)
            for j in items { if let a = Self.attachedPaths(itemJSON: j) { attached[a.id] = a.paths } }
            if items.count <= 1000 {
                handler(.apply(headerJSON: head, upserts: items, removed: []))
            } else {
                var i = 0
                while i < items.count {
                    let part = Array(items[i..<min(items.count, i + 1000)])
                    handler(.apply(headerJSON: i == 0 ? head : "{}", upserts: part, removed: []))
                    i += 1000
                }
            }
            let c = ComposerState.from(capabilitiesJSON: h.capabilitiesJSON, viewOnly: viewOnly, child: h.parentConversationId != nil,
                                       agentName: h.agentName.map(Self.displayName) ?? Self.displayName(h.agentKind))
            handler(.composer(c))
        }
        handler(.outbox(visibleOutbox()))
        if loadingEarlier { handler(.loading(true, error: nil)) }
        if let closedReason { handler(.closed(closedReason)) }
    }
    /// The kinds of the requests pending now (`live.requests[].kind`), in order.
    public private(set) var requestKinds: [String] = []
    /// Told when `requestKinds` changes (the store derives the "needs you" words from it).
    var onRequests: (([String]) -> Void)?
    /// The conversation's live activity says it works: the Agents row says "working" while the backend's
    /// status may still read idle.
    public private(set) var liveWorking = false
    var onWorking: ((Bool) -> Void)?
    /// Told after each header read (`capabilities` JSON): an Unblock waits for the write gate to free.
    var onHeader: ((String) -> Void)?

    private let handle: any ConversationHandle
    /// The stamp of each item as last pushed to the view.
    private var known: [String: ItemStampValue] = [:]
    /// Where the handle's item log stood at the last refresh (nil: ask for every item).
    private var changesToken: UInt64?
    /// The turns (JSON) the view holds: the header leaves them out while they are the same.
    private var sentTurns: String?
    private var generation: String?
    private var pump: Task<Void, Never>?
    private var pendingRefresh = false
    private var lastComposer: ComposerState?
    /// The files the loaded items attach (image and file blocks' `path`), by item id.
    private var attached: [String: [String]] = [:]
    /// `sendCommand`'s entries by command id, and its sends whose id is not known yet.
    private var quiet: Set<String> = []
    private var quietSends: [QuietSend] = []
    private final class QuietSend {
        let text: String
        /// The outbox's entries before the send: a new entry with its text is its own.
        let before: Set<String>
        init(text: String, before: Set<String>) { self.text = text; self.before = before }
    }

    public init(machineId: String, conversationId: String, handle: any ConversationHandle) {
        self.machineId = machineId; self.conversationId = conversationId; self.handle = handle
        // What the handle already holds (a preload's state, handed over): `holdsConversation` before the first refresh.
        header = handle.header()
        let h = handle
        pump = Task { [weak self] in
            while let s = await h.next() {
                guard let self else { return }
                self.on(s)
            }
        }
    }

    public var outbox: [OutboxEntryValue] { visibleOutbox() }

    /// Whether it holds the conversation (a snapshot was read): what it holds stays readable while the machine
    /// can't be reached.
    public var holdsConversation: Bool { header != nil }

    func on(_ s: ConversationSignal) {
        switch s {
        case .snapshot, .patched: scheduleRefresh()
        // Events were dropped: an outbox change may be among them.
        case .lagged: scheduleRefresh(); pushOutbox()
        case .outbox: pushOutbox()
        // Watching again: what it holds may have changed in place (held as unreachable while no hub reaches the
        // machine, 03.03 §8 "Unreachable").
        case .resync: scheduleRefresh()
        case .closed(let r): closedReason = r; emit(.closed(r))
        }
    }

    /// Coalesces signals that arrive in one main-actor turn.
    private func scheduleRefresh() {
        guard !pendingRefresh else { return }
        pendingRefresh = true
        Task { @MainActor [weak self] in
            guard let self else { return }
            self.pendingRefresh = false
            self.refresh()
        }
    }

    /// Reads the header and the item stamps and pushes what changed.
    public func refresh() {
        let started = Date()
        guard let h = handle.header() else { return }
        refreshes += 1
        let restarted = h.generation != generation
        if restarted {
            generation = h.generation
            known = [:]
            changesToken = nil
            sentTurns = nil
            attached = [:]
            lastComposer = nil
            emit(.reset)
        }
        header = h
        // The kept state is not a read of this run: no latency trace ends on it and no preload counts it loaded.
        if !h.kept { onHeader?(h.capabilitiesJSON) }
        // Only the items changed since the last refresh (all of them after a new snapshot); of those, the ones the
        // view does not hold as they are now: another revision, or the whole item where it holds the head.
        let changes = handle.itemChanges(since: changesToken)
        changesToken = changes.token
        let stamps = changes.stamps
        var changed: [String] = []
        for (id, stamp) in stamps where known[id] != stamp { changed.append(id) }
        let removed = changes.full ? known.keys.filter { stamps[$0] == nil } : changes.removed.filter { known[$0] != nil }
        for id in removed { known.removeValue(forKey: id); attached.removeValue(forKey: id) }
        let json = handle.items(ids: changed)
        for id in changed { known[id] = stamps[id] }
        for id in changed { attached.removeValue(forKey: id) }
        for j in json { if let a = Self.attachedPaths(itemJSON: j) { attached[a.id] = a.paths } }
        pushedItems += json.count
        // Large batches (a long history) go in parts so no single call is huge.
        let turns = h.turnsJSON != sentTurns
        if turns { sentTurns = h.turnsJSON }
        var head = Self.headerJSON(h, turns: turns)
        #if DEBUG
        if let o = overlay { head = Self.headerJSON(h, live: o.live, capabilities: o.capabilities, turns: turns) }
        #endif
        if json.count <= 1000 {
            emit(.apply(headerJSON: head, upserts: json, removed: removed))
        } else {
            var i = 0
            while i < json.count {
                let part = Array(json[i..<min(json.count, i + 1000)])
                emit(.apply(headerJSON: i == 0 ? head : "{}", upserts: part, removed: i == 0 ? removed : []))
                i += 1000
            }
        }
        // The reset emptied the view's outbox too: what the handle holds again, as a replay ends (no outbox
        // signal may come until the next entry changes).
        if restarted {
            emit(.outbox(visibleOutbox()))
            if loadingEarlier { emit(.loading(true, error: nil)) }
        }
        pushComposer()
        let kinds = Self.requestKinds(liveJSON: h.liveJSON)
        if kinds != requestKinds { requestKinds = kinds; onRequests?(kinds) }
        let working = Self.liveWorking(liveJSON: h.liveJSON)
        if working != liveWorking { liveWorking = working; onWorking?(working) }
        lastRefreshMs = Date().timeIntervalSince(started) * 1000
    }

    /// Whether `path` is a file attached to a loaded item of this conversation (an image or file
    /// block's own path, or an image a tool result names by its file).
    public func isAttached(_ path: String) -> Bool { attached.values.contains { $0.contains(path) } }

    /// An item's id and the `path` of its image and file blocks and of its tool result's images
    /// (`images`); nil when it attaches nothing.
    public nonisolated static func attachedPaths(itemJSON: String) -> (id: String, paths: [String])? {
        guard itemJSON.contains("\"path\""), let obj = (try? JSONSerialization.jsonObject(with: Data(itemJSON.utf8))) as? [String: Any],
              let id = obj["id"] as? String else { return nil }
        var paths = ((obj["blocks"] as? [[String: Any]]) ?? []).compactMap { b -> String? in
            guard let t = b["type"] as? String, t == "image" || t == "file" else { return nil }
            return b["path"] as? String
        }
        if obj["kind"] as? String == "tool_call" {
            paths += ((obj["images"] as? [[String: Any]]) ?? []).compactMap { $0["path"] as? String }
        }
        return paths.isEmpty ? nil : (id, paths)
    }

    /// The kinds of the pending requests in a live state (JSON); none when no process is bound.
    /// Whether a live state says the agent works now (`activity.state` = `working`).
    public nonisolated static func liveWorking(liveJSON: String?) -> Bool {
        guard let liveJSON, let obj = (try? JSONSerialization.jsonObject(with: Data(liveJSON.utf8))) as? [String: Any],
              let a = obj["activity"] as? [String: Any] else { return false }
        // A stale activity (the source's word, or the client's while no hub reaches the machine) is not current.
        return a["state"] as? String == "working" && a["freshness"] as? String != "stale"
    }

    public nonisolated static func requestKinds(liveJSON: String?) -> [String] {
        guard let liveJSON, let obj = (try? JSONSerialization.jsonObject(with: Data(liveJSON.utf8))) as? [String: Any],
              let rs = obj["requests"] as? [[String: Any]] else { return [] }
        return rs.map { $0["kind"] as? String ?? "other" }
    }

    /// The outbox to the view. A refused answer is shown on its card (the
    /// view has its reason once this push is out), so it leaves the outbox
    /// here instead of waiting for a Dismiss: the card follows the agent.
    private func pushOutbox() {
        let o = visibleOutbox()
        emit(.outbox(o))
        for e in o where e.kind == "request.answer" && e.receipt == "refused" { handle.dismiss(commandId: e.commandId) }
    }

    private func pushComposer() {
        guard let h = header else { return }
        let c = ComposerState.from(capabilitiesJSON: h.capabilitiesJSON, viewOnly: viewOnly, child: h.parentConversationId != nil,
                                   agentName: h.agentName.map(Self.displayName) ?? Self.displayName(h.agentKind))
        if c != lastComposer { lastComposer = c; emit(.composer(c)) }
    }

    /// Everything again (a new view, a reloaded page).
    public func replay() {
        known = [:]
        changesToken = nil
        sentTurns = nil
        generation = nil
        lastComposer = nil
        if header != nil || handle.header() != nil { refresh() }
        emit(.outbox(visibleOutbox()))
        if loadingEarlier { emit(.loading(true, error: nil)) }
        // The watch ended: a page made again says why instead of loading forever.
        if let closedReason { emit(.closed(closedReason)) }
    }

    public func loadEarlier() {
        guard !loadingEarlier, header?.hasMore == true else { emit(.loading(false, error: nil)); return }
        loadingEarlier = true
        let h = handle
        Task { @MainActor [weak self] in
            var failure: String?
            do { _ = try await h.loadEarlier(limit: ConversationPaging.earlier) } catch { failure = "\(error)" }
            guard let self else { return }
            self.loadingEarlier = false
            self.refresh()
            self.emit(.loading(false, error: failure))
        }
    }

    /// Reads items on demand (`agent.items`: an open fold's members, an opened row's whole item) into the
    /// held conversation, then pushes what changed as any change. Returns the error's words, nil when read.
    public func loadItems(ids: [String], runs: [String], head: Bool, since: String?) async -> String? {
        var failure: String?
        do { _ = try await handle.loadItems(ids: ids, runs: runs, head: head, since: since) } catch { failure = "\(error)" }
        refresh()
        return failure
    }

    /// Reads part of a body; text is cut at a whole UTF-8 character (the
    /// rest starts the next read).
    public func readContent(id: String, version: String, size: UInt64, offset: UInt64, maxBytes: UInt64) async throws -> (text: String?, data: Data, nextOffset: UInt64, eof: Bool, size: UInt64) {
        let c = try await handle.readContent(id: id, version: version, size: size, offset: offset, maxBytes: maxBytes)
        var data = c.data
        var next = c.nextOffset
        if !c.eof {
            let cut = Self.utf8Boundary(data)
            next -= UInt64(data.count - cut)
            data = data.prefix(cut)
        }
        return (String(decoding: data, as: UTF8.self), data, next, c.eof, c.size)
    }

    /// The length of the longest prefix of `d` that ends on a whole UTF-8 character.
    public nonisolated static func utf8Boundary(_ d: Data) -> Int {
        let bytes = [UInt8](d.suffix(4))
        let n = d.count
        var i = bytes.count - 1
        var back = 0
        while i >= 0 && back < 4 {
            let b = bytes[i]
            if b & 0xC0 != 0x80 {
                let need = b & 0x80 == 0 ? 1 : b & 0xE0 == 0xC0 ? 2 : b & 0xF0 == 0xE0 ? 3 : b & 0xF8 == 0xF0 ? 4 : 1
                return need > back + 1 ? n - back - 1 : n
            }
            i -= 1; back += 1
        }
        return n
    }

    /// The conversation's attachment policy (nil: no "+").
    public var attachmentPolicy: AttachmentPolicy? { handle.attachmentPolicy() }
    public func attachFile(path: String) throws -> any AttachmentUpload { try handle.attachFile(path: path) }
    public func attachBytes(name: String, data: Data) throws -> any AttachmentUpload { try handle.attachBytes(name: name, data: data) }

    /// The prompt's receipt and its command (nil: refused before there was one); the outbox is pushed
    /// first, so the page already holds the entry the command names. `force`: "Send anyway" (03.03 §9).
    public func send(_ text: String, attachments: [String] = [], force: Bool = false) async -> SendReceipt {
        do {
            let r = force ? try await handle.sendPrompt(text, attachments: attachments, force: true)
                : attachments.isEmpty ? try await handle.sendPrompt(text) : try await handle.sendPrompt(text, attachments: attachments)
            emit(.outbox(visibleOutbox()))
            return SendReceipt(r)
        } catch let e as ChatSendError {
            return SendReceipt(receipt: "refused", reason: e.code, message: e.message)
        } catch {
            return SendReceipt(receipt: "refused", reason: "not_sent", message: "\(error)")
        }
    }

    /// A command a control of the chat sends for the user (a setting chip's `terminal_command`, 03.03 §9), not a
    /// message of the user: its outbox entry is never pushed to a view, from the moment it is tracked (before the
    /// submission returns its id: the entry this send added, by its text) until it leaves; a refused one is
    /// dismissed here (the caller says the reason).
    public func sendCommand(_ text: String) async -> SendReceipt {
        let send = QuietSend(text: text, before: Set(handle.outbox().map(\.commandId)))
        quietSends.append(send)
        let r = await self.send(text)
        quietSends.removeAll { $0 === send }
        if let id = r.commandId {
            if r.receipt == "refused" { handle.dismiss(commandId: id) } else { quiet.insert(id) }
        }
        pushOutbox()
        return r
    }

    /// The outbox a view draws: without the entries of `sendCommand`.
    private func visibleOutbox() -> [OutboxEntryValue] {
        let all = handle.outbox()
        quiet.formIntersection(all.map(\.commandId))
        guard !quiet.isEmpty || !quietSends.isEmpty else { return all }
        return all.filter { e in
            !quiet.contains(e.commandId)
                && !quietSends.contains { $0.text == e.text && e.kind == "prompt.submit" && !$0.before.contains(e.commandId) }
        }
    }

    /// "Send anyway" on a refused entry whose refusal may be overridden: a new command with `force` in its place.
    public func sendAnyway(_ commandId: String) async -> SendReceipt {
        do {
            let r = try await handle.sendAnyway(commandId: commandId)
            emit(.outbox(visibleOutbox()))
            return SendReceipt(r)
        } catch let e as ChatSendError {
            return SendReceipt(receipt: "refused", reason: e.code, message: e.message)
        } catch {
            return SendReceipt(receipt: "refused", reason: "not_sent", message: "\(error)")
        }
    }

    public func stop() async -> (receipt: String, reason: String?, message: String?) {
        do {
            let r = try await handle.stop()
            emit(.outbox(visibleOutbox()))
            return (r.receipt, r.reason, r.message)
        } catch let e as ChatSendError {
            return ("refused", e.code, e.message)
        } catch {
            return ("refused", "not_sent", "\(error)")
        }
    }

    /// `agent.steer` (the queued bubble's "Send now"): the receipt; the outbox then reads `steer` while the agent shows the message on its way.
    public func steer() async -> (receipt: String, reason: String?, message: String?) {
        do {
            let r = try await handle.steer()
            emit(.outbox(visibleOutbox()))
            return (r.receipt, r.reason, r.message)
        } catch let e as ChatSendError {
            return ("refused", e.code, e.message)
        } catch {
            return ("refused", "not_sent", "\(error)")
        }
    }

    /// `agent.edit_queued` (a held message's "Edit"): the receipt and the
    /// messages that came back (delivered only), in the agent's order; this
    /// client's prompts among them have left the outbox.
    public func editQueued(_ text: String) async -> (receipt: String, reason: String?, message: String?, taken: [TakenBackValue]) {
        do {
            let (r, taken) = try await handle.editQueued(text: text)
            emit(.outbox(visibleOutbox()))
            return (r.receipt, r.reason, r.message, r.receipt == "delivered" ? taken : [])
        } catch let e as ChatSendError {
            return ("refused", e.code, e.message, [])
        } catch {
            return ("refused", "not_sent", "\(error)", [])
        }
    }

    /// Answers a pending request with one of its options (`request.answer`).
    /// The receipt: delivered (the keys were pressed), refused with the
    /// reason (`request_gone`, `request_changed`, `option_gone`, …: nothing
    /// was answered), unknown, or pending. The request leaving the live
    /// state is the effect; nothing here changes the card. `text`: what was
    /// typed for an option that `takes_text`. `answers`: for a request that
    /// takes every question together (`answer_by: questions`), one entry per
    /// question, `optionId` its submit option.
    public func answer(requestId: String, optionId: String, text: String? = nil, answers: [QuestionAnswerValue] = []) async -> (commandId: String?, receipt: String, reason: String?, message: String?) {
        do {
            let r = try await handle.answer(requestId: requestId, optionId: optionId, text: text, answers: answers)
            pushOutbox()
            return (r.commandId, r.receipt, r.reason, r.message)
        } catch let e as ChatSendError {
            return (nil, "refused", e.code, e.message)
        } catch {
            return (nil, "refused", "not_sent", "\(error)")
        }
    }

    /// The agent's commands and setting choices (`agent.commands`) as JSON; nil when unavailable.
    public func commandsJSON() async -> String? { try? await handle.commandsJSON() }

    /// Retry on a gap (`agent.reread`) as JSON; nil when it could not be asked.
    public func rereadJSON(itemId: String) async -> String? { try? await handle.rereadJSON(itemId: itemId) }

    /// Changes the model or effort (`setting.set`): delivered (typed; the result says whether the agent
    /// showed it), refused with the reason, unknown, or pending. The chip follows the agent's state.
    public func setSetting(category: String, value: String) async -> (receipt: String, reason: String?, message: String?, resultJSON: String?) {
        do {
            let r = try await handle.setSetting(category: category, value: value)
            pushOutbox()
            return (r.receipt, r.reason, r.message, r.resultJSON)
        } catch let e as ChatSendError {
            return ("refused", e.code, e.message, nil)
        } catch {
            return ("refused", "not_sent", "\(error)", nil)
        }
    }

    /// Checks which session takes input (`agent.verify_session`): delivered with the result (`VerifySessionResult`:
    /// verified, or not_verified and why), refused with the reason (nothing typed), unknown, or pending. The warning
    /// follows the capabilities; a session the agent named that is not this conversation's moves the chat binding.
    public func verifySession() async -> (commandId: String?, receipt: String, reason: String?, message: String?, resultJSON: String?) {
        do {
            let r = try await handle.verifySession()
            pushOutbox()
            return (r.commandId, r.receipt, r.reason, r.message, r.resultJSON)
        } catch let e as ChatSendError {
            return (nil, "refused", e.code, e.message, nil)
        } catch {
            return (nil, "refused", "not_sent", "\(error)", nil)
        }
    }

    public func check(_ id: String) async { try? await handle.check(commandId: id); pushOutbox() }
    /// `command.resolve` (Unblock); the error code when it was not resolved.
    @discardableResult
    public func resolve(_ id: String) async -> String? {
        defer { pushOutbox() }
        do { try await handle.resolve(commandId: id); return nil } catch let e as ChatSendError { return e.code } catch { return "not_sent" }
    }
    public func dismiss(_ id: String) { handle.dismiss(commandId: id); emit(.outbox(visibleOutbox())) }

    /// "Retry" (Couldn't confirm delivery): the same text and attachments as a new command; the receipt and that command.
    public func retry(_ id: String) async -> (receipt: String, reason: String?, message: String?, commandId: String?) {
        do {
            let r = try await handle.retry(commandId: id)
            emit(.outbox(visibleOutbox()))
            return (r.receipt, r.reason, r.message, r.commandId)
        } catch let e as ChatSendError {
            emit(.outbox(visibleOutbox()))
            return ("refused", e.code, e.message, nil)
        } catch {
            return ("refused", "not_sent", "\(error)", nil)
        }
    }

    public func close() {
        pump?.cancel()
        pump = nil
        handle.close()
        sink = nil
        observers = [:]
    }

    /// The header as the view's JSON object (turns, info, live, capabilities, paging, `window_names`); `turns`
    /// false leaves the turns out (the view keeps the ones it holds).
    nonisolated static func headerJSON(_ h: ConversationHeaderValue, live: String? = nil, capabilities: String? = nil, turns: Bool = true) -> String {
        func str(_ s: String?) -> String {
            guard let s, let d = try? JSONSerialization.data(withJSONObject: [s], options: []) else { return "null" }
            let t = String(decoding: d, as: UTF8.self)
            return String(t.dropFirst().dropLast())
        }
        let turnsField = turns ? "\"turns\":\(h.turnsJSON)," : ""
        let liveJSON = live ?? h.liveJSON
        return "{\(turnsField)\"info\":\(h.infoJSON),\"live\":\(liveJSON ?? "null"),\"capabilities\":\(capabilities ?? h.capabilitiesJSON)," +
            "\"conversation\":\(h.conversationJSON),\"has_more\":\(h.hasMore),\"index_state\":\(str(h.indexState)),\"generation\":\(str(h.generation))," +
            "\"title\":\(str(h.title)),\"window_names\":\(windowNames(liveJSON: liveJSON))}"
    }

    /// The name the view gives the window of the usage limit the agent is blocked on (`live.limit.window`): the
    /// usage meter's own (`UsageMeters.name`: "five_hour" and "300m" are "5-hour"; a word that says no length stays
    /// as it is), as `{window: name}`; `{}` without one.
    nonisolated static func windowNames(liveJSON: String?) -> String {
        guard let liveJSON, let obj = (try? JSONSerialization.jsonObject(with: Data(liveJSON.utf8))) as? [String: Any],
              let window = (obj["limit"] as? [String: Any])?["window"] as? String,
              let d = try? JSONSerialization.data(withJSONObject: [window: UsageMeters.name(window)], options: []) else { return "{}" }
        return String(decoding: d, as: UTF8.self)
    }

    /// The agent's display name from its kind when the source gives none.
    public nonisolated static func displayName(_ kind: String) -> String {
        switch kind.lowercased() {
        case "claude", "claude-code": "Claude"
        case "codex": "Codex"
        case "pi", "omp": "Pi"
        // opencode spells its name in lower case.
        case "opencode": "opencode"
        case "agy", "antigravity", "antigravity-cli": "Antigravity CLI"
        default: kind.prefix(1).uppercased() + kind.dropFirst()
        }
    }
}

// MARK: - Sessions, modes and drafts of a window

/// The chat sessions of the panes shown in chat, keyed by machine and
/// conversation (two panes on one conversation share one watch), the mode
/// overrides of panes, and drafts.
@MainActor @Observable public final class ChatStore {
    @ObservationIgnored public weak var client: (any ClientAPI)?
    @ObservationIgnored private var sessions: [String: ChatSession] = [:]
    /// The user's choice per pane (machine/pane); absent: the default from the binding.
    public private(set) var modes: [String: PaneMode] = [:]
    /// A pane's own renderer for the running session (machine/pane), never saved; absent: `defaultRenderer`.
    public private(set) var renderers: [String: ChatRenderer] = [:]
    /// The renderer of a pane without its own: Settings › Appearance › Renderer (`useRenderer`).
    public private(set) var defaultRenderer: ChatRenderer = RenderingEngine.standard.chatRenderer
    @ObservationIgnored private let storage: PreferenceStorage
    @ObservationIgnored private var drafts: [String: String]
    /// What the pending requests of each watched conversation (machine/conversation) ask for.
    /// Derived from the live state the sessions read; never stored elsewhere.
    public private(set) var needs: [String: RequestNeed] = [:]
    /// A session read its header (machine, conversation, `capabilities` JSON): the model's traces.
    @ObservationIgnored var onHeader: ((String, String, String) -> Void)?
    /// A new session's watch (machine, conversation, the ordinary watch): the handle that draws a
    /// preload of it until that watch has its snapshot (`PreloadStore.handOver`), nil without one.
    @ObservationIgnored var adoptPreload: ((String, String, any ConversationHandle) -> (any ConversationHandle)?)?
    /// Runs before a new watch is opened, often inside a view's body: the model tells the client what
    /// is on screen first if that changed since it was told, so the watch's first request is already
    /// in its class (03.03 §8.2; `AppModel.tellOnScreenBeforeWatch`).
    @ObservationIgnored var beforeWatch: (() -> Void)?
    /// A pane's mode was set or cleared: what preloading reads changed (`AppModel.planPreloads`).
    @ObservationIgnored var onModeChange: (() -> Void)?
    /// The sub-agent conversation each pane's chat shows with it (machine/pane): the chat page's side
    /// view, or on touch the level on top of the sheet opened from it (`AppModel.showSubagent`).
    public private(set) var subagents: [String: String] = [:]

    public init(storage: PreferenceStorage) {
        self.storage = storage
        drafts = storage.load([String: String].self, forKey: PreferenceKey.chatDrafts) ?? [:]
        loadDismissed()
    }

    static func key(_ machineId: String, _ id: String) -> String { "\(machineId)/\(id)" }

    public func mode(machineId: String, paneId: String, binding: ChatBindingInfo?, launching: Bool = false) -> PaneMode {
        guard binding?.conversationId != nil || launching else { return .terminal }
        return modes[Self.key(machineId, paneId)] ?? PaneModePolicy.defaultMode(binding, launching: launching)
    }

    public func setMode(_ mode: PaneMode, machineId: String, paneId: String) {
        modes[Self.key(machineId, paneId)] = mode
        onModeChange?()
    }

    /// Back to the default from the binding and the launch (an agent started in the pane).
    public func clearMode(machineId: String, paneId: String) {
        modes.removeValue(forKey: Self.key(machineId, paneId))
        onModeChange?()
    }

    /// The renderer setting changed: every pane takes `renderer`, its own choice (side by side
    /// included) dropped.
    public func useRenderer(_ renderer: ChatRenderer) {
        defaultRenderer = renderer
        renderers = [:]
    }

    public func renderer(machineId: String, paneId: String) -> ChatRenderer {
        renderers[Self.key(machineId, paneId)] ?? defaultRenderer
    }

    public func setRenderer(_ renderer: ChatRenderer, machineId: String, paneId: String) {
        renderers[Self.key(machineId, paneId)] = renderer
    }

    public func toggleRenderer(machineId: String, paneId: String) {
        let cur = renderer(machineId: machineId, paneId: paneId)
        let next: ChatRenderer = (cur == .web) ? .zerokit : (cur == .split ? .zerokit : .web)
        setRenderer(next, machineId: machineId, paneId: paneId)
    }

    public func toggleSplitRenderer(machineId: String, paneId: String) {
        let cur = renderer(machineId: machineId, paneId: paneId)
        setRenderer(cur == .split ? .zerokit : .split, machineId: machineId, paneId: paneId)
    }

    /// The sub-agent conversation pane `paneId`'s chat shows with it.
    public func subagent(machineId: String, paneId: String) -> String? { subagents[Self.key(machineId, paneId)] }

    /// The sub-agent conversations shown with the panes of `machineId`, by pane.
    func subagents(machineId: String) -> [String: String] {
        let prefix = machineId + "/"
        var out: [String: String] = [:]
        for (k, c) in subagents where k.hasPrefix(prefix) { out[String(k.dropFirst(prefix.count))] = c }
        return out
    }

    func setSubagent(_ conversationId: String?, machineId: String, paneId: String) {
        let k = Self.key(machineId, paneId)
        guard subagents[k] != conversationId else { return }
        subagents[k] = conversationId
    }

    /// The session of a conversation, watched on first use.
    public func session(machineId: String, conversationId: String) -> ChatSession? {
        let k = Self.key(machineId, conversationId)
        if let s = sessions[k] { return s }
        guard let client else { return nil }
        beforeWatch?()
        guard let watch = try? client.watchConversation(machineId: machineId, conversationId: conversationId) else { return nil }
        let h = adoptPreload?(machineId, conversationId, watch) ?? watch
        let s = ChatSession(machineId: machineId, conversationId: conversationId, handle: h)
        s.onRequests = { [weak self] kinds in self?.setNeed(RequestNeed.of(kinds: kinds), key: k) }
        s.onWorking = { [weak self] w in self?.setWorking(w, key: k) }
        s.onHeader = { [weak self] caps in self?.onHeader?(machineId, conversationId, caps) }
        sessions[k] = s
        setNeed(RequestNeed.of(kinds: s.requestKinds), key: k)
        return s
    }

    /// Watched conversations whose live state says they work.
    public private(set) var working: Set<String> = []
    func setWorking(_ w: Bool, key: String) {
        if w { working.insert(key) } else { working.remove(key) }
    }
    public func isWorking(machineId: String, conversationId: String) -> Bool { working.contains(Self.key(machineId, conversationId)) }

    private func setNeed(_ n: RequestNeed?, key: String) {
        if needs[key] != n { needs[key] = n }
    }

    /// What the conversation's pending requests ask for, when it is watched; nil otherwise.
    public func need(machineId: String, conversationId: String) -> RequestNeed? { needs[Self.key(machineId, conversationId)] }

    /// Ends the sessions no pane shows any more (conversation gone, binding changed, pane closed).
    public func prune(keep: Set<String>) {
        for (k, s) in sessions where !keep.contains(k) {
            s.close()
            sessions.removeValue(forKey: k)
            needs.removeValue(forKey: k)
        }
    }

    public var sessionKeys: [String] { sessions.keys.sorted() }
    public func existing(_ machineId: String, _ conversationId: String) -> ChatSession? { sessions[Self.key(machineId, conversationId)] }

    public func closeAll() {
        for s in sessions.values { s.close() }
        sessions = [:]
        needs = [:]
    }

    // Drafts: per conversation (the composer's key: machine/conversation, machine/pane while a
    // pane shows none), kept on this device and restored after a restart (Overview). A pane that
    // shows another conversation shows that one's draft; the old one keeps its own. Except when the
    // pane's terminal is bound to another conversation: the draft goes with the binding, after that
    // conversation's own (ChatHost `ChatWebController.attach`).
    public func draft(key: String) -> String { drafts[key] ?? "" }

    public func setDraft(_ text: String, key: String) {
        if text.isEmpty { drafts.removeValue(forKey: key) } else { drafts[key] = text }
        storage.save(drafts, forKey: PreferenceKey.chatDrafts)
    }

    // Reading positions: per conversation, the renderer's last reported position in it (JSON: following the
    // bottom, or a row and the offset into it), given back when a page or view is made for the conversation, in this
    // run and after a restart: the client keeps it on this device with the rows around it (01.01 §6.5).
    public func position(machineId: String, conversationId: String) -> String? {
        client?.readingPlace(machineId: machineId, conversationId: conversationId)
    }

    public func setPosition(_ json: String, machineId: String, conversationId: String) {
        client?.setReadingPlace(json, machineId: machineId, conversationId: conversationId, anchor: Self.anchorRow(json))
    }

    /// The row a position is in (`anchor.key`, the id of the item it draws); nil while following the bottom.
    nonisolated static func anchorRow(_ json: String) -> String? {
        guard let obj = (try? JSONSerialization.jsonObject(with: Data(json.utf8))) as? [String: Any],
              obj["following"] as? Bool != true, let anchor = obj["anchor"] as? [String: Any] else { return nil }
        return anchor["key"] as? String
    }

    // Show or Hide Composer (Pane menu): the panes (machine/pane) whose composer the user hid, whichever
    // renderer draws the pane's chat. For this run of the app only.
    public private(set) var hiddenComposers: Set<String> = []

    public func composerHidden(machineId: String, paneId: String) -> Bool {
        hiddenComposers.contains(Self.key(machineId, paneId))
    }

    public func toggleComposerHidden(machineId: String, paneId: String) {
        let k = Self.key(machineId, paneId)
        if hiddenComposers.contains(k) { hiddenComposers.remove(k) } else { hiddenComposers.insert(k) }
    }

    /// The pane `oldPaneId` goes on as `newPaneId` (moved into another workspace; a pending pane given the id its
    /// create returned): what is kept for it (machine/pane) goes with it: its mode, its renderer, the sub-agent
    /// its chat shows, its hidden composer and a draft of its own (its reading position is its conversation's). Nothing
    /// stays under the old id.
    public func handOverPane(machineId: String, from oldPaneId: String, to newPaneId: String) {
        guard oldPaneId != newPaneId else { return }
        let old = Self.key(machineId, oldPaneId), new = Self.key(machineId, newPaneId)
        func move<V>(_ d: inout [String: V]) {
            if let v = d.removeValue(forKey: old) { d[new] = v }
        }
        let moded = modes[old] != nil
        move(&modes)
        move(&renderers)
        move(&subagents)
        if hiddenComposers.remove(old) != nil { hiddenComposers.insert(new) }
        if let d = drafts.removeValue(forKey: old) {
            drafts[new] = d
            storage.save(drafts, forKey: PreferenceKey.chatDrafts)
        }
        if moded { onModeChange?() }
    }

    // Finished sub-agents and background tasks the user dismissed from the strip above the composer:
    // per conversation (machine/conversation), kept on this device so they do
    // not come back with the next update, in another pane on the same
    // conversation, or after a restart. Observed: the page's meta carries them.
    public private(set) var dismissedTasks: [String: [String]] = [:]
    /// The conversations kept (the oldest dismissal is forgotten first).
    static let dismissedConversationsKept = 200

    public func dismissedTasks(machineId: String, conversationId: String) -> [String] {
        dismissedTasks[Self.key(machineId, conversationId)] ?? []
    }

    public func dismissTasks(_ ids: [String], machineId: String, conversationId: String) {
        let k = Self.key(machineId, conversationId)
        var list = dismissedTasks[k] ?? []
        for id in ids where !id.isEmpty && !list.contains(id) { list.append(id) }
        guard list != dismissedTasks[k] else { return }
        dismissedTasks[k] = list
        dismissedOrder.removeAll { $0 == k }
        dismissedOrder.append(k)
        while dismissedOrder.count > Self.dismissedConversationsKept {
            dismissedTasks.removeValue(forKey: dismissedOrder.removeFirst())
        }
        storage.save(DismissedTasks(order: dismissedOrder, tasks: dismissedTasks), forKey: PreferenceKey.chatDismissedTasks)
    }

    @ObservationIgnored private var dismissedOrder: [String] = []

    /// Loads what was dismissed before (called once, from init).
    private func loadDismissed() {
        guard let d = storage.load(DismissedTasks.self, forKey: PreferenceKey.chatDismissedTasks) else { return }
        dismissedTasks = d.tasks
        dismissedOrder = d.order.filter { d.tasks[$0] != nil }
    }
}

/// The stored form of `ChatStore.dismissedTasks`.
struct DismissedTasks: Codable {
    var order: [String]
    var tasks: [String: [String]]
}
