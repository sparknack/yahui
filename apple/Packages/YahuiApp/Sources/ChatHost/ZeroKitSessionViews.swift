import AppState
import Foundation

/// The session's state around the transcript, without any drawing: the terminal's launch (`Terminal.launch`,
/// 03.03 §2.2), the banner above the transcript (`live.limit`, `live.retry`, a stale activity), the sign-in the
/// agent needs (`live.auth`) and the messages the agent holds in its own queue (`live.queue`).

/// The pane's launch as the source gives it.
public struct ZeroKitLaunch: Equatable, Sendable {
    public enum View: Equatable, Sendable {
        /// Starting (and a state word not known here); `ready`: the agent is up and takes the first message.
        case start(ready: Bool)
        /// Asking: the ask as a request card.
        case ask
        /// Needs the terminal for a sign-in.
        case signIn
        /// Needs the terminal for any other reason.
        case terminal
    }

    /// Empty for the window's placeholder until the catalog shows the launch.
    public let id: String
    public let name: String
    public let state: String
    public let ask: ZeroKitChatTimeline.PendingRequest?
    public let reason: String?
    /// One line as the source gives it.
    public let detail: String?
    /// A message may be sent anyway while it needs the terminal (`launch.send` with `force`).
    public let overridable: Bool
    public let screenShape: String?
    public let agentVersion: String?
    /// `ready`: the settings the agent's screen shows (`launch.settings`), model first, then effort, then the rest.
    public let settings: [ZeroKitChatTimeline.SettingChip]

    public static func parse(_ json: String?) -> ZeroKitLaunch? {
        guard let json, let data = json.data(using: .utf8),
              let o = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any] else { return nil }
        let agent = o["agent"] as? String ?? ""
        let name = (o["name"] as? String).flatMap { $0.isEmpty ? nil : $0 } ?? (agent.isEmpty ? "The agent" : ChatSession.displayName(agent))
        let diag = o["diagnosis"] as? [String: Any]
        let shape = (diag?["screen_shape"] as? String).flatMap { $0.isEmpty ? nil : $0 }
        let detail = (o["detail"] as? String).flatMap { $0.split(separator: "\n", omittingEmptySubsequences: false).first.map(String.init) }
        let settings = ZeroKitChatTimeline.mergeSettings(
            info: [], live: ZeroKitChatTimeline.parseSettingChips(o["settings"] as? [[String: Any]] ?? [], fromLive: true))
        return ZeroKitLaunch(id: o["id"] as? String ?? "", name: name, state: o["state"] as? String ?? "starting",
                             ask: (o["ask"] as? [String: Any]).flatMap(ZeroKitChatTimeline.parsePendingRequest),
                             reason: o["reason"] as? String, detail: detail.flatMap { $0.isEmpty ? nil : $0 },
                             overridable: o["overridable"] as? Bool == true,
                             screenShape: shape, agentVersion: diag?["agent_version"] as? String, settings: settings)
    }

    public var view: View {
        if state == "asking" && ask != nil { return .ask }
        if state == "needs_terminal" { return reason == "signed_out" ? .signIn : .terminal }
        return .start(ready: state == "ready")
    }

    /// A message sent now waits for the agent (starting, asking, ready).
    public var holds: Bool { state != "needs_terminal" }
    /// A waiting message goes now (`launch.send`).
    public var ready: Bool { state == "ready" }

    /// What needs the terminal, in one sentence: with the agent's version, that Yahui doesn't support it yet; else the
    /// reason's words, or that the agent needs the user in the terminal.
    public var terminalText: String {
        ZeroKitSend.refusalWords(reason: reason, message: "\(name) needs you in the terminal", agentVersion: agentVersion, agentName: name)
    }
}

/// The setting chips under the message box, one rule for the Mac's row and the touch box: the conversation's (through
/// its command catalog), and while the conversation shows none, those a ready launch's screen shows (`launch.settings`).
/// A launch's chips open nothing: no command sets a setting before the agent has a conversation. Each chip's id is its
/// category, so a chip the conversation shows the same when it binds stays where it was.
enum ZeroKitBoxChips {
    typealias Chip = ZeroKitCommandCatalog.ResolvedSettingChip

    /// The launch's chips stand in for the conversation's.
    static func fromLaunch(_ header: ZeroKitChatTimeline.HeaderState, _ launch: ZeroKitLaunch?) -> Bool {
        header.settings.isEmpty && !(launch?.settings.isEmpty ?? true)
    }

    /// The categories shown: model, then effort, then the others in their order; with a catalog, also the settings
    /// it can set by a command that the conversation does not show.
    static func categories(header: ZeroKitChatTimeline.HeaderState, launch: ZeroKitLaunch?, catalog: ZeroKitCommandCatalog?) -> [String] {
        if fromLaunch(header, launch) { return launch?.settings.map(\.category) ?? [] }
        var cats: [String] = []
        var seen: Set<String> = []
        for s in header.settings where seen.insert(s.category).inserted { cats.append(s.category) }
        for def in catalog?.settings ?? [] where !seen.contains(def.category) && def.switchKind == "command" && !def.options.isEmpty {
            seen.insert(def.category)
            cats.append(def.category)
        }
        let rank: (String) -> Int = { $0 == "model" ? 0 : ($0 == "effort" ? 1 : 2) }
        return cats.sorted { rank($0) < rank($1) }
    }

    /// A category's chip as shown now.
    static func chip(_ category: String, header: ZeroKitChatTimeline.HeaderState, launch: ZeroKitLaunch?,
                     catalog: ZeroKitCommandCatalog?) -> Chip? {
        let launched = fromLaunch(header, launch)
        if !launched, let c = catalog?.resolvedChip(category: category, header: header) { return c }
        let shown = launched ? launch?.settings ?? [] : header.settings
        return shown.first { $0.category == category }.map {
            Chip(category: category, value: $0.value, label: $0.label, fromLive: $0.fromLive, definition: nil)
        }
    }

    /// A chip is drawn when it shows a value, opens something, or waits for a change: a placeholder that opens
    /// nothing (a setting that cannot be chosen and has no value to show) is left out.
    static func drawn(_ chip: Chip, opens: Bool, busy: Bool) -> Bool {
        !chip.placeholder || opens || busy
    }

    /// The action opens something (a menu or the agent's own picker).
    static func opens(_ action: ZeroKitCommandCatalog.ChipMenuAction) -> Bool {
        if case .none = action { return false }
        return true
    }

    /// The attach control under the message box. `live`: the conversation takes attachments. `waiting`: a ready launch
    /// and no setting of the conversation shown yet: drawn off in its place, so the chips beside it already stand
    /// where they stay once the conversation binds. `none`: the conversation takes no attachments.
    enum Attach: Equatable { case live, waiting, none }

    static func attach(takesAttachments: Bool, header: ZeroKitChatTimeline.HeaderState, launch: ZeroKitLaunch?) -> Attach {
        if takesAttachments { return .live }
        return launch?.ready == true && header.settings.isEmpty ? .waiting : .none
    }
}

/// The launch the message box's chips and attach control stand on: the pane's launch, and once a ready launch leaves
/// (handed over to the conversation it started), that launch until the conversation shows a setting of its own or
/// another launch comes, so the row neither blinks nor moves while the conversation's header is on its way.
struct ZeroKitLaunchHold: Equatable {
    private(set) var held: ZeroKitLaunch?

    mutating func see(launch: ZeroKitLaunch?, header: ZeroKitChatTimeline.HeaderState) {
        if let launch { held = launch.ready ? launch : nil } else if !header.settings.isEmpty { held = nil }
    }

    /// The pane's launch, else the held one.
    func standing(_ launch: ZeroKitLaunch?) -> ZeroKitLaunch? { launch ?? held }
}

/// A message held by Yahui, never typed into the terminal. Sent while the agent starts (`launch`): it goes by itself,
/// with `launch.send` once the launch is ready, with `prompt.submit` once the conversation the launch hands over to
/// takes messages. Sent while the agent is signed out (`signIn`): it waits until sending is possible again, and only
/// the user's Send sends it.
public struct ZeroKitHeldMessage: Equatable, Sendable {
    public enum Until: Equatable, Sendable { case launch, signIn }

    public let id: String
    public let text: String
    /// nil: waiting; `sending`; `sent`; `unknown` (never sent again, and nothing after it goes until it is let go).
    public var state: String?
    /// The launch it was typed for ("" while the placeholder has no id; "" for a sign-in).
    public var launchId: String
    public var commandId: String?
    public var until: Until = .launch
    /// Sent anyway: never sent again by itself.
    public var force = false

    /// `signedIn`: a message held for the sign-in can be sent now.
    public func badge(signedIn: Bool) -> String {
        switch state {
        case "sending": "Sending…"
        case "sent": "Sent"
        case "unknown": "Result unknown"
        default: until == .signIn ? (signedIn ? "Signed in" : "Held until sign-in") : "Sends when ready"
        }
    }
}

/// What the message box's Send does with its text: one rule for the Mac's box and the touch box.
public enum ZeroKitSend: Equatable, Sendable {
    /// `prompt.submit`; `force`: Send anyway, confirmed.
    case submit(force: Bool)
    /// Waits for the launch (starting, asking or ready).
    case holdForLaunch
    /// Waits for the agent's sign-in (sending is off for `signed_out`).
    case holdForSignIn
    /// `launch.send` with `force`: Send anyway to a launch, confirmed.
    case launchAnyway
    /// Not sent; `why` in words where the box says a refusal (nil: what is on screen says it already).
    case refuse(why: String?)
    /// Nothing to send, its own send still open, or a dialog to answer first.
    case nothing

    /// The box as Send finds it.
    public struct Box: Equatable, Sendable {
        public var text: String
        public var hasFiles: Bool
        /// Its own send waits for its receipt.
        public var busy: Bool
        /// This device only views the conversation.
        public var readOnly: Bool
        /// A dialog of the agent waits for its answer.
        public var dialogOpen: Bool
        public var launch: ZeroKitLaunch?
        public var composer: ComposerState
        public var hasSession: Bool
        public var agentName: String

        public init(text: String, hasFiles: Bool, busy: Bool, readOnly: Bool, dialogOpen: Bool, launch: ZeroKitLaunch?,
                    composer: ComposerState, hasSession: Bool, agentName: String) {
            self.text = text; self.hasFiles = hasFiles; self.busy = busy; self.readOnly = readOnly; self.dialogOpen = dialogOpen
            self.launch = launch; self.composer = composer; self.hasSession = hasSession; self.agentName = agentName
        }
    }

    /// Send pressed (`force`: Send anyway, answered yes). A launch takes the text only: it waits while the launch
    /// holds, goes with `launch.send` sent anyway, and is refused with attachments or while the terminal is needed
    /// (its card says why). In a conversation, sending off for `signed_out` holds the text (not with attachments);
    /// off for another reason refuses it with that reason's words; Send anyway sends it whatever the gate says.
    public static func of(_ b: Box, force: Bool) -> ZeroKitSend {
        guard !b.readOnly, b.composer.mode == "send", !b.busy else { return .nothing }
        let blank = b.text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        if let l = b.launch {
            guard !blank else { return .nothing }
            if b.hasFiles { return .refuse(why: "Attachments can't wait for \(b.agentName.isEmpty ? l.name : b.agentName) to start") }
            if force { return .launchAnyway }
            return l.holds ? .holdForLaunch : .refuse(why: nil)
        }
        guard !blank || b.hasFiles, b.hasSession, !b.dialogOpen else { return .nothing }
        if force { return .submit(force: true) }
        if holdsForSignIn(b.composer) && !b.hasFiles { return .holdForSignIn }
        if !b.composer.canSend {
            return .refuse(why: ZeroKitCommandCatalog.reasonDescription(b.composer.sendReason, agentName: b.agentName,
                                                                        fallback: "Can't send from here right now").text)
        }
        return .submit(force: false)
    }

    /// The box takes a message now: Send is on once there is something to send.
    public static func takes(_ b: Box) -> Bool {
        var probe = b
        probe.text = "x"
        probe.busy = false
        switch of(probe, force: false) {
        case .submit, .holdForLaunch, .holdForSignIn: return true
        default: return false
        }
    }

    /// The previous send waits for its receipt (`input_busy`): only Send waits. Its bubble is in the conversation,
    /// so no line above the box says it and the chips stay as they are.
    public static func previousSendWaits(_ c: ComposerState) -> Bool {
        c.sendReason == "input_busy"
    }

    /// The model and effort chips: set through the agent (`setting.set`) and typed as a command by the composer's
    /// mode and the gate (`previousSendWaits`).
    public static func chips(_ c: ComposerState, _ caps: ZeroKitChatTimeline.CapabilitiesState) -> (canSet: Bool, canType: Bool) {
        let sendWaits = previousSendWaits(c)
        let canSet = caps.canSetSettings || caps.unavailable["setting.set"] == "input_busy"
        return (canSet && c.mode == "send", c.mode == "send" && (c.canSend || sendWaits))
    }

    /// Sending is off because the agent is signed out: a message sent now is held until the sign-in.
    public static func holdsForSignIn(_ c: ComposerState) -> Bool {
        c.mode == "send" && !c.canSend && c.sendReason == "signed_out"
    }

    /// Send anyway for the box's text, on every line that offers it (the refused send's, the sentence above the box):
    /// only for a send that may be overridden (`overridable`: the refusal's, or the capabilities' for `prompt.submit`),
    /// from a device that sends, while the box holds something to send (text or an attachment). An empty box has
    /// nothing to send anyway.
    public static func offersAnyway(_ b: Box, overridable: Bool) -> Bool {
        overridable && !b.readOnly && b.composer.mode == "send"
            && (b.hasFiles || !b.text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
    }

    /// The question before sending anyway, one sentence: the screen is not checked; for a draft in the terminal's
    /// input box, the text is added to it.
    public static func anywayQuestion(reason: String?, agentName: String) -> String {
        let n = agentName.isEmpty ? "the agent" : agentName
        return reason == "draft_present"
            ? "Yahui can't check \(n)'s screen, so the text is typed as is, added to what is already in the terminal's input box."
            : "Yahui can't check \(n)'s screen, so the text is typed into the terminal as is."
    }

    /// A refusal in one sentence: with the agent's version, that Yahui doesn't support it yet; else its reason's words.
    public static func refusalWords(reason: String?, message: String?, agentVersion: String?, agentName: String) -> String {
        if let v = agentVersion, !v.isEmpty {
            let short = v.replacingOccurrences(of: #"^(\d+\.\d+)\.0$"#, with: "$1", options: .regularExpression)
            return "Yahui doesn't support \(agentName.isEmpty ? "the agent" : agentName) \(short) yet"
        }
        return ZeroKitCommandCatalog.reasonDescription(reason, agentName: agentName, fallback: message).text
    }
}

/// Send anyway asked, waiting for the user's yes: what goes (the box's text, or a held message) and the question.
public struct ZeroKitAnywayAsk: Equatable, Sendable {
    public enum Target: Equatable, Sendable {
        case box
        case held(String)
    }
    public var target: Target
    public var question: String

    public init(target: Target, question: String) {
        self.target = target
        self.question = question
    }
}

/// The notice above the transcript: a usage limit wins over a retry, a retry over a stale activity.
public enum ZeroKitBanner: Equatable, Sendable {
    public struct Limit: Equatable, Sendable {
        public var window: String? = nil
        public var resetsAt: String? = nil
        public var continuesAt: String? = nil
        public var autoContinue: String? = nil
        public var message: String? = nil
    }
    public struct Retry: Equatable, Sendable {
        public var reason: String? = nil
        public var nextAt: String? = nil
        public var attempt: Int? = nil
        public var maxAttempts: Int? = nil
    }
    case limit(Limit)
    case retry(Retry)
    case stale(observedAt: String?)

    public enum Tone: Equatable, Sendable { case bad, warn, plain }

    /// The banner in words at `now`: its title, what follows it, its tone, and whether it changes every second.
    public struct Words: Equatable, Sendable {
        public var title: String
        public var detail: String
        public var tone: Tone
        public var ticks: Bool
    }

    static func parse(live: [String: Any]) -> ZeroKitBanner? {
        if let l = live["limit"] as? [String: Any] {
            return .limit(Limit(window: l["window"] as? String, resetsAt: l["resets_at"] as? String, continuesAt: l["continues_at"] as? String,
                                autoContinue: l["auto_continue"] as? String, message: l["message"] as? String))
        }
        if let r = live["retry"] as? [String: Any] {
            return .retry(Retry(reason: r["reason"] as? String, nextAt: r["next_at"] as? String,
                                attempt: (r["attempt"] as? NSNumber)?.intValue, maxAttempts: (r["max_attempts"] as? NSNumber)?.intValue))
        }
        if let act = live["activity"] as? [String: Any], act["freshness"] as? String == "stale" {
            return .stale(observedAt: act["observed_at"] as? String)
        }
        return nil
    }

    public func words(now: Date, windowNames: [String: String], clock: (Date) -> String = ZeroKitBanner.clockTime) -> Words {
        switch self {
        case .limit(let l):
            let title = l.window.map { "\(windowNames[$0] ?? $0) limit" } ?? "Usage limit"
            let w = Self.limitWords(l, now: now)
            if let until = w.until {
                let parts = ["\(w.lead) in \(Self.countdown(until.timeIntervalSince(now)))", w.note, clock(until)].filter { !$0.isEmpty }
                return Words(title: title, detail: parts.joined(separator: " · "), tone: .bad, ticks: true)
            }
            let parts = (w.lead.isEmpty ? [l.message ?? "", w.note] : [w.lead, w.note]).filter { !$0.isEmpty }
            return Words(title: title, detail: parts.joined(separator: " · "), tone: .bad, ticks: false)
        case .retry(let r):
            let title = r.reason.flatMap { $0.split(separator: "\n").first.map { String($0.prefix(60)) } } ?? "Retrying"
            var parts: [String] = []
            if let at = r.nextAt.flatMap(Self.date) { parts.append("retrying in \(Self.countdown(at.timeIntervalSince(now)))") } else { parts.append("retrying") }
            if let a = r.attempt { parts.append(r.maxAttempts.map { "\(a) of \($0)" } ?? "\(a)") }
            return Words(title: title, detail: parts.joined(separator: " · "), tone: .warn, ticks: r.nextAt != nil)
        case .stale(let at):
            return Words(title: "Status unknown", detail: at.flatMap(Self.date).map { "last update \(clock($0))" } ?? "", tone: .plain, ticks: false)
        }
    }

    /// When the limit goes on (`until`), what happens then (`lead`) and whether the agent goes on by itself (`note`):
    /// scheduled continues automatically, counting down to `continues_at`, else to the reset, and once that passed is
    /// about to continue; awaiting_user waits for the user; unknown says the reset only; cancelled or absent won't
    /// continue automatically. With no time at all only an explicit scheduled or cancelled is said.
    static func limitWords(_ l: Limit, now: Date) -> (until: Date?, lead: String, note: String) {
        let ac = l.autoContinue
        if ac == "awaiting_user" { return (nil, "has reset", "waiting for you to continue") }
        let at = ac == "scheduled" ? l.continuesAt.flatMap(date) : nil
        let goes = ac == "scheduled" ? at ?? l.resetsAt.flatMap(date) : nil
        if let goes, goes <= now { return (nil, "about to continue", "") }
        let until = at ?? l.resetsAt.flatMap(date)
        var note = ac == "scheduled" ? (at != nil ? "" : "continues automatically")
            : (ac == nil || ac == "cancelled") ? "won’t continue automatically" : ""
        if until == nil && ac == nil { note = "" }
        return (until, until == nil ? "" : at != nil ? "continues automatically" : "resets", note)
    }

    /// m:ss, and h:mm:ss from an hour.
    static func countdown(_ seconds: TimeInterval) -> String {
        let s = max(0, Int(seconds.rounded(.down)))
        let ss = String(format: "%02d", s % 60)
        return s < 3600 ? "\(s / 60):\(ss)" : "\(s / 3600):\(String(format: "%02d", (s / 60) % 60)):\(ss)"
    }

    static func date(_ iso: String) -> Date? {
        let f = ISO8601DateFormatter()
        f.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        if let d = f.date(from: iso) { return d }
        f.formatOptions = [.withInternetDateTime]
        return f.date(from: iso)
    }

    public static func clockTime(_ d: Date) -> String {
        let c = Calendar.current.dateComponents([.hour, .minute], from: d)
        return String(format: "%02d:%02d", c.hour ?? 0, c.minute ?? 0)
    }
}

/// The agent needs its own sign-in (`live.auth`): `signed_out`, or `signing_in` while its flow runs in the terminal.
public struct ZeroKitAuth: Equatable, Sendable {
    public var state: String
    public var detail: String?
    public var waiting: Bool { state == "signing_in" }
}

/// A message the agent holds in its own queue (`live.queue`): `queued` waits for the turn to end, `steer` goes at its
/// next opening.
public struct ZeroKitQueuedMessage: Equatable, Sendable, Identifiable {
    public let id: String
    public let text: String
    public let delivery: String
    public let commandId: String?
    /// The agent shows only the start of the message (`text_cut`): `text` is not the message, so no Edit.
    public var textCut = false

    static func parse(_ q: [String: Any], index: Int) -> ZeroKitQueuedMessage? {
        guard let delivery = q["delivery"] as? String, delivery == "queued" || delivery == "steer" else { return nil }
        let text = ((q["text"] as? [String: Any])?["text"] as? String) ?? (q["text"] as? String) ?? ""
        return ZeroKitQueuedMessage(id: q["id"] as? String ?? "q\(index)", text: text, delivery: delivery, commandId: q["command_id"] as? String,
                                    textCut: q["text_cut"] as? Bool ?? false)
    }

    /// The held messages not drawn by an outbox row of Yahui's own sends. A held message that names its command pairs
    /// with that send only; one that names none pairs by its exact text (white space run together) with the earliest
    /// send not paired yet. Candidates: prompts delivered or on their way, still followed.
    static func atAgent(_ queue: [ZeroKitQueuedMessage], outbox: [OutboxEntryValue]) -> [ZeroKitQueuedMessage] {
        guard !queue.isEmpty else { return [] }
        let squash = { (s: String) in s.split(whereSeparator: \.isWhitespace).joined(separator: " ") }
        var sends = outbox.filter { $0.kind == "prompt.submit" && $0.unconfirmed == nil && ($0.receipt == "delivered" || $0.receipt == "pending") }
        var out: [ZeroKitQueuedMessage] = []
        for q in queue {
            if let c = q.commandId {
                if let i = sends.firstIndex(where: { $0.commandId == c }) { sends.remove(at: i); continue }
                out.append(q)
            } else if let i = sends.firstIndex(where: { squash($0.text ?? "") == squash(q.text) && !q.text.isEmpty }) {
                sends.remove(at: i)
            } else {
                out.append(q)
            }
        }
        return out
    }
}
