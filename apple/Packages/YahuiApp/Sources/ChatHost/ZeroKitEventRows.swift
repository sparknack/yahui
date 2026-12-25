import Foundation

/// Event rows (commands, hooks, notices, recaps, side questions, peer messages, task notices, gaps, …): one line in the conversation,
/// and what each opens to as the cards of a tool row's opened view (`ToolView`), drawn by the controller
/// (`drawEventRow`), the same rows on every platform.
extension ZeroKitChatTimeline {
    public struct StatusEvent: Equatable, Hashable, Sendable {
        public var badge: String
        /// The row's line: a command's name, a peer message's route.
        public var title: String
        /// The quiet text after it: a command's first line of output, a notice's source.
        public var detail: String?
        public var isError: Bool
        /// The row's symbol; nil: a check mark.
        public var symbol: String? = nil
        /// Quiet words at the row's end (a peer message's type and state).
        public var words: String? = nil
        /// The cards the row opens to (a command's or hook's output; a peer message's fields and payload). Empty: the
        /// row opens to nothing.
        public var opened: [ToolView] = []
        /// A recap's text, cut to `recapLines` lines until opened.
        public var recap: Recap? = nil
        /// A side question and its answer, drawn whole as a block of its own.
        public var aside: Aside? = nil
        public var gap: Gap? = nil
        /// A task notice's task: notices of one task next to each other are one row (`DisplayRow.earlier`).
        public var taskId: String? = nil

        public init(badge: String, title: String, detail: String?, isError: Bool) {
            self.badge = badge
            self.title = title
            self.detail = detail
            self.isError = isError
        }

        /// A card of its own (an error, a gap, a recap, a side question) rather than a line.
        public var isCard: Bool { isError || gap != nil || recap != nil || aside != nil }
        public var opens: Bool { !opened.isEmpty }
    }

    public struct Recap: Equatable, Hashable, Sendable {
        /// The text as carried, or a body's preview until it is read.
        public let text: String
        public let content: ContentBody?
    }

    /// A side question (`side_question`, in no turn): the user's words and the answer as Markdown, each carried or
    /// held by reference (a reference read whole when drawn), and its state's word ("Answering…" while it runs, "No
    /// answer" when it failed, none otherwise).
    public struct Aside: Equatable, Hashable, Sendable {
        /// The question as carried, or its body's preview until it is read.
        public let question: String?
        public let questionContent: ContentBody?
        /// The answer drawn as a plan's document is (`ToolView.plan`: carried Markdown or a body read whole).
        public let answer: ToolView?
        public let state: String
        public let askedAt: String?

        public var stateWord: String? { state == "running" ? "Answering…" : state == "failed" ? "No answer" : nil }
    }

    /// A history gap: whether reading the record again can help (`retryable`), and what the gap is in words.
    public struct Gap: Equatable, Hashable, Sendable {
        public let retryable: Bool
        public let note: String
    }

    /// A recap shows this many lines until "Show more".
    public static let recapLines = 3

    /// The bodies an event row draws held by reference: its opened cards', its recap's and its side question's.
    static func referencedBodies(_ ev: StatusEvent, opened: Bool) -> [ContentBody] {
        (opened ? ev.opened.compactMap(\.content) : []) + (ev.recap?.content.map { [$0] } ?? [])
            + [ev.aside?.questionContent, ev.aside?.answer?.content].compactMap { $0 }
    }

    /// The earlier notices of a run of one task's notices, as the row opens to them.
    static func noticeRunView(_ earlier: [Entry]) -> ToolView {
        let rows = earlier.compactMap { e -> ToolViewRow? in
            guard case .statusEvent(let ev) = e.kind else { return nil }
            return ToolViewRow(kind: .event, text: ev.title, detail: ev.detail, picked: !ev.isError)
        }
        return ToolView(kind: .other, rows: rows)
    }

    /// An output as the card an event row opens to: carried text as its lines (JSON pretty printed), a body held by
    /// reference read when drawn.
    static func outputView(_ raw: Any?, title: String, facts: String?) -> ToolView? {
        if let body = contentBody(raw) { return ToolView(kind: .content, title: title, rows: [], content: body) }
        guard let text = bodyText(raw), !text.isEmpty else { return nil }
        let t = textRows(text)
        return ToolView(kind: .other, language: t.language, title: title, count: facts, copyText: text, copyLabel: "Copy output", rows: t.rows)
    }

    static func firstLine(_ s: String?) -> String? {
        guard let s else { return nil }
        let line = s.trimmingCharacters(in: .whitespacesAndNewlines).prefix { $0 != "\n" }
        return line.isEmpty ? nil : String(line)
    }

    /// A line of Markdown as words: without a heading's or a quote's marks.
    static func plainLine(_ line: String) -> String {
        let t = line.drop { $0 == "#" || $0 == ">" }
        return t.count < line.count ? t.trimmingCharacters(in: .whitespaces) : line
    }

    /// "exit 1 · 120 ms".
    static func runFacts(exitCode: Int?, durationMs: Int?) -> String? {
        let dur = durationMs.map { $0 < 1000 ? "\($0) ms" : String(format: "%.1f s", Double($0) / 1000) }
        let s = [exitCode.map { "exit \($0)" }, dur].compactMap { $0 }.joined(separator: " · ")
        return s.isEmpty ? nil : s
    }

    static func commandEvent(_ obj: [String: Any]) -> StatusEvent {
        let name = obj["name"] as? String ?? ""
        let args = obj["args"] as? String ?? ""
        let shell = (obj["shell"] as? Bool) ?? (name == "!")
        let title = shell ? args : [name, args].filter { !$0.isEmpty }.joined(separator: " ")
        let out = obj["output"]
        var ev = StatusEvent(badge: "Command", title: title.isEmpty ? "Command" : title,
                             detail: shell ? nil : firstLine(bodyText(out)), isError: false)
        ev.symbol = shell ? "terminal" : "command"
        ev.opened = outputView(out, title: "OUTPUT", facts: runFacts(exitCode: obj["exit_code"] as? Int, durationMs: obj["duration_ms"] as? Int)).map { [$0] } ?? []
        return ev
    }

    static func hookEvent(_ obj: [String: Any]) -> StatusEvent {
        let event = obj["event"] as? String
        let name = obj["name"] as? String ?? event ?? "hook"
        let outcome = obj["outcome"] as? String ?? "passed"
        let word = ["running": "running…", "passed": "ran", "blocked": "blocked", "failed": "failed"][outcome] ?? outcome
        let out = obj["output"]
        let failed = outcome == "failed" || outcome == "blocked"
        var ev = StatusEvent(badge: "Hook", title: "\(event.map { "\($0) hook" } ?? "Hook") · \(name) \(word)",
                             detail: firstLine(bodyText(out)), isError: false)
        ev.symbol = failed ? "exclamationmark.triangle" : "bolt"
        ev.words = failed ? word.capitalized : nil
        ev.opened = outputView(out, title: name, facts: runFacts(exitCode: obj["exit_code"] as? Int, durationMs: obj["duration_ms"] as? Int)).map { [$0] } ?? []
        return ev
    }

    static func recapEvent(_ obj: [String: Any]) -> StatusEvent {
        let body = contentBody(obj["body"])
        let text = (bodyText(obj["body"]) ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
        var ev = StatusEvent(badge: "Recap", title: text, detail: nil, isError: false)
        ev.recap = Recap(text: text, content: body)
        return ev
    }

    static func sideQuestionEvent(_ obj: [String: Any]) -> StatusEvent {
        let q = bodyText(obj["question"])?.trimmingCharacters(in: .whitespacesAndNewlines)
        let answer: ToolView? = if let body = contentBody(obj["answer"]) {
            ToolView(kind: .plan, rows: [], content: body)
        } else if let md = bodyText(obj["answer"]), !md.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            ToolView(kind: .plan, rows: [], markdown: md)
        } else { nil }
        let aside = Aside(question: q.flatMap { $0.isEmpty ? nil : $0 }, questionContent: contentBody(obj["question"]), answer: answer,
                          state: obj["state"] as? String ?? "completed", askedAt: obj["asked_at"] as? String)
        var ev = StatusEvent(badge: "Aside", title: aside.question ?? "", detail: aside.stateWord, isError: aside.state == "failed")
        ev.aside = aside
        return ev
    }

    /// A participant of a peer message: its name, as a string or `{name}`.
    private static func peerName(_ raw: Any?) -> String? {
        let s = (raw as? String) ?? ((raw as? [String: Any])?["name"] as? String)
        return s.flatMap { $0.isEmpty ? nil : $0 }
    }

    static func peerEvent(_ obj: [String: Any]) -> StatusEvent {
        let from = peerName(obj["from"]), to = peerName(obj["to"])
        let state = obj["state"] as? String
        let type = (obj["message_type"] as? String).map { $0.replacingOccurrences(of: "_", with: " ") }
        let encrypted = (obj["encrypted"] as? Bool) == true
        let text = bodyText(obj["body"])
        let stateWord = state == "delivered" ? nil : state
        var ev = StatusEvent(badge: "Peer", title: [from ?? "Agent", to].compactMap { $0 }.joined(separator: " → "),
                             detail: encrypted ? "encrypted" : firstLine(text ?? (obj["summary"] as? String)).map(plainLine), isError: false)
        ev.symbol = "bubble.left"
        ev.words = [type, stateWord].compactMap { $0 }.joined(separator: " · ")
        let fields: [(String, String?)] = [("Type", obj["message_type"] as? String), ("From", from), ("To", to), ("State", state)]
        let fieldRows = fields.compactMap { k, v in v.map { ToolViewRow(kind: .field, text: $0, detail: k) } }
        if !fieldRows.isEmpty { ev.opened.append(ToolView(kind: .other, rows: fieldRows)) }

        let payload: ToolView
        if encrypted {
            payload = ToolView(kind: .other, rows: [ToolViewRow(kind: .note, text: "The payload is encrypted in the record · not shown")])
        } else if let body = contentBody(obj["body"]) {
            payload = body.content.mime?.contains("json") == true
                ? ToolView(kind: .content, language: "json", title: "PAYLOAD", rows: [], content: body)
                : ToolView(kind: .plan, title: "PAYLOAD", copyLabel: "Copy payload", rows: [], content: body)
        } else if let text, !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            let t = textRows(text)
            payload = t.language == "json"
                ? ToolView(kind: .other, language: "json", title: "PAYLOAD", copyText: text, copyLabel: "Copy payload", rows: t.rows)
                : ToolView(kind: .plan, title: "PAYLOAD", copyText: text, copyLabel: "Copy payload", rows: [], markdown: text)
        } else {
            payload = ToolView(kind: .other, rows: [ToolViewRow(kind: .note, text: "No payload")])
        }
        ev.opened.append(payload)
        return ev
    }

    static func gapEvent(_ obj: [String: Any]) -> StatusEvent {
        let reason = obj["reason"] as? String ?? "unreadable"
        let records = (obj["records"] as? NSNumber)?.intValue
        let bytes = (obj["bytes"] as? NSNumber)?.int64Value
        let n = records.map { $0 == 1 ? "1 record" : "\($0.formatted()) records" } ?? "Records"
        let why = ["unreadable": "unreadable in the transcript", "missing": "missing from the transcript", "syncing": "still syncing"][reason] ?? reason
        let size = bytes.map { ByteCountFormatter.string(fromByteCount: $0, countStyle: .file) }
        var ev = StatusEvent(badge: "Gap", title: "\(n) can't be shown", detail: [size, why].compactMap { $0 }.joined(separator: " · "), isError: true)
        let note = switch reason {
        case "unreadable": "The source could not decode these records."
        case "missing": "This range of the transcript is no longer there."
        default: "The source is still reading this range."
        }
        ev.gap = Gap(retryable: (obj["retryable"] as? Bool) == true, note: note)
        return ev
    }

    /// Words for why Retry on a gap recovered nothing (`agent.reread`'s `reason`; nil: it could not be asked).
    static func rereadWords(_ reason: String?) -> String {
        switch reason {
        case "still_unreadable": "Still unreadable"
        case "gap_gone": "Already read again"
        case "read_failed": "Couldn't read the transcript"
        case nil: "Couldn't reach the source"
        default: "Not read again"
        }
    }
}
