import AppState
import Foundation

/// A message this client sent that the record does not show yet, or one the agent holds, drawn as the user bubble
/// the record will draw, at the conversation's end (03.03 §9 "Where the GUI draws an entry"). It appears once, at
/// the click, in its final form and place; what happens to it afterwards changes only its mark.
public struct ZeroKitSentBubble: Equatable, Sendable {
    public enum Mark: String, Equatable, Sendable {
        /// Not delivered yet: drawn slightly dim, no word.
        case pending
        case delivered
        case queued
        case steer
        case unseen
        case unconfirmed
        case unknown
        /// `unknown` whose text waits in the agent's input box, not submitted.
        case typed
        case refused
        /// Waits here for the agent's launch or its sign-in (`waiting`), never typed yet.
        case waiting
        /// Delivered, taken by the agent from where it held it (`note`: the record's tag for that, "Queued" or "Steer"),
        /// until the record shows it: its line stays, so the record taking it keeps its height.
        case taken
    }

    /// Its row's id, the same from the click until the record's item takes its place.
    public var id: String
    public var text: String
    /// Its attachments as the record's message will carry them (its image and file blocks): it draws its pictures
    /// as that message will, so the record taking its place changes nothing drawn.
    public var attachments: [SentAttachment]
    /// When it was sent (or first seen): its time line.
    public var sentAt: String?
    public var mark: Mark
    /// Drawn after the working line: the agent holds it, or it was sent while the agent worked.
    public var held: Bool
    /// The outbox entry once it is seen (its actions); nil before, and for a held message of other origin.
    public var entry: OutboxEntryValue?
    /// A held message of other origin (`live.queue`).
    public var queued: ZeroKitQueuedMessage?
    /// A message waiting here for the launch or the sign-in.
    public var waiting: ZeroKitHeldMessage?
    /// The words of a `waiting` (`ZeroKitHeldMessage.badge`) or `taken` mark.
    public var note: String?
    /// Its entry left the outbox while the record ended here (nil: in the outbox, or the record was empty): it
    /// waits for the record's message where it was then, before the rows recorded since.
    public var leftAfter: ZeroKitChatTimeline.PositionKey?

    /// The words under the bubble, where the time line sits (nil: the time line).
    func word(agentName: String) -> String? {
        switch mark {
        case .pending, .delivered: nil
        case .queued: "Queued"
        case .steer: "Steering"
        case .unseen: "Not in the conversation"
        case .unconfirmed: "Couldn't confirm delivery"
        case .unknown: "Result unknown"
        case .typed: "Typed, not submitted · still in \(agentName)'s input box"
        case .refused:
            "Not sent · " + ZeroKitCommandCatalog.reasonDescription(entry?.reason, agentName: agentName, fallback: entry?.message).text
        case .waiting, .taken: note
        }
    }

    /// Its actions by its mark and the agent's capabilities: (action, label). `boxEmpty`: Edit of a refused one is
    /// offered only while the message box is empty (it puts the text there).
    func actions(_ caps: ZeroKitChatTimeline.CapabilitiesState, boxEmpty: Bool) -> [(action: String, label: String)] {
        switch mark {
        case .pending, .delivered, .steer, .waiting, .taken: return []
        case .queued:
            var out: [(String, String)] = []
            if caps.canSteer { out.append(("steer", "Send now")) }
            if caps.canEditQueued && !text.isEmpty && queued?.textCut != true { out.append(("edit", "Edit")) }
            return out
        case .unseen: return [("dismiss", "Dismiss")]
        case .unconfirmed: return [("retry", "Retry"), ("dismiss", "Dismiss")]
        case .unknown, .typed:
            var out: [(String, String)] = [mark == .typed ? ("terminal", "Open terminal") : ("check", "Check status")]
            if entry?.resolved != true { out.append(("resolve", "Unblock")) }
            return out
        case .refused:
            var out: [(String, String)] = []
            if entry?.overridable == true { out.append(("anyway", "Send anyway")) }
            if boxEmpty && !text.isEmpty { out.append(("edit", "Edit")) }
            out.append(("dismiss", "Dismiss"))
            return out
        }
    }

    static func mark(_ e: OutboxEntryValue) -> Mark {
        if e.unconfirmed != nil { return .unconfirmed }
        switch e.receipt {
        case "refused": return .refused
        case "unknown": return e.typed ? .typed : .unknown
        case "delivered":
            if e.queue == "steer" { return .steer }
            if e.queue == "queued" { return .queued }
            return e.unseen ? .unseen : .delivered
        default: return .pending
        }
    }
}

/// Which entries of this client's outbox the transcript draws at its end (03.03 §9 "Where the GUI draws an
/// entry"), decided by the entry's `kind`, `receipt`, `queue`, `unconfirmed` and command id:
/// - a prompt is a user bubble (`ZeroKitSends`) until the record shows it;
/// - any other command is a row (`rows`) only while its result is unknown, unconfirmed or refused (a refused
///   answer too: the request's card here does not say the refusal); a refused `agent.verify_session` is not (the
///   session warning's line says why).
/// Layout and drawing both take the rows from here, so they cannot disagree.
public enum ZeroKitOutboxRows {
    /// The commands that are not prompts drawn as rows, in outbox order.
    public static func rows(_ outbox: [OutboxEntryValue]) -> [OutboxEntryValue] {
        outbox.filter { $0.kind != "prompt.submit" && drawn($0) }
    }

    static func drawn(_ o: OutboxEntryValue) -> Bool {
        if o.kind == "agent.verify_session" && o.receipt == "refused" { return false }
        return o.unconfirmed != nil || o.receipt == "unknown" || o.receipt == "refused"
    }

    /// The messages the agent holds that no send of this client draws (`live.queue`): held bubbles after the sends'.
    public static func queued(_ queue: [ZeroKitQueuedMessage], outbox: [OutboxEntryValue]) -> [ZeroKitSentBubble] {
        ZeroKitQueuedMessage.atAgent(queue, outbox: outbox).map { q in
            ZeroKitSentBubble(id: "sent:q:\(q.id)", text: q.text, attachments: [], sentAt: nil,
                              mark: q.delivery == "steer" ? .steer : .queued, held: true, queued: q)
        }
    }

    /// A delivered, confirmed prompt the agent holds (`queue`: `queued` or `steer`).
    static func held(_ o: OutboxEntryValue) -> Bool {
        o.kind == "prompt.submit" && o.receipt == "delivered" && o.unconfirmed == nil && (o.queue == "queued" || o.queue == "steer")
    }

    /// A confirmed prompt on its way or delivered: the record can show it (the record may show a prompt before its
    /// receipt says delivered).
    static func showable(_ o: OutboxEntryValue) -> Bool {
        o.kind == "prompt.submit" && (o.receipt == "delivered" || o.receipt == "pending") && o.unconfirmed == nil
    }

    /// White space runs as one space, none at the ends.
    static func squash(_ s: String) -> String {
        s.split(whereSeparator: \.isWhitespace).joined(separator: " ")
    }

    /// Whether a recorded user message's text (`have`) holds the prompt `want` as whole lines, in order, among other
    /// lines: prompts the agent took together and recorded as one message. The test the outbox lets each of them go
    /// by (03.03 §9).
    static func holdsLines(_ have: String, _ want: String) -> Bool {
        let have = lines(have), want = lines(want)
        guard !want.isEmpty, have.count > want.count else { return false }
        return (0...(have.count - want.count)).contains { Array(have[$0..<($0 + want.count)]) == want }
    }

    /// A prompt's lines as the outbox compares them: line ends as `\n`, white space trimmed at both ends of the whole.
    static func lines(_ s: String) -> [String] {
        let t = s.replacingOccurrences(of: "\r\n", with: "\n").replacingOccurrences(of: "\r", with: "\n")
            .trimmingCharacters(in: .whitespacesAndNewlines)
        return t.isEmpty ? [] : t.split(separator: "\n", omittingEmptySubsequences: false).map(String.init)
    }
}

/// The line a send to an idle agent brings, under its message (the bubble, or the record's message that took its
/// place): "Waiting for <agent>…" until the backend says the agent works, then the working line in the same row.
public struct ZeroKitSendLine: Equatable, Sendable {
    /// The backend says the agent works on it (the live state, or the record's turn of its message running).
    public var working: Bool
    /// The record's message in the bubble's place (nil: the bubble is drawn).
    public var message: String?
}

/// The prompts this client sent, each from its click (a message box's `beginSend`) or, sent another way (Retry,
/// Send anyway, a held message), from its outbox entry first seen, until the record's message has taken its place
/// and its line has ended (03.03 §9 "Where the GUI draws an entry"). Each event (the receipt, the outbox, the record,
/// the live state, a refresh that resets the view) only notes here what it says about a send; what is drawn of a
/// send, its bubble, the record's message in its place and the working line under it, is decided from those notes
/// in one place (`drawn`). A send's notes outlive a refresh that resets the view (the record and the outbox come
/// again; positions and command ids are the source's), so no order of events draws a message twice, drops its line,
/// or brings either back as a new row.
public struct ZeroKitSends: Equatable, Sendable {
    public struct Send: Equatable, Sendable {
        /// Its row's id, from the click until the record's message takes its place (and then that message's).
        public let id: String
        public var text: String
        public var attachments: [SentAttachment]
        /// Its attachments' ids: a refused one's Edit puts their chips back in the box.
        public var attachmentIds: [String] { attachments.map(\.attachmentId) }
        /// When it was sent (or first seen): its time line, and its working line's timer.
        public let sentAt: String
        /// The agent worked when it was sent: drawn after the working line, which is the live state's.
        public let whileWorking: Bool
        /// The outbox's command ids at the click: its entry is the first prompt entry not among them.
        let earlier: Set<String>
        /// The record's last position when it was sent (nil: empty): its message is recorded after it.
        let after: ZeroKitChatTimeline.PositionKey?
        public internal(set) var commandId: String?
        /// Its outbox entry as last seen, kept after the entry leaves.
        public internal(set) var entry: OutboxEntryValue?
        /// Where the agent last held it (`queue`).
        var heldAs: String?
        /// When its entry left the outbox (nil: in it, or not seen yet), and the record's last position then.
        var leftAt: Date?
        var leftAfter: ZeroKitChatTimeline.PositionKey?
        /// The record's message that took its place, for good.
        public internal(set) var message: String?
        /// That message holds other sends' lines too (the agent took them together): it is not this send's alone.
        var joined = false
        /// When it was first seen delivered (its receipt, its entry, or the record showing it).
        var deliveredAt: Date?
        /// The live state said working after it was sent, then (`workEnded`) not working: the turn it started ended.
        var worked = false
        var workEnded = false
        /// The record showed the turn of its message running.
        var turnRan = false
        /// Refused with its text back in the box, or taken back into the box: never drawn again.
        var withdrawn = false

        mutating func delivered(_ now: Date) {
            if deliveredAt == nil { deliveredAt = now }
        }

        /// Its outbox entry as seen at `now`.
        mutating func seen(_ e: OutboxEntryValue, now: Date) {
            entry = e
            if let q = e.queue { heldAs = q }
            if e.receipt == "delivered" { delivered(now) }
            leftAt = nil
            leftAfter = nil
        }

        /// Its entry is no longer in the outbox (first noted at `now`, the record ending at `last`).
        mutating func left(_ now: Date, last: ZeroKitChatTimeline.PositionKey?) {
            guard leftAt == nil else { return }
            leftAt = now
            leftAfter = last
        }
    }

    /// What `drawn` decides: the sends' bubbles in the order sent, the bubble each recorded message took the place
    /// of (by the message's id), the line the sends bring, and when the next of those changes by time.
    public struct Drawn: Equatable, Sendable {
        public var bubbles: [ZeroKitSentBubble] = []
        public var replaced: [String: String] = [:]
        public var line: ZeroKitSendLine?
        public var wake: Date?
    }

    /// How long a bubble whose entry left waits for the record's message (the client library lets a prompt go once
    /// the record shows it; the conversation's update may come after).
    static let handOverWait: TimeInterval = 5
    /// How long after its delivery a send with no word of work yet shows "Waiting for <agent>…" (an agent that
    /// starts at once goes straight to its working line).
    static let waitingDelay: TimeInterval = 0.4
    /// How long "Waiting for <agent>…" stays with no word of work from the backend.
    static let lineWait: TimeInterval = 30

    /// A send's line: none yet (it may come), none for good, waiting for the agent, or the agent working.
    enum LineState: Equatable { case notYet, over, waiting, working }

    public private(set) var sends: [Send] = []
    private var seq = 0
    /// The commands of sends forgotten: an entry of one seen again (a refresh's outbox) is not a new send.
    private var forgotten: Set<String> = []

    public init() {}

    /// A message box's click: the send's row id.
    public mutating func begin(_ text: String, attachments: [SentAttachment], at: String, working: Bool,
                               outbox: [OutboxEntryValue], last: ZeroKitChatTimeline.PositionKey?) -> String {
        seq += 1
        let id = "sent:local-\(seq)"
        sends.append(Send(id: id, text: text, attachments: attachments, sentAt: at, whileWorking: working,
                          earlier: Set(outbox.map(\.commandId)), after: last))
        return id
    }

    /// The receipt of send `id`: its command. Refused with its text back in the box (`withdraw`), or refused before
    /// any command, it is withdrawn. A command no longer in the outbox has left already (`last`: the record's last
    /// position now).
    public mutating func receipt(_ id: String, _ r: SendReceipt, withdraw: Bool, outbox: [OutboxEntryValue],
                                 last: ZeroKitChatTimeline.PositionKey?, now: Date) {
        guard let i = sends.firstIndex(where: { $0.id == id }) else { return }
        if r.receipt == "refused" && (withdraw || r.commandId == nil) {
            guard r.commandId != nil else { sends.remove(at: i); return }
            sends[i].withdrawn = true
        }
        guard let c = r.commandId else { return }
        sends[i].commandId = c
        if r.receipt == "delivered" { sends[i].delivered(now) }
        if let e = outbox.first(where: { $0.commandId == c }) { sends[i].seen(e, now: now) }
        else { sends[i].left(now, last: last) }
    }

    /// The outbox as pushed (not the empty one a reset leaves until the next push): each send's entry, found by its
    /// command (a send without one yet takes the first new prompt entry), or gone; a prompt entry no send stands
    /// for is a send of its own from now. `working`, `last`: the live state and the record's last position now.
    public mutating func outbox(_ outbox: [OutboxEntryValue], working: Bool, last: ZeroKitChatTimeline.PositionKey?, now: Date, at: String) {
        for i in sends.indices where sends[i].commandId == nil {
            let taken = Set(sends.compactMap(\.commandId))
            if let e = outbox.first(where: { $0.kind == "prompt.submit" && !sends[i].earlier.contains($0.commandId) && !taken.contains($0.commandId) }) {
                sends[i].commandId = e.commandId
            }
        }
        for i in sends.indices {
            guard let c = sends[i].commandId else { continue }
            if let e = outbox.first(where: { $0.commandId == c }) { sends[i].seen(e, now: now) } else { sends[i].left(now, last: last) }
        }
        let ours = Set(sends.compactMap(\.commandId)).union(forgotten)
        for e in outbox where e.kind == "prompt.submit" && !ours.contains(e.commandId) {
            var s = Send(id: "sent:\(e.commandId)", text: e.text ?? "", attachments: [], sentAt: at,
                         whileWorking: working, earlier: [], after: last, commandId: e.commandId)
            s.seen(e, now: now)
            sends.append(s)
        }
    }

    /// The live state of a pushed header: working after a send, then not working, ends the turn it started.
    public mutating func live(working: Bool) {
        for i in sends.indices {
            if working { sends[i].worked = true } else if sends[i].worked { sends[i].workEnded = true }
        }
    }

    /// The box took back sends that left the outbox held (Edit of held messages): by their texts.
    public mutating func takenBack(_ texts: [String]) {
        let squashed = Set(texts.map(ZeroKitOutboxRows.squash))
        for i in sends.indices where sends[i].leftAt != nil && sends[i].message == nil && squashed.contains(ZeroKitOutboxRows.squash(sends[i].text)) {
            sends[i].withdrawn = true
        }
    }

    /// The command ids of sends withdrawn while their entry is in the outbox: not drawn.
    public var withdrawn: Set<String> { Set(sends.filter(\.withdrawn).compactMap(\.commandId)) }

    /// The attachments' ids of the send of command `id`.
    public func attachmentIds(ofCommand id: String) -> [String] { sends.first { $0.commandId == id }?.attachmentIds ?? [] }

    /// Decides what is drawn of every send now, from its notes and the record (`entries` in position order; the
    /// state of a recorded message's turn by the message's id, `turn`): a send's bubble from the click (its entry's
    /// mark), until the record's message that shows it, recorded after it was sent, takes its place, or its entry
    /// left and the record did not show it within `handOverWait`. A message shows a send by its text (a send the
    /// agent holds only by a message the record tags as taken that way; each such message takes one send's place), or
    /// by holding its lines among others (the agent took several together: that message takes the place of every
    /// send it holds, the earliest one's row, in the update that draws it). The line a send to an idle agent brings
    /// (`line`): one row under the last such message for all of them, working once any of them works. Sends with
    /// nothing left to draw and no entry in the outbox are forgotten.
    public mutating func drawn(entries: [ZeroKitChatTimeline.Entry], turn: (String) -> String?, now: Date) -> Drawn {
        // Shown by its text: one message, one send, in the order sent.
        var claimed = Set(sends.filter { !$0.joined }.compactMap(\.message))
        for i in sends.indices where sends[i].message == nil && !sends[i].withdrawn {
            let s = sends[i]
            if let e = s.entry, !ZeroKitOutboxRows.showable(e) { continue }
            let want = ZeroKitOutboxRows.squash(s.text)
            guard !want.isEmpty else { continue }
            let isHeld = s.entry.map(ZeroKitOutboxRows.held) ?? false
            for e in entries {
                if let after = s.after, e.positionKey <= after { continue }
                guard case .userMessage(_, _, _, _, let delivery) = e.kind, !claimed.contains(e.id), !isHeld || delivery != nil else { continue }
                if ZeroKitOutboxRows.squash(e.rawMarkdown ?? "") == want { sends[i].message = e.id; claimed.insert(e.id); break }
            }
        }
        // Held as whole lines by a message that holds others' too (a send of text only): each send it holds, none
        // claiming it whole.
        for i in sends.indices where sends[i].message == nil && !sends[i].withdrawn && sends[i].attachments.isEmpty {
            let s = sends[i]
            if let e = s.entry, !ZeroKitOutboxRows.showable(e) { continue }
            for e in entries {
                if let after = s.after, e.positionKey <= after { continue }
                guard case .userMessage = e.kind, !claimed.contains(e.id) else { continue }
                if ZeroKitOutboxRows.holdsLines(e.rawMarkdown ?? "", s.text) { sends[i].message = e.id; sends[i].joined = true; break }
            }
        }
        var out = Drawn()
        var keep: [Send] = []
        for i in sends.indices {
            // The record showing the message: delivered; its turn shown running: the agent works on it.
            if let m = sends[i].message {
                sends[i].delivered(now)
                if let t = turn(m), t != "ended" { sends[i].turnRan = true }
            }
            let s = sends[i]
            let bubble = Self.bubble(s, now: now)
            if let b = bubble { out.bubbles.append(b) }
            if let m = s.message, out.replaced[m] == nil { out.replaced[m] = s.id }
            let line = Self.line(s, bubble: bubble, turn: turn, now: now)
            if line.state == .waiting || line.state == .working {
                out.line = ZeroKitSendLine(working: line.state == .working || out.line?.working == true, message: s.message)
            }
            if bubble != nil || line.state != .over || (s.commandId != nil && s.leftAt == nil) { keep.append(s) }
            else if let c = s.commandId { forgotten.insert(c) }
            let ends = [bubble != nil ? s.leftAt.map { $0.addingTimeInterval(Self.handOverWait) } : nil, line.next]
            for case let t? in ends { out.wake = min(out.wake ?? t, t) }
        }
        sends = keep
        return out
    }

    /// A send's bubble now (nil: none): withdrawn, or the record's message took its place, or its entry left in a
    /// state the record does not show (or the wait for the record passed).
    static func bubble(_ s: Send, now: Date) -> ZeroKitSentBubble? {
        guard !s.withdrawn, s.message == nil else { return nil }
        var mark = s.entry.map(ZeroKitSentBubble.mark) ?? .pending
        let taken = mark == .delivered ? s.heldAs.flatMap { $0 == "steer" ? "Steer" : $0 == "queued" ? "Queued" : nil } : nil
        if taken != nil { mark = .taken }
        if let left = s.leftAt {
            guard [.pending, .delivered, .taken, .queued, .steer].contains(mark), now < left.addingTimeInterval(handOverWait) else { return nil }
        }
        return ZeroKitSentBubble(id: s.id, text: s.text, attachments: s.attachments, sentAt: s.sentAt, mark: mark,
                                 held: s.entry?.queue != nil || taken != nil || s.whileWorking, entry: s.entry, note: taken,
                                 leftAfter: s.leftAfter)
    }

    /// A send's line now, and when it changes by time (03.03 §9): only for a send to an idle agent that is on its
    /// way or delivered (not refused, failed, unseen, unconfirmed, unknown, held or taken back). Once the backend says
    /// the agent works on it (the live state working after the send, or the record's turn of its message running),
    /// the working line, until that turn ends (the agent worked and stopped, or the turn's state says ended). Before
    /// that, nothing until `waitingDelay` after its delivery, then "Waiting for <agent>…" for `lineWait`.
    static func line(_ s: Send, bubble: ZeroKitSentBubble?, turn: (String) -> String?, now: Date) -> (state: LineState, next: Date?) {
        guard !s.whileWorking, !s.withdrawn, !s.workEnded else { return (.over, nil) }
        if let m = s.message {
            if turn(m) == "ended" { return (.over, nil) }
        } else {
            guard let b = bubble, !b.held, b.mark == .pending || b.mark == .delivered else { return (.over, nil) }
        }
        if s.worked || s.turnRan { return (.working, nil) }
        guard let delivered = s.deliveredAt else { return (.notYet, nil) }
        let shows = delivered.addingTimeInterval(waitingDelay), ends = shows.addingTimeInterval(lineWait)
        if now < shows { return (.notYet, shows) }
        return now < ends ? (.waiting, ends) : (.over, nil)
    }
}

/// What a message box's send asks of the conversation drawn: the bubble from the click on, ended by the receipt
/// (`ZeroKitChatController`).
@MainActor public protocol ZeroKitSentBubbles: AnyObject {
    func beginSend(_ text: String, attachments: [SentAttachment]) -> String
    func endSend(_ id: String, receipt: SendReceipt, withdraw: Bool)
}

/// A prompt a message box sent, from the click to its receipt: one rule for the Mac's box and the touch box. At the
/// click its bubble is drawn in its final place and its chips leave the box with it; the box clears in the same
/// frame and stays editable, only Send waits for the receipt. Refused, nothing was typed into the agent: with the box
/// empty by then (or no command to keep), the bubble is withdrawn, the entry let go, and the text and chips go back
/// into the box (the box says the reason); with other text there nothing is overwritten: the bubble stays, marked
/// Not sent.
@MainActor struct ZeroKitPromptSend {
    let text: String
    private let bubble: String?
    private let attachmentIds: [String]
    private let sentPairs: [(SentAttachment, AttachmentChip)]
    private let draftKey: String
    private weak var bubbles: (any ZeroKitSentBubbles)?

    /// The click (nil while an attachment is not ready: nothing changes): the box empties first (`clearBox`, then its
    /// chips), and only then does the bubble begin, so the box's state is the empty one when the conversation builds
    /// the bubble's first frame, in the same turn: both change in one frame. Its pictures are kept for the transcript
    /// from here (`machineId`), so the bubble draws them at once, from the copy this device holds.
    static func begin(_ text: String, machineId: String, files: ZeroKitAttachmentManager, bubbles: (any ZeroKitSentBubbles)?,
                      clearBox: () -> Void) -> ZeroKitPromptSend? {
        guard let p = files.prepareSentPayload() else { return nil }
        let key = files.draftKey
        clearBox()
        files.takeForSend(p.chipIds)
        files.keepSentImages(p.sentPairs, machineId: machineId)
        let id = bubbles?.beginSend(text, attachments: p.sentPairs.map(\.0))
        return ZeroKitPromptSend(text: text, bubble: id, attachmentIds: p.attachmentIds, sentPairs: p.sentPairs, draftKey: key,
                                 bubbles: bubbles)
    }

    /// Sends it; the receipt, and whether the text goes back into the box (`boxEmpty`: the box holds no text then).
    func finish(session: any ZeroKitComposerSession, force: Bool, files: ZeroKitAttachmentManager, machineId: String,
                boxEmpty: () -> Bool) async -> (receipt: SendReceipt, giveBack: Bool) {
        let r = await session.send(text, attachments: attachmentIds, force: force)
        let giveBack = r.receipt == "refused" && (r.commandId == nil || boxEmpty())
        files.completeSend(sentPairs: sentPairs, machineId: machineId, commandId: r.commandId, receipt: r.receipt,
                           reason: r.reason, giveBack: giveBack, draftKey: draftKey)
        if let bubble { bubbles?.endSend(bubble, receipt: r, withdraw: giveBack) }
        if giveBack, let c = r.commandId { session.dismiss(c) }
        return (r, giveBack)
    }

    /// The box's text after a give-back: the message's, above what was typed since.
    static func givenBack(_ text: String, into box: String) -> String {
        box.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ? text : text + "\n" + box
    }
}
