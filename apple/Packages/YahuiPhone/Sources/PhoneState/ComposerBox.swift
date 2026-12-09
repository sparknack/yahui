import Foundation

/// The iPhone's message box: a
/// native box under the chat page. The page keeps the composer's rules (the
/// send flow, a dialog open, the chips' actions, the draft) and posts
/// what the box shows as `composerState` (chat.js `nativeState`); this is the
/// box's reading of it. The box sends what the user does back to the page
/// (`yahuiChat.composer.*`), never to the conversation itself.
public struct ComposerBox: Decodable, Equatable, Sendable {
    public struct Send: Decodable, Equatable, Sendable {
        /// `send` or `stop` (the agent works and the box is empty).
        public var kind: String
        /// Its own message is on its way (sending, or delivered to the source and not yet seen).
        public var busy: Bool
        /// A stop is on its way.
        public var halting: Bool
        /// An attachment is uploading; `progress` 0…100.
        public var uploading: Bool
        public var progress: Int
        public var enabled: Bool
        public var label: String
        /// Why the arrow is off, where nothing else says it (a stop that can't be sent, an attachment that
        /// failed, attachments that can't wait): the web button's tooltip. Nil while it is on, or while the
        /// hint, the status line, the placeholder, a card or a row says why.
        public var why: String?
    }

    /// The line over the field: its own send's result ("Result unknown", "Couldn't confirm delivery") or a
    /// refused send ("Not sent"), with its actions.
    public struct Status: Decodable, Equatable, Sendable {
        public struct Act: Decodable, Equatable, Sendable {
            /// check, resolve, retry, dismiss, dismiss-receipt, open-terminal, resolve-gate (Unblock for another
            /// device's send holding the terminal: the hint's act), anyway (Send anyway: the page asks first,
            /// `confirm`) (`yahuiChat.composer.act`).
            public var act: String
            public var label: String
        }
        /// A refusal for a screen the agent's reader did not recognise (03.03 §9 "Send anyway"): its shape,
        /// without the screen's text, and the agent's version. Folded under "Details", nowhere else.
        public struct Details: Decodable, Equatable, Sendable {
            public var screenShape: String
            public var agentVersion: String?

            enum CodingKeys: String, CodingKey {
                case screenShape = "screen_shape"
                case agentVersion = "agent_version"
            }
        }
        public var bad: Bool
        public var head: String
        public var words: String
        public var acts: [Act]
        public var details: Details?
    }

    /// Send anyway pressed (03.03 §9): the page asks before anything is sent. `text` is the one sentence (the
    /// screen not checked, the text typed as is; for a draft in the terminal, added to it); the box answers with
    /// the act `anyway-go` or `anyway-cancel`.
    public struct Confirm: Decodable, Equatable, Sendable {
        public var text: String
    }

    /// Why Send is off, in one sentence (the page's tray line, which the box draws in its place):
    /// "Offline", "Sending the previous message…", "‹Agent›'s input box in the terminal has text you haven't sent".
    public struct Hint: Decodable, Equatable, Sendable {
        public var text: String
        /// The terminal is the way out (drawn as a warning, with the terminal's mark); else a quiet line.
        public var terminal: Bool
        /// Open terminal, when it helps and this device can open it.
        public var acts: [Status.Act]
    }

    public struct Attach: Decodable, Equatable, Sendable {
        /// "+" is offered (the conversation takes attachments).
        public var can: Bool
        /// Send was pressed during an upload: it goes when the upload finishes.
        public var queued: Bool
    }

    public struct Option: Decodable, Equatable, Sendable {
        public var value: String
        public var label: String
        /// The source's own line under the option, when it gives one.
        public var description: String?
    }

    /// The model or the effort as the page's chip has it.
    public struct Chip: Decodable, Equatable, Sendable {
        /// `model` or `effort`.
        public var cat: String
        public var label: String
        /// Asked, waiting for the agent to confirm.
        public var busy: Bool
        /// The last change was refused (the page says why above the box).
        public var failed: Bool
        /// Asked, the agent hasn't reported it yet.
        public var unconfirmed: Bool
        /// `menu` (choose among `options`: setting.set), `terminal` (the agent's own picker, `command`), `none`.
        public var action: String
        public var current: String?
        public var command: String?
        public var options: [Option]
        /// A choice also becomes the agent's default for new sessions: the page's words for it.
        public var note: String?
    }

    /// The context ring and its popover (the box draws both; the page reads the agent's breakdown).
    public struct Context: Decodable, Equatable, Sendable {
        public var percent: Int
        public var label: String
        /// The agent has a breakdown: the popover shows it under the reading.
        public var breakdown: Bool
        /// The page holds the popover open (`yahuiChat.composer.context(true)`): `detail` is filled.
        public var open: Bool
        /// "25% used" and "50k / 200k" (the report's own once it is read; "~" before a derived window).
        public var top: Top?
        /// The breakdown while the popover is open; nil without one.
        public var detail: Detail?

        public struct Top: Decodable, Equatable, Sendable {
            public var head: String
            public var amount: String?
        }

        public struct Detail: Decodable, Equatable, Sendable {
            /// `loading`, `ready`, `failed` (Try Again), `gone`.
            public var state: String
            /// The reading moved since the report: drawn dimmed, `update` says how to refresh it.
            public var stale: Bool
            /// "As of 5 min ago", "Estimated as of …".
            public var foot: String
            public var update: String?
            /// Why there is nothing to show (`failed`, `gone`).
            public var message: String?
            public var bar: Bar?
            public var rows: [Row]
            public var groups: [Group]
        }

        /// One segment per category in the context (counted, then free space and the buffer), and the rest of
        /// the window.
        public struct Bar: Decodable, Equatable, Sendable {
            public struct Segment: Decodable, Equatable, Sendable {
                public var kind: String
                public var tokens: Double
            }
            public var segs: [Segment]
            public var rest: Double
        }

        public struct Row: Decodable, Equatable, Sendable {
            /// Colour of the row's swatch (system_prompt, messages, …, free, autocompact_buffer, other).
            public var kind: String
            public var label: String
            public var tokens: String
            /// "12.5%", "—" for a deferred one.
            public var percent: String
            /// `counted`, `room` (free space, the buffer), `deferred` (outside the bar and the total).
            public var part: String
        }

        /// A detail list (memory files, skills, custom agents, MCP tools, deferred MCP tools), folded.
        public struct Group: Decodable, Equatable, Sendable {
            public struct Entry: Decodable, Equatable, Sendable {
                public var name: String
                public var source: String
                public var tokens: String
            }
            public var key: String
            public var head: String
            public var count: Int
            public var rows: [Entry]
        }
    }

    public struct Link: Decodable, Equatable, Sendable {
        public var url: String
        public var label: String
        public var kind: String?
    }

    /// `send`, `readonly` (this device only views), `disabled` (nothing can be sent; `placeholder` says why).
    public var mode: String
    public var reason: String
    public var agent: String
    /// The page's text and its revision: a new revision is a text the page set (the draft of a conversation, a
    /// delivered message cleared, a `/` command chosen, a change refused while it is on its way).
    public var text: String
    public var textRev: Int
    /// A new revision: the page asks the field to take the keyboard (a row of its `/` menu was tapped).
    public var focusRev: Int
    public var placeholder: String
    /// Typing is possible (not while a dialog is open, nor in another mode).
    public var editable: Bool
    /// Its own message is on its way or its result unknown: the text stays, read-only.
    public var locked: Bool
    public var asking: Bool
    public var moved: Bool
    public var send: Send
    public var status: Status?
    /// Why Send is off; nil while it is not, or while something else says why (its own send's status, a
    /// dialog's placeholder, a launch's card).
    public var hint: Hint?
    public var attach: Attach
    public var chips: [Chip]
    public var context: Context?
    public var links: [Link]
    /// The conversation's tasks: the button by the ring and its sheet (the page draws no work strip for the
    /// native box). Nil while there is none: no button.
    public var tasks: Tasks?
    /// Send anyway asked, waiting for the answer; nil: nothing asked.
    public var confirm: Confirm?

    /// Every task of the page's work strip (sub-agents, background agents and shells, monitors, workflows),
    /// in the source's order.
    public struct Tasks: Decodable, Equatable, Sendable {
        public struct Row: Decodable, Equatable, Sendable, Identifiable {
            public var id: String
            /// Its title, else the short name of the call that launched it.
            public var name: String
            /// `Task.kind` as the source gives it (`subagent`, `background_shell`, …), and in words.
            public var kind: String?
            public var kindLabel: String
            /// `Task.state`: pending, running, waiting, waiting_background, no_follow_up, completed, failed, stopped,
            /// interrupted, or a word this app does not know (running).
            public var state: String?
            /// It has ended (the Finished section).
            public var done: Bool
            /// When a running one started (ISO 8601): its time is counted from it.
            public var since: String?
            /// A finished one's duration in words ("2m 05s").
            public var duration: String?
            /// The sub-agent conversation it opens (`child_conversation`); nil: the row only says what it is.
            public var child: String?
        }
        /// How many run (the button's number); finished ones and those with no follow-up are not counted.
        public var running: Int
        public var rows: [Row]
    }

    /// Before the page has said anything: nothing can be typed or sent.
    public static let initial = ComposerBox(
        mode: "disabled", reason: "", agent: "", text: "", textRev: 0, focusRev: 0, placeholder: "", editable: false, locked: false,
        asking: false, moved: false,
        send: Send(kind: "send", busy: false, halting: false, uploading: false, progress: 0, enabled: false, label: "Send"),
        status: nil, hint: nil, attach: Attach(can: false, queued: false), chips: [], context: nil, links: [])

    public static func decode(_ json: String) -> ComposerBox? {
        try? JSONDecoder().decode(ComposerBox.self, from: Data(json.utf8))
    }

    // MARK: - What the box draws

    /// The question the box puts before sending anyway (nil: none, or a device that only views).
    public var anywayQuestion: String? { readOnly ? nil : confirm?.text }

    /// A refusal's Details as the box shows them, selectable to copy: the screen's shape, then the agent and its
    /// version as given.
    public func detailsText(_ d: Status.Details) -> String {
        guard let v = d.agentVersion, !v.isEmpty else { return d.screenShape }
        return d.screenShape + "\n" + (agent.isEmpty ? v : "\(agent) \(v)")
    }

    /// This device only views the conversation: the box is the reason, nothing else.
    public var readOnly: Bool { mode == "readonly" }

    /// The line next to the box saying why Send is off: the page's hint, else the arrow's own reason while it
    /// is off and no status line says what became of a send.
    public var hintLine: Hint? {
        if let hint { return hint }
        guard mode == "send", status == nil, !control.enabled, let w = send.why, !w.isEmpty else { return nil }
        return Hint(text: w, terminal: false, acts: [])
    }

    /// The context ring can be pressed: whenever it is drawn (there is a reading), with or without the agent's
    /// breakdown; the popover shows what there is.
    public var ringEnabled: Bool { !readOnly && context != nil }

    /// The field takes edits (a change while locked is put back: the page's text stays).
    public var fieldEditable: Bool { mode == "send" && editable && !locked }

    /// The send button: what it shows, whether it can be pressed, and what VoiceOver calls it.
    public struct Control: Equatable, Sendable {
        public enum Look: Equatable, Sendable {
            case send, stop, sending, stopping
            /// An upload's progress (0…1) around the arrow: a press queues the send.
            case uploading(Double)
        }
        public var look: Look
        public var enabled: Bool
        public var label: String
    }

    public var control: Control {
        if send.kind == "stop" { return Control(look: send.halting ? .stopping : .stop, enabled: send.enabled, label: send.label) }
        if send.busy { return Control(look: .sending, enabled: false, label: send.label) }
        if send.uploading { return Control(look: .uploading(Double(min(max(send.progress, 0), 100)) / 100), enabled: send.enabled, label: send.label) }
        return Control(look: .send, enabled: send.enabled, label: send.label)
    }

    /// The capsule: the model, then the effort in the secondary colour (Claude's "Opus 5.5  Medium").
    public struct Capsule: Equatable, Sendable {
        public var model: String?
        public var effort: String?
        /// A change is waiting for the agent.
        public var busy: Bool
        /// A change was asked and isn't confirmed yet ("~" before it).
        public var unconfirmed: Bool
        /// The last change was refused.
        public var failed: Bool
        /// It opens the sheet: something in it can be chosen now.
        public var enabled: Bool
    }

    public func chip(_ cat: String) -> Chip? { chips.first { $0.cat == cat } }

    /// Nil while neither the model nor the effort is known.
    public var capsule: Capsule? {
        let m = chip("model"), e = chip("effort")
        guard m != nil || e != nil else { return nil }
        let all = [m, e].compactMap { $0 }
        let busy = all.contains { $0.busy }
        return Capsule(model: m?.label, effort: e?.label, busy: busy, unconfirmed: all.contains { $0.unconfirmed },
                       failed: all.contains { $0.failed }, enabled: !busy && all.contains { $0.action != "none" })
    }

    // MARK: - The sheet ("Select model")

    /// A row of the sheet's model list, or of the effort list.
    public struct Row: Equatable, Sendable, Identifiable {
        public var value: String
        public var label: String
        /// Only the source's description (none is made up here).
        public var detail: String?
        public var checked: Bool
        public var id: String { value }
    }

    /// What a setting's part of the sheet is.
    public enum Choice: Equatable, Sendable {
        /// Its options, the current one checked (a choice is `setting.set`).
        case options([Row])
        /// The agent's own picker: the row types its command in the terminal.
        case terminal(current: String)
        /// Nothing can be chosen now: the current value only.
        case fixed(current: String)
    }

    public func choice(_ cat: String) -> Choice? {
        guard let c = chip(cat) else { return nil }
        switch c.action {
        case "menu" where !c.options.isEmpty:
            return .options(c.options.map { Row(value: $0.value, label: $0.label, detail: $0.description, checked: $0.value == c.current) })
        case "terminal": return .terminal(current: c.label)
        default: return .fixed(current: c.label)
        }
    }

    /// The effort row's value ("Medium").
    public var effortValue: String? { chip("effort")?.label }
}

/// Keeps the field and the page's text in step. The field is the user's while
/// they type; the page's text replaces it only when the page set a new one
/// (`textRev`), so an older state arriving during typing never undoes
/// keystrokes. `epoch` is the page's load: a page loaded again counts its
/// revisions from 0.
public struct ComposerTextSync: Equatable, Sendable {
    private var epoch = -1
    private var rev = -1
    private var focus = 0
    /// The text the field and the page last agreed on (told to it, or taken from it).
    private var told: String?

    public init() {}

    /// What a state from the page does to the field.
    public struct Take: Equatable, Sendable {
        /// The text to put in the field (nil: keep the field's).
        public var text: String?
        /// The field takes the keyboard.
        public var focus: Bool
    }

    /// What an edit of the field does.
    public struct Edit: Equatable, Sendable {
        /// What to tell the page (nil: nothing new).
        public var report: String?
        /// What the field shows.
        public var field: String
    }

    /// A state from the page.
    public mutating func take(_ s: ComposerBox, epoch e: Int) -> Take {
        if e != epoch {
            // A page (re)loaded: its text is the conversation's draft; its focus requests count from here.
            epoch = e; rev = s.textRev; focus = s.focusRev; told = s.text
            return Take(text: s.text, focus: false)
        }
        var out = Take(text: nil, focus: false)
        if s.textRev != rev { rev = s.textRev; told = s.text; out.text = s.text }
        if s.focusRev > focus { focus = s.focusRev; out.focus = true }
        return out
    }

    /// The field changed to `new` (typing, or the text put there); while the box takes no edits the field shows
    /// the page's text again.
    public mutating func edit(_ new: String, state s: ComposerBox) -> Edit {
        guard s.fieldEditable else { return Edit(report: nil, field: s.text) }
        if new == told { return Edit(report: nil, field: new) }
        told = new
        return Edit(report: new, field: new)
    }
}

extension ComposerBox.Context.Detail {
    /// The category rows in their three blocks, in order, empty blocks left out: the counted ones, the room
    /// (free space, the buffer), the deferred ones.
    public var sections: [[ComposerBox.Context.Row]] {
        ["counted", "room", "deferred"].map { p in rows.filter { $0.part == p } }.filter { !$0.isEmpty }
    }
}

/// The box's vertical rhythm. The buttons are drawn 40 pt in 44 pt targets, `controlsBottom` above the
/// box's edge, so the visible space under them is `edge`. The message keeps the same `edge` above its
/// first line and above the buttons below its last line, at one line and at eight alike (the box grows
/// by the lines alone).
public enum ComposerMetrics {
    public static let buttonDrawn = 40.0
    public static let buttonTarget = 44.0
    public static let controlsBottom = 10.0
    /// The part of a button's target that draws nothing, above and below it.
    public static var buttonSlack: Double { (buttonTarget - buttonDrawn) / 2 }
    /// The visible space between the buttons' bottom and the box's edge.
    public static var edge: Double { controlsBottom + buttonSlack }
    /// Padding above the message: its first line sits `edge` below the box's top (or the line over it).
    public static var fieldTop: Double { edge }
    /// Padding under the message: with the buttons' slack, `edge` between its last line and the buttons.
    public static var fieldBottom: Double { edge - buttonSlack }
    /// The message's height at `lines` lines of `lineHeight`, its padding included.
    public static func fieldHeight(lines: Int, lineHeight: Double) -> Double {
        fieldTop + Double(max(lines, 1)) * lineHeight + fieldBottom
    }
}

extension ComposerBox {
    /// The tasks button's number: how many tasks run; nil (no button) while there is no task at all.
    public var tasksButton: Int? {
        guard let t = tasks, !t.rows.isEmpty else { return nil }
        return t.running
    }
}

extension ComposerBox.Tasks {
    /// The finished ones are shown this many at a time (Load more adds as many again).
    public static let pageSize = 20
    /// No task (the sheet left up after the last one went).
    public static let empty = ComposerBox.Tasks(running: 0, rows: [])

    /// The Running section: in the source's order.
    public var runningRows: [Row] { rows.filter { !$0.done && !$0.quiet } }
    /// The No Further Messages section: in the source's order.
    public var quietRows: [Row] { rows.filter(\.quiet) }
    /// The Finished section: the latest first.
    public var finishedRows: [Row] { rows.filter(\.done).reversed() }
    /// The first `shown` finished ones, and whether there are more (Load more).
    public func finished(shown: Int) -> (rows: [Row], more: Bool) {
        let all = finishedRows
        return (Array(all.prefix(max(shown, 0))), all.count > shown)
    }
}

extension ComposerBox.Tasks.Row {
    /// A sub-agent's row opens its conversation in the sheet; a command's or a shell's only says what it is.
    public var opensConversation: Bool { child != nil }

    /// No follow-up (`no_follow_up`): it waited on its own background work and has said nothing since; it may
    /// have ended. Neither running nor finished.
    public var quiet: Bool { !done && state == "no_follow_up" }

    /// The row's mark, by its kind (never by the agent).
    public var symbol: String {
        switch kind {
        case "subagent", "background_agent": "diamond"
        case "background_shell": "apple.terminal"
        case "monitor": "waveform.path.ecg"
        case "workflow": "point.3.connected.trianglepath.dotted"
        default: "circle.dashed"
        }
    }

    /// Its state in words where the section alone does not say it (running says nothing more).
    public var stateText: String? {
        switch state {
        case "pending": "Starting"
        case "waiting": "Waiting for you"
        case "waiting_background": "Waiting on background work"
        case "completed": "Done"
        case "failed": "Failed"
        case "stopped": "Stopped"
        case "interrupted": "Interrupted"
        default: nil
        }
    }

    /// The line under its name: its kind, its state where it says more, then how long it has run (running,
    /// counted to `now`) or how long it ran ("Background shell · 2m 05s", "Sub-agent · Failed · 40s").
    public func detail(now: Date) -> String {
        var parts = [kindLabel]
        if let s = stateText { parts.append(s) }
        if done { if let d = duration { parts.append(d) } }
        else if quiet {}
        else if let since, let start = Self.date(since) { parts.append(Self.duration(ms: max(0, now.timeIntervalSince(start) * 1000))) }
        return parts.joined(separator: " · ")
    }

    /// As the page words a duration (projection.js `fmtDur`): "<1s", "42s", "3m 05s", "23h 51m", "3d 4h".
    public static func duration(ms: Double) -> String {
        if ms < 1000 { return "<1s" }
        let s = Int((ms / 1000).rounded())
        if s < 60 { return "\(s)s" }
        let m = s / 60, r = s % 60
        if m < 60 { return "\(m)m " + (r < 10 ? "0" : "") + "\(r)s" }
        let h = m / 60, mm = m % 60
        if h < 24 { return "\(h)h " + (mm < 10 ? "0" : "") + "\(mm)m" }
        return "\(h / 24)d \(h % 24)h"
    }

    static func date(_ s: String) -> Date? {
        let f = ISO8601DateFormatter()
        f.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        if let d = f.date(from: s) { return d }
        f.formatOptions = [.withInternetDateTime]
        return f.date(from: s)
    }
}
