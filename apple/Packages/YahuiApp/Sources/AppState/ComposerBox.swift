import Foundation

/// The native message box under the chat page (the iPhone's pane and the iPad's chat plate). The page keeps the composer's rules (the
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
            /// `false`: drawn, not pressable (Check session while its capability is in `unavailable` or a check
            /// runs; the hint's `note` says why); absent: pressable.
            public var enabled: Bool? = nil
            /// The button can be pressed.
            public var on: Bool { enabled != false }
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
        /// Check session (off while its capability is in `unavailable`), Open terminal when it helps and this
        /// device can open it, Unblock, Send anyway.
        public var acts: [Status.Act]
        /// One line before the acts: why Check session is off, in the page's words, else what the last check
        /// said when it bound nothing; nil: none.
        public var note: String? = nil
    }

    public struct Attach: Decodable, Equatable, Sendable {
        /// "+" is offered (the conversation takes attachments).
        public var can: Bool
        /// Send was pressed during an upload: it goes when the upload finishes.
        public var queued: Bool
        /// "+" is drawn off in its place: the agent is ready and its conversation, which may take attachments, comes
        /// with the first message (the controls beside it stay where they are when it binds).
        public var waits = false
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

    /// One window of the session's own rate limits (`RateLimitWindow`, 03.03 §7.2), as the page passes it.
    public struct RateLimit: Decodable, Equatable, Sendable {
        public var info: RateLimitWindowInfo

        enum CodingKeys: String, CodingKey {
            case window
            case usedPercent = "used_percent"
            case resetsAt = "resets_at"
            case observedAt = "observed_at"
            case group
            case groupName = "group_name"
            case periodS = "period_s"
        }

        public init(from decoder: any Decoder) throws {
            let c = try decoder.container(keyedBy: CodingKeys.self)
            info = RateLimitWindowInfo(window: try c.decodeIfPresent(String.self, forKey: .window) ?? "",
                                       usedPercent: try c.decodeIfPresent(Double.self, forKey: .usedPercent),
                                       resetsAt: UsageMeters.date(try c.decodeIfPresent(String.self, forKey: .resetsAt)),
                                       observedAt: UsageMeters.date(try c.decodeIfPresent(String.self, forKey: .observedAt)),
                                       group: try c.decodeIfPresent(String.self, forKey: .group),
                                       groupName: try c.decodeIfPresent(String.self, forKey: .groupName),
                                       period: try c.decodeIfPresent(Double.self, forKey: .periodS))
        }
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
    /// The session's own rate limits (`info.rate_limits`): account level, so drawn only in the ring's popover, under
    /// Account Usage as this session's (`AccountUsageRules.pane`). Nil or empty: the session carries none.
    public var rateLimits: [RateLimit]?
    public var links: [Link]
    /// The conversation's tasks: the button by the ring and its sheet (the page draws no work strip for the
    /// native box). Nil while there is none: no button.
    public var tasks: Tasks?
    /// Send anyway asked, waiting for the answer; nil: nothing asked.
    public var confirm: Confirm?
    /// The `/` list over the box while the draft is a command word being typed (commands.js `menu`); nil: closed.
    /// Only ZeroKit's composer gives it: the chat page draws its own list.
    public var commands: Commands?
    /// A command in the box that will do what the chat cannot show (commands.js `warning`): drawn as the hint is,
    /// above the message. Only ZeroKit's composer gives it: the chat page draws its own.
    public var warning: Hint?

    /// The `/` list: its rows, or what it says instead.
    public struct Commands: Decodable, Equatable, Sendable {
        public struct Row: Decodable, Equatable, Sendable, Identifiable {
            /// The command as typed (`/compact`, `$skill`); choosing the row puts it in the box.
            public var text: String
            /// The match in the name after its sigil, in characters (`at` -1: none marked).
            public var at: Int
            public var len: Int
            /// What it takes after it (`argument_hint`).
            public var hint: String?
            public var description: String?
            /// `new session` (it moves the agent to another session), `terminal` (answered in the terminal); nil.
            public var tag: String?
            /// A skill rather than a command.
            public var skill: Bool
            public var id: String { text }

            /// The command's sigil, the name before the match, the match and the rest (the match empty: none).
            public var parts: (lead: String, match: String, rest: String) {
                let sigil = String(text.prefix(1)), name = Array(text.dropFirst())
                guard at >= 0, len > 0, at + len <= name.count else { return (text, "", "") }
                return (sigil + String(name[..<at]), String(name[at..<(at + len)]), String(name[(at + len)...]))
            }

            /// The line under the name: what it takes, then what it does.
            public var detail: String? {
                let s = [hint, description].compactMap { $0 }.joined(separator: " · ")
                return s.isEmpty ? nil : s
            }
        }
        /// `rows`, `loading` (the agent's commands not answered yet), `unlisted` (it lists none), `empty` (none match).
        public var state: String
        public var text: String?
        public var rows: [Row]
    }

    /// Every task of the page's work strip (sub-agents, background agents and shells, a sub-agent's shells
    /// too, monitors, workflows), in the strip's order, each naming the row it is drawn beneath as the page
    /// nests it (`sections`).
    public struct Tasks: Decodable, Equatable, Sendable {
        public struct Row: Decodable, Equatable, Sendable, Identifiable {
            public var id: String
            /// Its title, else the short name of the call that launched it.
            public var name: String
            /// `Task.kind` as the source gives it (`subagent`, `background_shell`, …), and in words.
            public var kind: String?
            public var kindLabel: String
            /// `Task.state`, the protocol's word, for its words only (`stateText`).
            public var state: String?
            /// The group the page puts its state in (`group`: `running`, `waiting` or `done`), read as `group`: it
            /// decides whether it is counted, its time, and at the top level its section.
            var sentGroup: String?
            /// When a running one started (ISO 8601): its time is counted from it.
            public var since: String?
            /// A finished one's duration in words ("2m 05s"); nil when the source gave none.
            public var duration: String?
            /// The sub-agent conversation it opens (`child_conversation`); nil: the row only says what it is.
            public var child: String?
            /// The id of the row it is drawn beneath, as the page nests it (the strip's rule, applied by the
            /// page), a row sent before it; nil: drawn at the top level.
            public var parent: String?
            /// The backend dismisses it (a finished one; it takes the finished rows beneath it). Absent: the backend
            /// has no such action, and the sheet offers none.
            var sentDismissable: Bool?
            /// The backend brings the call that launched it into view. Absent: not offered.
            var sentJump: Bool?

            enum CodingKeys: String, CodingKey {
                case id, name, kind, kindLabel, state, sentGroup = "group", since, duration, child, parent
                case sentDismissable = "dismissable", sentJump = "jump"
            }
        }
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

    /// The context ring is drawn and opens its popover: with a context reading (with or without the agent's
    /// breakdown), or without one when the pane has account usage to show (`accountUsage`:
    /// `PaneAccountUsage.hasContent`): then drawn empty, the popover saying there is no reading yet. Never on a
    /// device that only views.
    public func ringOffered(accountUsage: Bool) -> Bool { !readOnly && (context != nil || accountUsage) }

    /// The session's own rate limits (`rateLimits`); empty: none.
    public var sessionWindows: [RateLimitWindowInfo] { (rateLimits ?? []).map(\.info) }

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
        /// The model's or the effort's value, as the page's chip has it.
        public struct Value: Equatable, Sendable {
            /// The whole value; the box cuts it where it is drawn.
            public var label: String
            /// Asked, the agent hasn't reported it yet: "~" before it, outside the part that is cut.
            public var unconfirmed: Bool
            public var cut: Cut
        }

        /// The end of a value that gives way (an ellipsis in its place) when the capsule has no room for all of
        /// it, by the setting's category as the page's chips cut theirs: a model's start, since its end tells two
        /// models of one provider apart ("…/name-a", "…/name-b"); an effort's end.
        public enum Cut: Equatable, Sendable {
            case start, end

            public init(category: String) { self = category == "model" ? .start : .end }
        }

        public var model: Value?
        public var effort: Value?
        /// A change is waiting for the agent.
        public var busy: Bool
        /// The last change was refused.
        public var failed: Bool
        /// It opens the sheet: something in it can be chosen now.
        public var enabled: Bool

        /// The values whole ("Opus 5.5, Medium"): what VoiceOver and the large content viewer say.
        public var spoken: String { [model, effort].compactMap { $0?.label }.joined(separator: ", ") }

        /// A form of the capsule's text: the values it shows. The last form (`cut`) is cut to the room it is given.
        public struct Form: Equatable, Sendable {
            public var model: Value?
            public var effort: Value?
            public var cut: Bool
        }

        /// What the capsule shows, widest first: the model and the effort whole; the model without its broad word
        /// (`ModelNameForms.short`) and the effort; that model alone; last, that model cut at its `cut` end (the
        /// effort cut instead when there is no model). A form the one before it already is, is left out.
        public var forms: [Form] {
            let short = model.map { m in ModelNameForms.short(m.label).map { Value(label: $0, unconfirmed: m.unconfirmed, cut: m.cut) } ?? m }
            var out = [Form(model: model, effort: effort, cut: false)]
            if short != model { out.append(Form(model: short, effort: effort, cut: false)) }
            if short != nil, effort != nil { out.append(Form(model: short, effort: nil, cut: false)) }
            out.append(Form(model: short, effort: short == nil ? effort : nil, cut: true))
            return out
        }

        /// The form shown in `room` points, `width` giving each form's width whole: the first that fits, else the
        /// last, cut.
        public func form(in room: Double, width: (Form) -> Double) -> Form {
            forms.first { !$0.cut && width($0) <= room } ?? forms[forms.count - 1]
        }
    }

    public func chip(_ cat: String) -> Chip? { chips.first { $0.cat == cat } }

    /// Nil while neither the model nor the effort is known.
    public var capsule: Capsule? {
        let m = chip("model"), e = chip("effort")
        guard m != nil || e != nil else { return nil }
        let all = [m, e].compactMap { $0 }
        let busy = all.contains { $0.busy }
        func value(_ c: Chip?) -> Capsule.Value? { c.map { .init(label: $0.label, unconfirmed: $0.unconfirmed, cut: .init(category: $0.cat)) } }
        return Capsule(model: value(m), effort: value(e), busy: busy,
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
    /// The box's own margins around its glass: at each side, and under it.
    public static let sideInset = 10.0
    public static let bottomInset = 6.0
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
    /// The tasks button's number: how many tasks run (`Tasks.runningCount`); nil (no button) while none runs, as
    /// when every task listed has finished.
    public var tasksButton: Int? {
        guard let n = tasks?.runningCount, n > 0 else { return nil }
        return n
    }
}

extension ComposerBox.Tasks {
    /// The finished ones are shown this many at a time (Load more adds as many again).
    public static let pageSize = 20
    /// No task (the sheet left up after the last one went).
    public static let empty = ComposerBox.Tasks(rows: [])

    /// How many run: the rows whose own group is running, wherever the sheet draws them.
    public var runningCount: Int { rows.filter { $0.group == .running }.count }

    /// The sheet's one action on every finished row: `all` when every row can be dismissed (Dismiss All), else
    /// `completed` (Dismiss Completed); nil when no row can be.
    public enum DismissFinished: Equatable, Sendable { case completed, all }

    public var dismissFinished: DismissFinished? {
        let n = rows.filter(\.dismissable).count
        return n == 0 ? nil : n == rows.count ? .all : .completed
    }

    /// A row where the sheet draws it: `depth`, how many levels beneath a top-level row (0: at the top level).
    public struct Placed: Equatable, Sendable, Identifiable {
        public var row: Row
        public var depth: Int
        public var id: String { row.id }
    }

    /// The sheet's sections, each row in the place it is drawn (`sections`).
    public struct Sections: Equatable, Sendable {
        /// Running: in the order the page sent.
        public var running: [Placed]
        /// Waiting on Background Work: in the order the page sent.
        public var waiting: [Placed]
        /// Finished, the latest first: each entry a row at the top level, then the rows beneath it.
        public var finished: [[Placed]]

        /// How many rows the Finished section holds, beneath ones included.
        public var finishedCount: Int { finished.reduce(0) { $0 + $1.count } }

        /// The first `shown` finished entries' rows, and whether there are more (Load more). A row and the rows
        /// beneath it count as one.
        public func finished(shown: Int) -> (rows: [Placed], more: Bool) {
            (Array(finished.prefix(max(shown, 0)).joined()), finished.count > shown)
        }
    }

    /// The sheet's sections (03.03 §7.1). The page has nested the rows by the strip's rule (`parent`) and sends
    /// them in the strip's order, a row before the rows beneath it, so no rule is applied here: a row whose
    /// `parent` names a row sent before it is drawn directly beneath that row, one level deeper, in that row's
    /// section, the rows beneath a row in the order sent; any other row (no `parent`, or one naming no earlier
    /// row: not listed, the row itself, a later row) is drawn at the top level, in the section of its own group.
    /// So every row sent is drawn once. Counting is not this: `runningCount` goes by each row's own group.
    public var sections: Sections {
        // Where each row goes, in one pass: beneath the row its `parent` names when that row came earlier.
        var seen: [String: Int] = [:], under: [Int: [Int]] = [:], tops: [Int] = []
        for (i, r) in rows.enumerated() {
            if let p = r.parent, let j = seen[p] { under[j, default: []].append(i) } else { tops.append(i) }
            seen[r.id] = i
        }
        // A row and the rows beneath it (each sent after it).
        func entry(_ i: Int, _ depth: Int) -> [Placed] {
            [Placed(row: rows[i], depth: depth)] + (under[i] ?? []).flatMap { entry($0, depth + 1) }
        }
        var s = Sections(running: [], waiting: [], finished: [])
        for i in tops {
            let e = entry(i, 0)
            switch rows[i].group {
            case .running: s.running += e
            case .waitingBackground: s.waiting += e
            case .finished: s.finished.append(e)
            }
        }
        s.finished.reverse()
        return s
    }
}

extension ComposerBox.Tasks.Row {
    /// A sub-agent's row opens its conversation in the sheet; a command's or a shell's only says what it is.
    public var opensConversation: Bool { child != nil }

    /// The sheet offers to dismiss it (`dismissable`).
    public var dismissable: Bool { sentDismissable == true }

    /// The sheet offers to show the call that launched it in the conversation (`jump`).
    public var jumps: Bool { sentJump == true }

    /// The three groups of task states (03.03 §7.1).
    public enum Group: Equatable, Sendable {
        /// Counted (the tasks button's number); its time is counted from its start.
        case running
        /// A sub-agent waiting on background work it started: not counted (that work is listed and counted as
        /// tasks of its own).
        case waitingBackground
        case finished
    }

    /// Its group, as the page sends it (`group`, projection.js `taskGroup`): the page is the one place the states
    /// are grouped, so this app keeps no list of state words for it. `done` is finished, `waiting` waits on
    /// background work; anything else, or none, runs.
    public var group: Group {
        switch sentGroup {
        case "done": .finished
        case "waiting": .waitingBackground
        default: .running
        }
    }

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

    /// Its state in words where its section does not say it; a word this app does not know, as given (03.03 §10).
    public var stateText: String? {
        switch state {
        case "pending": "Starting"
        case "waiting": "Waiting for you"
        case "unknown": "State unknown"
        case "completed": "Done"
        case "failed": "Failed"
        case "stopped": "Stopped"
        case "interrupted": "Interrupted"
        case "ended": "Result unknown"
        // Running, and Waiting on Background Work: the section says it.
        case "running", "waiting_background": nil
        default: state
        }
    }

    /// When a running one started: its time is counted from it. Nil in the other groups (no time is counted
    /// for them), and when the start is not known.
    public var runningSince: Date? {
        guard group == .running, let since else { return nil }
        return Self.date(since)
    }

    /// The line under its name: its kind, its state where its section does not say it, then how long it has
    /// run (running, counted to `now`) or how long it ran (finished, when the source gave its duration)
    /// ("Background shell · 2m 05s", "Sub-agent · Failed · 40s").
    public func detail(now: Date) -> String {
        var parts = [kindLabel]
        if let s = stateText { parts.append(s) }
        if let start = runningSince { parts.append(Self.duration(ms: max(0, now.timeIntervalSince(start) * 1000))) }
        else if group == .finished, let duration { parts.append(duration) }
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
