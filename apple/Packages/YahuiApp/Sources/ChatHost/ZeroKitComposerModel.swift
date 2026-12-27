import AppState
import Foundation
import Observation
import UniformTypeIdentifiers

/// A JSON value, or null.
private func nul(_ v: Any?) -> Any { v ?? NSNull() }

/// What the composer asks of its conversation (`ChatSession`), its attachments included.
@MainActor public protocol ZeroKitComposerSession: ZeroKitAttachmentSession {
    func send(_ text: String, attachments: [String], force: Bool) async -> SendReceipt
    func stop() async -> (receipt: String, reason: String?, message: String?)
    func setSetting(category: String, value: String) async -> (receipt: String, reason: String?, message: String?, resultJSON: String?)
    func verifySession() async -> (commandId: String?, receipt: String, reason: String?, message: String?, resultJSON: String?)
    func check(_ id: String) async
    func resolve(_ id: String) async -> String?
    func retry(_ id: String) async -> (receipt: String, reason: String?, message: String?, commandId: String?)
    func dismiss(_ id: String)
    /// A content's bytes (the context breakdown's).
    func readContent(id: String, version: String, size: UInt64, offset: UInt64, maxBytes: UInt64) async throws
        -> (text: String?, data: Data, nextOffset: UInt64, eof: Bool, size: UInt64)
}

extension ChatSession: ZeroKitComposerSession {}

/// The message box's one primary button: Stop while the box holds no text and no attachment and Stop can be sent
/// (`canInterrupt`; the activity never decides it: the box clears at the click, so a send to a working agent keeps
/// Stop); otherwise Send, off while there is nothing it can send, and waiting while its own send waits for its
/// receipt. A send while the agent works is an ordinary send: how the agent takes it (queued, steered) is the
/// conversation's.
public struct ComposerPrimaryButton: Equatable, Sendable {
    public enum Kind: String, Sendable { case send, stop }
    public var kind: Kind
    public var enabled: Bool

    public init(kind: Kind, enabled: Bool) {
        self.kind = kind
        self.enabled = enabled
    }

    /// The box's last send as Stop sees it: whether Stop could be sent at its click, and its command once its receipt
    /// names it.
    public struct OwnSend: Equatable, Sendable {
        public var stop: Bool
        public var command: String?

        public init(stop: Bool, command: String? = nil) {
            self.stop = stop
            self.command = command
        }
    }

    /// Stop can be sent from a box with a conversation and a composer that sends: `agent.interrupt` available; or, as
    /// at the click, while the terminal's write gate is held for the box's own send (`agent.interrupt` unavailable for
    /// `input_busy`, before its receipt or with its command in `gate_command`). The gate turns every intent off for
    /// the moment of the delivery only; the agent works on meanwhile.
    public static func canInterrupt(_ b: ZeroKitSend.Box, caps: ZeroKitChatTimeline.CapabilitiesState, own: OwnSend?) -> Bool {
        guard b.hasSession, b.composer.mode == "send" else { return false }
        if caps.canStop { return true }
        guard let own, own.stop, caps.unavailable["agent.interrupt"] == "input_busy" else { return false }
        return b.busy || (own.command != nil && caps.gateCommand == own.command)
    }

    /// The button of a box as it is (the Mac's box and the touch box draw it): `of` with Stop by `canInterrupt`.
    public static func of(_ b: ZeroKitSend.Box, caps: ZeroKitChatTimeline.CapabilitiesState, failedFile: Bool,
                          own: OwnSend?) -> ComposerPrimaryButton {
        of(mode: b.composer.mode, canSend: ZeroKitSend.takes(b), canInterrupt: canInterrupt(b, caps: caps, own: own),
           hasText: !b.text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty, hasFiles: b.hasFiles,
           failedFile: failedFile, ownSend: b.busy, dialogOpen: b.dialogOpen)
    }

    /// - Parameters:
    ///   - mode: the composer's mode (`send`, `readonly`, …).
    ///   - canSend: the composer takes a message now.
    ///   - canInterrupt: Stop can be sent.
    ///   - hasText: the draft holds more than white space.
    ///   - hasFiles: the draft has attachments, whatever their state.
    ///   - failedFile: one of them failed.
    ///   - ownSend: its own send waits for its receipt.
    ///   - dialogOpen: a dialog of the agent waits for an answer.
    public static func of(mode: String, canSend: Bool, canInterrupt: Bool, hasText: Bool, hasFiles: Bool,
                          failedFile: Bool, ownSend: Bool, dialogOpen: Bool) -> ComposerPrimaryButton {
        let stop = !hasText && !hasFiles && canInterrupt
        let enabled: Bool
        if mode != "send" { enabled = false }
        else if stop { enabled = true }
        else if ownSend || dialogOpen { enabled = false }
        else { enabled = canSend && (hasText || hasFiles) && !failedFile }
        return ComposerPrimaryButton(kind: stop ? .stop : .send, enabled: enabled)
    }
}

/// The composer of a ZeroKit chat, without any view: the draft, what Send does in each state of the conversation,
/// Stop, its own send until its receipt (`ZeroKitPromptSend`; the conversation draws it), the send gate and Send
/// anyway, the model and effort, the context reading, the draft's attachments and a send that waits for their uploads, the `/` list. The same rules as the
/// chat page's composer (chat.js `sendState`, `statusLine`, `sendHint`, `send`, `setAttachments`, `nativeState`;
/// commands.js `menu`, `warning`); `boxState()` is what the touch message box draws (`ComposerBox`), field for
/// field as the page gives it, with the `/` list and its warning line, which the page draws itself.
@MainActor @Observable public final class ZeroKitComposerModel {
    /// A send refused: its reason and message, whether it may be sent anyway, what an unrecognised screen looked like.
    public struct Refusal: Equatable, Sendable {
        public var reason: String?
        public var message: String?
        public var overridable: Bool
        public var diagnosis: ScreenDiagnosisValue?
    }

    /// A model or effort asked for.
    public struct SettingAsk: Equatable, Sendable {
        public var category: String
        public var value: String
    }

    public private(set) var header = ZeroKitChatTimeline.HeaderState()
    public private(set) var outbox: [OutboxEntryValue] = []
    public private(set) var composer = ComposerState(mode: "send", canSend: false)
    public private(set) var catalog: ZeroKitCommandCatalog?
    public private(set) var draft = ""
    /// Its own send waits for its receipt: only Send waits (the box stays editable; its bubble is in the conversation).
    public private(set) var sending = false
    /// Its own send refused and given back into the box ("Not sent" with what can be done), until dismissed or sent
    /// again.
    public private(set) var receipt: Refusal?
    /// Send anyway asked: what goes and the one sentence of the question; nil: nothing asked.
    public private(set) var anyway: ZeroKitAnywayAsk?
    public private(set) var settingBusy: SettingAsk?
    public private(set) var settingFailed: String?
    public private(set) var settingUnconfirmed: SettingAsk?
    public private(set) var verifyBusy = false
    /// What the last session check said when it bound nothing.
    public private(set) var verifyNote: String?
    /// The context ring's popover is shown.
    public private(set) var contextOpen = false
    /// This device can open the pane's terminal.
    public var canOpenTerminal = true
    /// This device only views the conversation (the source lists no override for it either).
    public var readOnly = false
    /// The machine's home folder: memory files under it are named from "~".
    public var home: String?
    /// The time now ("As of 5 min ago").
    @ObservationIgnored public var now: () -> Date = { Date() }
    /// The keys of this conversation's finished tasks the user dismissed (`ZeroKitTaskDismissal.key`): they leave
    /// the tasks. Read through an observation, so a dismissal anywhere updates the box.
    @ObservationIgnored public var dismissedOf: (() -> [String])? { didSet { watchDismissed() } }
    /// The pane's launch while the agent starts: a message sent now waits for it (`onHold`) instead of being sent.
    public var launch: ZeroKitLaunch? {
        didSet {
            launchHold.see(launch: launch, header: header)
            if launch != oldValue { publish() }
        }
    }
    /// The launch the chips and the attach control stand on (`ZeroKitLaunchHold`).
    @ObservationIgnored private var launchHold = ZeroKitLaunchHold()
    var chipLaunch: ZeroKitLaunch? { launchHold.standing(launch) }
    /// Takes a message to wait for the launch or the sign-in; false when nothing holds it.
    @ObservationIgnored public var onHold: ((String, ZeroKitHeldMessage.Until) -> Bool)?
    /// The text sent anyway to the launch (`launch.send` with `force`); false when it was not taken.
    @ObservationIgnored public var onLaunchAnyway: ((String) -> Bool)?
    /// A held message sent (`force`: anyway, confirmed).
    @ObservationIgnored public var onSendHeld: ((String, Bool) -> Void)?
    /// The short name of the call that launched a task (`launched_by`), for a task without a title.
    @ObservationIgnored public var launchName: ((String) -> String?)?
    /// A sub-agent row of the tasks sheet: its conversation, its name and its state, to be shown.
    @ObservationIgnored public var onOpenTask: ((_ conversationId: String, _ title: String, _ state: String?) -> Void)?
    /// Finished tasks dismissed from the tasks sheet, by their dismissal keys.
    @ObservationIgnored public var onDismissTasks: (([String]) -> Void)?
    /// The call that launched a task (by id) brought into view; `taskJumps`: whether the conversation has it loaded.
    @ObservationIgnored public var onJumpToTask: ((String) -> Void)?
    @ObservationIgnored public var taskJumps: ((String) -> Bool)?
    /// The state of the sub-agent being shown changed.
    @ObservationIgnored public var onTaskState: ((_ conversationId: String, _ state: String?) -> Void)?

    @ObservationIgnored public weak var session: (any ZeroKitComposerSession)?
    /// The conversation drawn: a sent message's bubble from the click on.
    @ObservationIgnored public weak var bubbles: (any ZeroKitSentBubbles)?
    /// The box's state as JSON, each time it changes.
    @ObservationIgnored public var onState: ((String) -> Void)?
    /// The box's state as its line (the sentence above it) draws it, from the conversation's.
    @ObservationIgnored public var line: ((ComposerState) -> ComposerState)?
    /// The draft changed (kept per conversation by the host).
    @ObservationIgnored public var onDraft: ((String) -> Void)?
    @ObservationIgnored public var onOpenTerminal: (() -> Void)?
    @ObservationIgnored public var onOpenLink: ((String) -> Void)?
    /// A message was held for the launch or the sign-in (the transcript goes to the latest message when the user asked
    /// for it; a sent one's bubble does that itself).
    @ObservationIgnored public var onSent: (() -> Void)?
    /// A setting chosen in the agent's own picker: its command typed in the terminal, then the terminal shown.
    @ObservationIgnored public var onPicker: ((String) -> Void)?
    /// "+": the host's pickers (`photos` or `files`); what is picked comes back through `addFile`.
    @ObservationIgnored public var onPick: ((String) -> Void)?
    /// A notice for the user (a file dropped on a conversation that takes none).
    @ObservationIgnored public var onNotice: ((String) -> Void)?
    /// The draft's chips changed (`ChatComposerLink.setFiles` draws them).
    @ObservationIgnored var onFiles: (([AttachmentChip]) -> Void)?

    /// The draft's attachments, kept per conversation (`ChatAttachmentDrafts`) and uploaded through it.
    @ObservationIgnored let attachments = ZeroKitAttachmentManager()
    /// Send pressed during an upload: the chips it waits for (chat.js `atts.queued`); nil: no send waits.
    public private(set) var queued: [String]?
    /// The machine of the draft's conversation (where a sent message's images are kept for the transcript).
    @ObservationIgnored private var machineId: String?
    /// The `/` list is closed for this draft (the user closed it, or a complete command was chosen).
    @ObservationIgnored private var closedFor: String?

    /// Commands let go here (Unblock): never sent again.
    @ObservationIgnored private var letGo: Set<String> = []
    /// Counts the sends and the conversations: a receipt for an earlier conversation's send leaves this box alone.
    @ObservationIgnored private var sendSeq = 0
    /// Its last send as Stop sees it (`ComposerPrimaryButton.canInterrupt`), and the task that waits for its receipt.
    @ObservationIgnored private var own: ComposerPrimaryButton.OwnSend?
    @ObservationIgnored private var sendTask: Task<Void, Never>?
    @ObservationIgnored private var seenDraft: String?
    @ObservationIgnored private var textRev = 0
    @ObservationIgnored private var focusRev = 0
    @ObservationIgnored private var lastJSON: String?
    /// The context breakdowns read, by `id@version`.
    @ObservationIgnored private var breakdowns: [String: ZeroKitContextBreakdown.Read] = [:]
    /// While the popover is open its "As of" is kept current.
    @ObservationIgnored private var ticker: Task<Void, Never>?
    @ObservationIgnored private var dismissed: Set<String> = []
    @ObservationIgnored private var dismissedWatch = 0
    /// The sub-agent shown from the tasks sheet and its state as last told.
    @ObservationIgnored private var shownTask: (id: String, state: String?)?

    public init() {
        attachments.onChipsChanged = { [weak self] in self?.chipsChanged() }
    }

    // MARK: - What comes in

    /// The conversation's header, outbox and composer state (each change).
    public func update(header: ZeroKitChatTimeline.HeaderState, outbox: [OutboxEntryValue], composer: ComposerState) {
        // Items streaming in change none of these: nothing to do.
        guard header != self.header || outbox != self.outbox || composer != self.composer else { return }
        self.header = header
        self.outbox = outbox
        self.composer = composer
        launchHold.see(launch: launch, header: header)
        settleSetting()
        if verifyNote != nil && verifyState == nil { verifyNote = nil }
        // A new breakdown while the popover is open is read (a failed one is read again only when it is opened).
        if contextOpen { readBreakdown(again: false) }
        if let c = shownTask {
            let state = header.tasks.first { $0.childConversationId == c.id }?.state
            if state != c.state { shownTask?.state = state; onTaskState?(c.id, state) }
        }
        publish()
    }

    /// The agent's commands and setting choices; nil: not answered yet (the `/` list says it is loading them).
    public func setCatalog(_ c: ZeroKitCommandCatalog?) {
        catalog = c
        publish()
    }

    /// The draft's conversation (`draftKey`: `machine/conversation`, the pane's while it shows none): its chips are
    /// shown, and those it sends are kept for the transcript under `machineId`.
    public func attachScope(machineId: String, draftKey: String) {
        guard machineId != self.machineId || draftKey != attachments.draftKey else { return }
        self.machineId = machineId
        attachments.sync(draftKey: draftKey)
    }

    /// Another conversation: its draft, nothing of the last one's sends (a send waiting for its uploads ends; its
    /// chips stay with that conversation's draft). Its chips come with `attachScope`.
    public func reset(draft: String) {
        self.draft = draft
        sending = false; sendSeq += 1; own = nil; receipt = nil; anyway = nil; letGo = []
        queued = nil; closedFor = nil
        settingBusy = nil; settingFailed = nil; settingUnconfirmed = nil
        verifyBusy = false; verifyNote = nil; contextOpen = false
        ticker?.cancel(); ticker = nil
        shownTask = nil
        seenDraft = nil
        watchDismissed()
        publish()
    }

    // MARK: - The rules (chat.js)

    private var agentName: String { header.agentName ?? launch?.name ?? "" }
    /// A message sent now waits for the launch (never with attachments, never from a device that only views).
    var holdsForLaunch: Bool { launch?.holds == true && !readOnly && composer.mode == "send" }
    /// A message sent now waits for the agent's sign-in (not with attachments).
    var holdsForSignIn: Bool { launch == nil && !readOnly && ZeroKitSend.holdsForSignIn(composer) }
    /// The box as Send finds it (`ZeroKitSend`).
    var sendBox: ZeroKitSend.Box {
        ZeroKitSend.Box(text: draft, hasFiles: hasFiles, busy: sending, readOnly: readOnly, dialogOpen: dialogOpen,
                        launch: launch, composer: composer, hasSession: session != nil, agentName: agentName)
    }
    private var caps: ZeroKitChatTimeline.CapabilitiesState { header.capabilities }
    private func words(_ code: String?, _ fallback: String? = nil) -> String {
        ZeroKitCommandCatalog.reasonDescription(code, agentName: agentName, fallback: fallback).text
    }
    private func helpsInTerminal(_ code: String?) -> Bool {
        ZeroKitCommandCatalog.reasonDescription(code, agentName: agentName).helpsInTerminal
    }

    var blank: Bool { draft.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }
    /// A dialog is open: answer it, not a message.
    var asking: Bool {
        composer.mode == "send" && (caps.unavailable["prompt.submit"] == "request_pending"
            || (!composer.canSend && composer.sendReason == "request_pending"))
    }
    /// The chat no longer follows the session that takes input (the reason is the placeholder).
    var moved: Bool {
        composer.mode == "send" && !composer.canSend
            && ["session_moved", "session_unclear", "session_unverified"].contains(composer.sendReason ?? "")
    }
    var dialogOpen: Bool { caps.unavailable["prompt.submit"] == "request_pending" }
    var canInterrupt: Bool { ComposerPrimaryButton.canInterrupt(sendBox, caps: caps, own: own) }
    /// "+" is drawn off in its place (`ZeroKitBoxChips.attach`): a ready launch, no setting of the conversation yet.
    var attachWaits: Bool {
        policy == nil && !readOnly && ZeroKitBoxChips.attach(takesAttachments: false, header: header, launch: chipLaunch) == .waiting
    }
    /// The draft has attachments (chips, whatever their state).
    var hasFiles: Bool { !attachments.chips.isEmpty }
    /// The conversation's limits for attachments; nil: it takes none ("+" is not offered).
    var policy: AttachmentPolicy? { session?.attachmentPolicy }
    /// With an empty draft and no attachment the button is Stop while Stop can be sent; otherwise Send.
    public var sendIsStop: Bool { blank && !hasFiles && canInterrupt }
    var unreachable: Bool { caps.unavailable.values.contains("unreachable") }
    /// What needs the machine is not offered while no hub reaches it.
    private func may(_ act: String) -> Bool {
        !(["retry", "check", "resolve", "resolve-gate", "open-terminal"].contains(act) && unreachable)
    }
    /// Send anyway on the hint and on the status line (`ZeroKitSend.offersAnyway`: only with something in the box).
    var capsAnyway: Bool { ZeroKitSend.offersAnyway(sendBox, overridable: caps.overridable.contains("prompt.submit")) }
    var receiptAnyway: Bool { ZeroKitSend.offersAnyway(sendBox, overridable: receipt?.overridable ?? false) && !unreachable }

    struct SendState: Equatable {
        var kind: String, busy: Bool, halting: Bool, disabled: Bool, why: String, off: String?, label: String
        /// An attachment uploads; `progress` in percent.
        var uploading = false, progress = 0
    }

    func sendState() -> SendState {
        let button = ComposerPrimaryButton.of(sendBox, caps: caps, failedFile: attachments.hasFailed, own: own)
        let stopping = button.kind == .stop
        let busy = sending && !stopping
        let halting = stopping && outbox.contains {
            $0.kind == "agent.interrupt" && $0.unconfirmed == nil && ($0.receipt == "pending" || $0.receipt == "delivered")
        }
        let disabled = !button.enabled
        var why: String, off: String? = nil, up = false
        if composer.mode != "send" { why = composer.reason }
        else if stopping { why = halting ? "Stopping…" : "Interrupt" }
        else if sending { why = "Sending…" }
        else if dialogOpen { why = words("request_pending") }
        else if holdsForLaunch, let l = launch {
            why = hasFiles ? "Attachments can't wait for \(agentName) to start" : l.ready ? "Send (↩)" : "Sends when ready (↩)"
        } else if holdsForSignIn {
            why = hasFiles ? words("signed_out") : "Held until you sign in (↩)"
        } else {
            let bad = attachments.hasFailed
            up = attachments.hasUploading
            why = !composer.canSend ? words(composer.sendReason) : bad ? "Remove or retry the attachment that failed"
                : up ? (queued != nil ? "Sends when the upload finishes · esc cancels" : "Uploading…") : "Send (↩)"
            // Not for a send that is off for its reason: the hint says it.
            if composer.canSend && bad { off = why }
        }
        return SendState(kind: stopping ? "stop" : "send", busy: busy, halting: halting, disabled: disabled, why: why,
                         off: disabled ? off : nil, label: stopping ? "Stop response" : busy ? "Sending" : "Send",
                         uploading: up, progress: up ? Int((attachments.progress * 100).rounded()) : 0)
    }

    struct Hint: Equatable {
        var reason: String, text: String, terminal: Bool
        var unblock: String?
        var anyway = false
    }

    private func composerHint(_ reason: String?) -> Hint? {
        guard let reason else { return nil }
        let d = ZeroKitCommandCatalog.reasonDescription(reason, agentName: agentName, fallback: "Can't send from here right now")
        return Hint(reason: reason, text: d.text, terminal: reason != "request_pending" && d.helpsInTerminal)
    }

    /// The gate's command is this composer's: its own send (also before its id is known) or an entry of the outbox
    /// (its bubble says it).
    private func ownGate(_ g: String) -> Bool {
        sending || letGo.contains(g) || outbox.contains { $0.commandId == g }
    }

    private var ownWrite: Bool {
        sending || outbox.contains { $0.unconfirmed == nil && ($0.receipt == "pending" || ($0.receipt == "unknown" && !$0.resolved)) }
    }

    /// Why Send is off now, or (Send on) why the button is not Stop; nil while something else says it.
    func sendHint() -> Hint? {
        // The sign-in's card and its held rows say it while the agent is signed out.
        guard composer.mode == "send", !holdsForSignIn else { return nil }
        // An answer of this device's own on its way keeps the line as it was at the click (`ZeroKitRequests.line`).
        let composer = line?(self.composer) ?? self.composer
        if composer.canSend {
            guard let why = caps.unavailable["agent.interrupt"], header.isWorking else { return nil }
            return composerHint(why)
        }
        // The previous send's bubble, or the chip being set, says it.
        if ZeroKitSend.previousSendWaits(composer) { return nil }
        let gated = composer.sendReason == "outcome_unknown"
        let g = gated ? caps.gateCommand.flatMap { $0.isEmpty ? nil : $0 } : nil
        if gated, g.map(ownGate) ?? ownWrite { return nil }
        guard var h = composerHint(composer.sendReason) else { return nil }
        if let g, composer.sendReason == "outcome_unknown", !readOnly { h.unblock = g }
        h.anyway = capsAnyway
        return h
    }

    /// "Check session" by the capability alone: on, off with its reason, or not offered.
    var verifyState: (on: Bool, why: String?)? {
        if caps.canVerifySession { return (true, nil) }
        guard let why = caps.unavailable["agent.verify_session"], why != "unreachable" else { return nil }
        return (false, why)
    }

    struct Act: Equatable { var act: String, label: String, enabled: Bool? = nil }
    struct StatusLine: Equatable {
        var bad: Bool, head: String, words: String, acts: [Act]
        var details: ScreenDiagnosisValue?
    }

    /// The line above the text: why its own send, given back, was not sent (what becomes of a send that went is its
    /// bubble's).
    func statusLine(_ hint: Hint?) -> StatusLine? {
        var s: StatusLine?
        if let r = receipt, !(hint?.reason == r.reason && r.reason != nil) {
            s = StatusLine(bad: true, head: "Not sent",
                           words: ZeroKitSend.refusalWords(reason: r.reason, message: r.message, agentVersion: r.diagnosis?.agentVersion, agentName: agentName),
                           acts: (helpsInTerminal(r.reason) && canOpenTerminal ? [Act(act: "open-terminal", label: "Open terminal")] : [])
                               + (receiptAnyway ? [Act(act: "anyway", label: "Send anyway")] : [])
                               + [Act(act: "dismiss-receipt", label: "Dismiss")],
                           details: r.diagnosis)
        }
        guard var line = s else { return nil }
        line.acts = line.acts.filter { may($0.act) }
        return line
    }

    private func placeholder() -> String {
        if composer.mode == "disabled" { return composer.reason }
        if asking { return words("request_pending") }
        if moved { return words(composer.sendReason) }
        if holdsForSignIn { return "Message \(agentName.isEmpty ? "the agent" : agentName) · held until you sign in" }
        return "Message \(agentName.isEmpty ? "the agent" : agentName)"
    }

    // MARK: - The model and the effort

    private var activeModelValue: String? {
        if let b = settingBusy, b.category == "model" { return b.value }
        if let u = settingUnconfirmed, u.category == "model" { return u.value }
        return chipFor("model")?.value
    }

    private func chipFor(_ cat: String) -> ZeroKitCommandCatalog.ResolvedSettingChip? {
        ZeroKitBoxChips.chip(cat, header: header, launch: chipLaunch, catalog: catalog)
    }

    func chipAction(_ cat: String) -> ZeroKitCommandCatalog.ChipMenuAction {
        if ZeroKitBoxChips.fromLaunch(header, chipLaunch) { return .none(fixed: false) }
        let gate = ZeroKitSend.chips(composer, caps)
        return catalog?.chipAction(category: cat, header: header, canSet: gate.canSet, canType: gate.canType && !dialogOpen,
                                   activeModelValue: activeModelValue) ?? .none(fixed: false)
    }

    private func optionLabel(_ chip: ZeroKitCommandCatalog.ResolvedSettingChip?, _ value: String) -> String {
        chip?.definition?.options.first { $0.value == value }?.label ?? value
    }

    /// The chips as they are now: model, then effort; only those `ZeroKitBoxChips.drawn` keeps.
    func chipStates() -> [[String: Any]] {
        ["model", "effort"].compactMap { cat -> [String: Any]? in
            guard let ch = chipFor(cat) else { return nil }
            var label = ch.label
            let busy = settingBusy?.category == cat
            let action = chipAction(cat)
            guard ZeroKitBoxChips.drawn(ch, opens: ZeroKitBoxChips.opens(action), busy: busy) else { return nil }
            let failed = !busy && settingFailed == cat
            let unk = !busy && !failed && settingUnconfirmed?.category == cat
            if busy, let b = settingBusy { label = optionLabel(ch, b.value) }
            else if unk, let u = settingUnconfirmed { label = optionLabel(ch, u.value) }
            var d: [String: Any] = ["cat": cat, "label": label, "busy": busy, "failed": failed, "unconfirmed": unk,
                                    "current": NSNull(), "command": NSNull(), "note": NSNull(), "options": [Any]()]
            switch action {
            case .none: d["action"] = "none"
            case .terminal(let command): d["action"] = "terminal"; d["command"] = command
            case .menu(let options, let current, let note, _):
                d["action"] = "menu"
                d["current"] = nul(current)
                d["note"] = nul(note)
                d["options"] = options.map { ["value": $0.value, "label": $0.label, "description": nul($0.description)] as [String: Any] }
            }
            return d
        }
    }

    /// Not asked or confirmed any more once the agent shows the asked value.
    private func settleSetting() {
        if let u = settingUnconfirmed, chipFor(u.category)?.value == u.value { settingUnconfirmed = nil }
    }

    // MARK: - The context ring

    /// As the page words a count on the ring ("12k", "1.5M").
    static func ringTokens(_ n: Int) -> String {
        if n >= 999_500 { return trimmed(Double(n) / 1e6) + "M" }
        if n >= 1000 { return "\(Int((Double(n) / 1000).rounded()))k" }
        return "\(n)"
    }

    /// As the page words a count in the popover ("12.3k", "1.5M").
    static func popoverTokens(_ n: Int) -> String {
        if n >= 999_950 { return trimmed(Double(n) / 1e6) + "M" }
        if n >= 1000 { return trimmed(Double(n) / 1000) + "k" }
        return "\(n)"
    }

    private static func trimmed(_ x: Double) -> String {
        let r = (x * 10).rounded() / 10
        return r == r.rounded() ? "\(Int(r))" : String(format: "%.1f", r)
    }

    func contextState() -> [String: Any]? {
        guard composer.mode != "readonly", let used = header.usedTokens, let win = header.windowTokens, used > 0, win > 0 else { return nil }
        let p = Int((Double(used) / Double(win) * 100).rounded())
        let est = header.windowEstimated ? "~" : ""
        let label = "Context \(Self.ringTokens(used)) / \(est)\(Self.ringTokens(win)) · \(est)\(p)%\(est.isEmpty ? "" : " · window estimated")"
        let exact = Double(used) / Double(win) * 100
        let head = "\(exact > 0 && exact < 1 ? "<1" : "\(Int(exact.rounded()))")% used"
        var out: [String: Any] = ["percent": p, "label": label, "breakdown": header.breakdown != nil, "open": contextOpen,
                                  "top": ["head": head, "amount": "\(Self.popoverTokens(used)) / \(est)\(Self.popoverTokens(win))"],
                                  "detail": NSNull()]
        guard contextOpen, let bd = header.breakdown else { return out }
        // The breakdown while the popover is open: its state, the report's words, stale once the reading moved
        // from what it was when the agent reported (none then: once there is one), and when it was reported.
        let read = breakdowns[Self.key(bd)] ?? .loading
        let stale = bd.atUsedTokens.map { $0 != used } ?? true
        var estimated = false
        var d: [String: Any] = ["stale": stale, "update": stale ? "Run /context to update" : NSNull(), "message": NSNull(),
                                "bar": NSNull(), "rows": [Any](), "groups": [Any]()]
        switch read {
        case .loading: d["state"] = "loading"
        case .failed(let gone):
            d["state"] = gone ? "gone" : "failed"
            d["message"] = gone ? "No longer available" : "Couldn't load it"
        case .ready(let report):
            d["state"] = "ready"
            estimated = report["estimated"] as? Bool == true
            let parts = ZeroKitContextBreakdown.parts(report, used: used, window: win, windowEstimated: header.windowEstimated,
                                                      cwd: header.cwd, home: home)
            if !(parts["top"] is NSNull) { out["top"] = parts["top"] }
            d["bar"] = parts["bar"]; d["rows"] = parts["rows"]; d["groups"] = parts["groups"]
        }
        d["foot"] = (estimated ? "Estimated as of " : "As of ") + ZeroKitContextBreakdown.ago(bd.observedAt, now: now())
        out["detail"] = d
        return out
    }

    private static func key(_ ref: ZeroKitChatTimeline.ContextBreakdownRef) -> String { "\(ref.contentId)@\(ref.version)" }

    /// Reads the agent's breakdown once per version (`again`: a failed read is read again); the box gets it when
    /// it is in.
    @discardableResult private func readBreakdown(again: Bool) -> Task<Void, Never>? {
        guard let ref = header.breakdown, let session else { return nil }
        let key = Self.key(ref)
        switch breakdowns[key] {
        case .failed where again, nil: break
        default: return nil
        }
        breakdowns[key] = .loading
        return Task { @MainActor [weak self] in
            let read = await ZeroKitContextBreakdown.read(ref) { offset, maxBytes in
                let r = try await session.readContent(id: ref.contentId, version: ref.version, size: ref.size, offset: offset, maxBytes: maxBytes)
                return (r.data, r.nextOffset, r.eof)
            }
            guard let self else { return }
            self.breakdowns[key] = read
            self.publish()
        }
    }

    // MARK: - The tasks

    /// A task's group: `done` (finished), `waiting` (on background work: not counted, not timed) or `running`.
    static func taskGroup(_ t: ZeroKitChatTimeline.LiveTaskItem) -> String {
        t.isDone ? "done" : t.state == "waiting_background" ? "waiting" : "running"
    }

    /// A task's kind in words; a word not known here, as it is.
    static func taskKind(_ kind: String?) -> String {
        guard let k = kind, !k.isEmpty else { return "Task" }
        switch k {
        case "subagent": return "Sub-agent"
        case "background_agent": return "Background agent"
        case "background_shell": return "Background shell"
        case "monitor": return "Monitor"
        case "workflow": return "Workflow"
        default:
            let w = k.replacingOccurrences(of: "_", with: " ")
            return w.prefix(1).uppercased() + w.dropFirst()
        }
    }

    /// A duration in words: "<1s", "40s", "2m 05s", "1h 05m", "2d 3h".
    nonisolated static func duration(_ ms: Int) -> String {
        if ms < 1000 { return "<1s" }
        let s = Int((Double(ms) / 1000).rounded())
        if s < 60 { return "\(s)s" }
        let m = s / 60, r = s % 60
        if m < 60 { return "\(m)m " + String(format: "%02d", r) + "s" }
        let h = m / 60
        if h < 24 { return "\(h)h " + String(format: "%02d", m % 60) + "m" }
        return "\(h / 24)d \(h % 24)h"
    }

    /// The tasks as listed, each with its depth, in the order drawn: the groups in turn (running, waiting, done),
    /// each in the source's order. A task whose parent is among them is drawn directly beneath it, unless the parent
    /// finished and the task did not (then it is at the top level by its own state, as is a task whose parent is not
    /// there); parents that name each other: the first at the top level, the others beneath it.
    static func taskList(_ tasks: [ZeroKitChatTimeline.LiveTaskItem]) -> [(task: ZeroKitChatTimeline.LiveTaskItem, depth: Int)] {
        var byId: [String: Int] = [:]
        for (i, t) in tasks.enumerated() { byId[t.id] = i }
        var kids: [String: [Int]] = [:]
        var roots: [Int] = []
        for (i, t) in tasks.enumerated() {
            if let pid = t.parentTaskId, pid != t.id, let p = byId[pid], !(tasks[p].isDone && !t.isDone) {
                kids[tasks[p].id, default: []].append(i)
            } else {
                roots.append(i)
            }
        }
        var out: [(task: ZeroKitChatTimeline.LiveTaskItem, depth: Int)] = []
        var placed: Set<Int> = []
        func walk(_ i: Int, _ depth: Int) {
            guard placed.insert(i).inserted else { return }
            out.append((tasks[i], depth))
            for c in kids[tasks[i].id] ?? [] { walk(c, depth + 1) }
        }
        for from in [roots, Array(tasks.indices)] {
            for g in ["running", "waiting", "done"] {
                for i in from where taskGroup(tasks[i]) == g { walk(i, 0) }
            }
        }
        return out
    }

    /// A task's name: its title, else the short name of the call that launched it, else its id.
    private func taskName(_ t: ZeroKitChatTimeline.LiveTaskItem) -> String {
        if let title = t.title, !title.isEmpty { return title }
        if let call = t.launchedBy, let name = launchName?(call), !name.isEmpty { return name }
        return t.id
    }

    /// The tasks not dismissed, as the tasks button and its sheet draw them; null without any.
    func tasksState() -> Any {
        let shown = ZeroKitTaskDismissal.shown(header.tasks, dismissed: dismissed)
        guard !shown.isEmpty else { return NSNull() }
        let rows = Self.taskList(shown).map { (t, depth) -> [String: Any] in
            let group = Self.taskGroup(t)
            return ["id": t.id, "name": taskName(t), "kind": nul(t.kind), "kindLabel": Self.taskKind(t.kind), "state": nul(t.state),
                    "group": group, "since": group == "running" ? nul(t.startedAt) : NSNull(),
                    "duration": group == "done" ? nul(t.durationMs.map(Self.duration)) : NSNull(),
                    "child": nul(t.childConversationId), "parent": depth > 0 ? nul(t.parentTaskId) : NSNull(),
                    "dismissable": group == "done", "jump": taskJumps?(t.id) ?? false]
        }
        return ["running": shown.filter { Self.taskGroup($0) == "running" }.count, "rows": rows] as [String: Any]
    }

    /// The dismissed tasks read again, and again whenever they change.
    private func watchDismissed() {
        dismissedWatch += 1
        let id = dismissedWatch
        guard let read = dismissedOf else { dismissed = []; return }
        let now = withObservationTracking { Set(read()) } onChange: { [weak self] in
            Task { @MainActor [weak self] in
                guard let self, id == self.dismissedWatch else { return }
                self.watchDismissed()
                self.publish()
            }
        }
        dismissed = now
    }

    // MARK: - The `/` list (commands.js `menu`, chat.js `menuState`, `renderMenu`)

    struct Menu: Equatable {
        /// `rows`, `loading` (the commands not answered yet), `unlisted` (the agent lists none), `empty` (none match).
        var state: String
        /// What the list says instead of rows.
        var text: String?
        var rows: [ZeroKitCommandCatalog.CommandMatch]
    }

    /// The list while the whole draft is a command word being typed (`/word`, `$word`), unless it was closed for
    /// this draft; nil: closed. Not outside the send mode.
    func menu() -> Menu? {
        guard composer.mode == "send", ZeroKitCommandCatalog.slashQuery(draft) != nil, closedFor != draft else { return nil }
        guard let catalog else { return Menu(state: "loading", text: "Loading commands from \(agentName)…", rows: []) }
        if catalog.commands.isEmpty {
            return Menu(state: "unlisted", text: "\(agentName)'s commands aren't listed here. Type it and press ↩; it's sent as typed.", rows: [])
        }
        let rows = catalog.slashMatches(for: draft, closedFor: nil) ?? []
        if rows.isEmpty {
            return Menu(state: "empty", text: "No commands match \"\(draft.trimmingCharacters(in: .whitespacesAndNewlines))\". It's sent as typed.", rows: [])
        }
        return Menu(state: "rows", text: nil, rows: rows)
    }

    private func menuJSON(_ m: Menu) -> [String: Any] {
        ["state": m.state, "text": nul(m.text), "rows": m.rows.map { r -> [String: Any] in
            let c = r.item
            let tag: String? = c.behavior == "session_change" ? "new session"
                : c.behavior == "picker" || c.behavior == "terminal_answer" ? "terminal" : nil
            return ["text": c.text, "at": r.matchOffset, "len": r.matchLength, "hint": nul(c.argumentHint.flatMap { $0.isEmpty ? nil : $0 }),
                    "description": nul(c.description.flatMap { $0.isEmpty ? nil : $0 }), "tag": nul(tag), "skill": c.origin == "skill"]
        }]
    }

    /// A command in the box while the list is closed: what it will do that the chat cannot show (commands.js
    /// `warning`), with Open terminal when the terminal answers it. Only while a prompt can be typed now.
    func warningState() -> [String: Any]? {
        guard menu() == nil, composer.mode == "send", composer.canSend, !dialogOpen,
              let w = catalog?.warning(for: draft, agentName: agentName) else { return nil }
        let acts = w.needsTerminal && canOpenTerminal && may("open-terminal") ? [Self.actJSON(Act(act: "open-terminal", label: "Open terminal"))] : []
        return ["text": w.text, "terminal": w.needsTerminal, "note": NSNull(), "acts": acts]
    }

    // MARK: - The box's state

    /// What the touch message box draws (`ComposerBox`, as chat.js `nativeState` gives it, with the `/` list and its
    /// warning, which the page draws itself). Never `locked`: the box stays editable while its send waits for its
    /// receipt.
    public func boxState() -> [String: Any] {
        if draft != seenDraft { seenDraft = draft; textRev += 1 }
        let s = sendState(), hint = sendHint(), line = hint.flatMap { $0.reason == "request_pending" ? nil : $0 }
        let mode = composer.mode
        var d: [String: Any] = [
            "mode": mode, "reason": mode == "send" ? "" : composer.reason, "agent": agentName,
            "text": draft, "textRev": textRev, "focusRev": focusRev, "placeholder": placeholder(),
            "editable": mode == "send" && !asking, "locked": false, "asking": asking, "moved": moved,
            "send": ["kind": s.kind, "busy": s.busy, "halting": s.halting, "uploading": s.uploading, "progress": s.progress,
                     "enabled": !s.disabled, "label": s.label, "why": nul(s.disabled ? s.off : nil)] as [String: Any],
            "confirm": nul(anyway.map { ["text": $0.question] }),
            "attach": ["can": policy != nil && mode == "send", "queued": queued != nil, "waits": attachWaits],
            "commands": nul(menu().map(menuJSON)),
            "warning": nul(warningState()),
            "chips": mode == "readonly" ? [] : chipStates(),
            "context": nul(contextState()),
            "rateLimits": [Any](),
            "links": mode == "readonly" ? [] : header.links.filter { $0.url.hasPrefix("http://") || $0.url.hasPrefix("https://") }.map {
                ["url": $0.url, "label": $0.label, "kind": nul($0.kind)] as [String: Any]
            },
            "tasks": tasksState(),
        ]
        if mode == "send", let st = statusLine(hint) {
            var o: [String: Any] = ["bad": st.bad, "head": st.head, "words": st.words, "acts": st.acts.map(Self.actJSON)]
            if let x = st.details {
                o["details"] = ["screen_shape": x.screenShape, "agent_version": nul(x.agentVersion)] as [String: Any]
            }
            d["status"] = o
        } else {
            d["status"] = NSNull()
        }
        if let line {
            let vs = verifyState
            var acts: [Act] = []
            if let vs { acts.append(Act(act: "verify-session", label: verifyBusy ? "Checking…" : "Check session", enabled: vs.on && !verifyBusy)) }
            if line.terminal && canOpenTerminal && may("open-terminal") { acts.append(Act(act: "open-terminal", label: "Open terminal")) }
            if line.unblock != nil && may("resolve-gate") { acts.append(Act(act: "resolve-gate", label: "Unblock")) }
            if line.anyway { acts.append(Act(act: "anyway", label: "Send anyway")) }
            let off = vs.flatMap { !$0.on && !verifyBusy ? words($0.why) : nil }
            d["hint"] = ["text": line.text, "terminal": line.terminal, "note": nul(off ?? verifyNote),
                         "acts": acts.map(Self.actJSON)] as [String: Any]
        } else {
            d["hint"] = NSNull()
        }
        return d
    }

    private static func actJSON(_ a: Act) -> [String: Any] {
        var o: [String: Any] = ["act": a.act, "label": a.label]
        if let e = a.enabled { o["enabled"] = e }
        return o
    }

    /// The box's state as JSON (what `ChatComposerLink` passes on).
    public func boxJSON() -> String {
        let data = (try? JSONSerialization.data(withJSONObject: boxState(), options: [.sortedKeys])) ?? Data()
        return String(decoding: data, as: UTF8.self)
    }

    private func publish() {
        let json = boxJSON()
        guard json != lastJSON else { return }
        lastJSON = json
        onState?(json)
    }

    // MARK: - What the box does

    /// The field's text changed.
    public func input(_ text: String) {
        seenDraft = text
        guard text != draft else { publish(); return }
        draft = text
        onDraft?(draft)
        publish()
    }

    /// Send, or Stop while the button is Stop.
    @discardableResult public func sendOrStop() -> Task<Void, Never>? {
        sendIsStop ? stop() : send(force: false)
    }

    /// Sends the draft and its attachments; `force`: Send anyway, confirmed (also while Send is off). Not while an
    /// attachment failed. While one uploads the send waits for it (`queued`; sent once the uploads are done, never
    /// with `force`).
    @discardableResult public func send(force: Bool) -> Task<Void, Never>? {
        let decision = ZeroKitSend.of(sendBox, force: force)
        switch decision {
        // What is on screen says why (the hint, the button's state, the launch's card).
        case .nothing, .refuse: return nil
        case .submit: break
        case .holdForLaunch, .holdForSignIn, .launchAnyway:
            let taken = decision == .launchAnyway ? onLaunchAnyway?(draft) == true
                : onHold?(draft, decision == .holdForLaunch ? .launch : .signIn) == true
            guard taken else { return nil }
            // Held here, or on its way to the launch: its row says what becomes of it.
            draft = ""
            receipt = nil
            onDraft?(draft)
            publish()
            onSent?()
            return nil
        }
        guard let session, !attachments.hasFailed else { return nil }
        if attachments.hasUploading {
            if !force { queued = attachments.chips.map(\.id); publish() }
            return nil
        }
        queued = nil
        let text = draft, files = attachments, mid = machineId ?? ""
        // The box clears before its bubble begins (both in one frame), and stays editable; only Send waits for the
        // receipt.
        guard let sent = ZeroKitPromptSend.begin(text, machineId: mid, files: files, bubbles: bubbles, clearBox: {
            own = ComposerPrimaryButton.OwnSend(stop: canInterrupt)
            draft = ""
            receipt = nil
            sending = true
            onDraft?(draft)
            publish()
        }) else { return nil }
        sendSeq += 1
        let seq = sendSeq
        let task = Task { @MainActor [weak self] in
            let (r, giveBack) = await sent.finish(session: session, force: force, files: files, machineId: mid,
                                                  boxEmpty: { [weak self] in self?.blank ?? true })
            guard let self, seq == self.sendSeq else { return }
            self.sending = false
            self.own?.command = r.commandId
            if giveBack {
                self.draft = ZeroKitPromptSend.givenBack(text, into: self.draft)
                self.receipt = Refusal(reason: r.reason, message: r.message, overridable: r.overridable, diagnosis: r.diagnosis)
                self.onDraft?(self.draft)
            }
            self.publish()
        }
        sendTask = task
        return task
    }

    /// Stop; while its own send holds the terminal's write gate, once that send's receipt is in (the gate is let go
    /// with it, and refuses a stop until then).
    @discardableResult public func stop() -> Task<Void, Never>? {
        guard canInterrupt, let session else { return nil }
        let first = sending ? sendTask : nil
        return Task { @MainActor in
            await first?.value
            _ = await session.stop()
        }
    }

    /// A status line's or the hint's action, or the answer to Send anyway.
    @discardableResult public func act(_ kind: String) -> Task<Void, Never>? {
        // What the box itself does, also while a launch is shown (no conversation yet).
        switch kind {
        case "dismiss-receipt": receipt = nil; publish(); return nil
        case "open-terminal": onOpenTerminal?(); publish(); return nil
        case "anyway": askAnyway(); return nil
        case "anyway-go":
            let a = anyway
            anyway = nil
            publish()
            if case .held(let id) = a?.target { onSendHeld?(id, true); return nil }
            return send(force: true)
        case "anyway-cancel": anyway = nil; focusRev += 1; publish(); return nil
        default: break
        }
        guard let session else { return nil }
        var task: Task<Void, Never>?
        switch kind {
        case "resolve-gate":
            guard let g = sendHint()?.unblock else { return nil }
            letGo.insert(g)
            task = Task { @MainActor in _ = await session.resolve(g) }
        case "verify-session":
            guard verifyState?.on == true, !verifyBusy else { return nil }
            verifyBusy = true; verifyNote = nil
            task = Task { @MainActor [weak self] in
                let r = await session.verifySession()
                guard let self else { return }
                self.verifyBusy = false
                if r.receipt == "refused" { self.verifyNote = self.words(r.reason, r.message) }
                else if let j = r.resultJSON, let o = (try? JSONSerialization.jsonObject(with: Data(j.utf8))) as? [String: Any],
                        o["outcome"] as? String == "not_verified" { self.verifyNote = self.words(o["reason"] as? String) }
                self.publish()
            }
        default: return nil
        }
        publish()
        return task
    }

    /// Send anyway pressed on the box's line: asked once before anything is sent.
    private func askAnyway() {
        let reason = (receipt?.overridable ?? false) ? receipt?.reason : composer.sendReason
        ask(ZeroKitAnywayAsk(target: .box, question: ZeroKitSend.anywayQuestion(reason: reason, agentName: agentName)))
    }

    /// Send anyway asked (the box's line, a launch's card, a held message's row): the question until it is answered;
    /// for the box's text with nothing in the box, the field takes the keyboard instead.
    public func ask(_ a: ZeroKitAnywayAsk) {
        guard !readOnly, composer.mode != "readonly", !sending else { return }
        if a.target == .box && blank { focusRev += 1; publish(); return }
        anyway = a
        publish()
    }

    /// A send made for this box, refused (a launch's message given back): said as its own send's refusal is.
    public func refused(_ r: Refusal) {
        receipt = r
        publish()
    }

    /// A model or effort chosen in the sheet (`setting.set`); a model whose efforts leave out the current one moves
    /// the effort to the first it offers.
    @discardableResult public func setting(_ category: String, _ value: String) -> Task<Void, Never>? {
        guard settingBusy == nil, let session, case .menu(let options, _, _, _) = chipAction(category),
              options.contains(where: { $0.value == value }) else { return nil }
        let follow = category == "model" ? catalog?.effortAfter(newModel: value, currentEffort: chipFor("effort")?.value) : nil
        settingBusy = SettingAsk(category: category, value: value)
        if settingFailed == category { settingFailed = nil }
        if settingUnconfirmed?.category == category { settingUnconfirmed = nil }
        publish()
        return Task { @MainActor [weak self] in
            let r = await session.setSetting(category: category, value: value)
            guard let self else { return }
            self.settingBusy = nil
            if r.receipt == "refused" {
                self.settingFailed = category
            } else {
                self.settingUnconfirmed = SettingAsk(category: category, value: value)
                self.settleSetting()
                if let follow { _ = await session.setSetting(category: "effort", value: follow) }
            }
            self.publish()
        }
    }

    /// A setting chosen in the agent's own picker: its command typed, the terminal shown.
    public func picker(_ category: String) {
        guard settingBusy == nil, case .terminal(let command) = chipAction(category) else { return }
        onPicker?(command)
    }

    /// The context ring's popover shown or closed. Shown, the agent's breakdown is read (once per version; shown
    /// again after a failed read, read again) and its "As of" kept current.
    @discardableResult public func context(_ open: Bool) -> Task<Void, Never>? {
        contextOpen = open && contextState() != nil
        let read = contextOpen ? readBreakdown(again: true) : nil
        if contextOpen, ticker == nil {
            ticker = Task { @MainActor [weak self] in
                while !Task.isCancelled {
                    try? await Task.sleep(for: .seconds(30))
                    guard let self, !Task.isCancelled else { return }
                    self.publish()
                }
            }
        } else if !contextOpen {
            ticker?.cancel(); ticker = nil
        }
        publish()
        return read
    }

    public func open(_ url: String) { onOpenLink?(url) }

    /// A row of the tasks sheet: a sub-agent's conversation is shown (a row without one does nothing).
    public func task(_ id: String) {
        guard let t = ZeroKitTaskDismissal.shown(header.tasks, dismissed: dismissed).first(where: { $0.id == id }),
              let child = t.childConversationId else { return }
        shownTask = (child, t.state)
        onOpenTask?(child, taskName(t), t.state)
    }

    /// The sub-agent sheet opened from here closed.
    public func taskSheetClosed() { shownTask = nil }

    /// A finished task of the sheet dismissed, with the finished rows drawn beneath it.
    public func dismissTask(_ id: String) {
        let keys = ZeroKitTaskDismissal.keysWith(id, in: Self.taskList(ZeroKitTaskDismissal.shown(header.tasks, dismissed: dismissed)))
        if !keys.isEmpty { onDismissTasks?(keys) }
    }

    /// Every finished task dismissed (Dismiss Completed, Dismiss All when all have finished).
    public func dismissFinishedTasks() {
        let keys = ZeroKitTaskDismissal.shown(header.tasks, dismissed: dismissed).filter(\.isDone).map(ZeroKitTaskDismissal.key)
        if !keys.isEmpty { onDismissTasks?(keys) }
    }

    /// The call that launched a task, brought into view in the conversation and lit up.
    public func jumpToTask(_ id: String) { onJumpToTask?(id) }

    /// Text dropped on the box, at the draft's end: a quote as a Markdown quote.
    public func dropText(_ text: String, quote: Bool) {
        guard composer.mode == "send", !text.isEmpty else { return }
        let add = quote ? text.split(separator: "\n", omittingEmptySubsequences: false).map { "> " + $0 }.joined(separator: "\n") : text
        let lead = draft.isEmpty ? "" : !quote ? (draft.last?.isWhitespace == true ? "" : " ")
            : draft.hasSuffix("\n\n") ? "" : draft.hasSuffix("\n") ? "\n" : "\n\n"
        draft += lead + add
        onDraft?(draft)
        focusRev += 1
        publish()
    }

    /// Messages taken back out of the agent's queue (its Edit): above the draft, their attachments as chips again
    /// (ready; the machine may have let them expire, which the next send says on the chip); the field takes the
    /// keyboard.
    public func takeBack(_ texts: [String], attachments ids: [String] = []) {
        let joined = texts.filter { !$0.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }.joined(separator: "\n")
        guard !joined.isEmpty || !ids.isEmpty else { return }
        if !joined.isEmpty {
            draft = draft.isEmpty ? joined : joined + "\n" + draft
            onDraft?(draft)
        }
        attachments.restoreTakenBack(ids)
        focusRev += 1
        publish()
    }

    // MARK: - Attachments (chat.js `attach`, `file`, `cancelQueued`, `setAttachments`)

    /// "+": the host's pickers, while the conversation takes attachments and the box sends.
    public func attach(_ source: String) {
        guard policy != nil, composer.mode == "send" else { return }
        onPick?(source == "photos" ? "photos" : "files")
    }

    /// A file picked or dropped: a chip, uploaded under the conversation's limits (over them: a failed chip saying
    /// why).
    public func addFile(name: String, mime: String?, data: Data) {
        attachments.addBytes(name: name, mime: mime, data: data, session: session)
    }

    /// A file dropped on the box: attached as a picked one; a conversation that takes none says so.
    public func dropFile(_ suggested: String?, type: UTType, data: Data) {
        guard policy != nil else { onNotice?(L10n.t("composer.noAttachments")); return }
        var name = suggested ?? "Dropped"
        if (name as NSString).pathExtension.isEmpty, let ext = type.preferredFilenameExtension { name += "." + ext }
        addFile(name: name, mime: type.preferredMIMEType, data: data)
    }

    /// A chip's × (an upload is cancelled; a ready one is not sent) or Retry (attached again from its bytes or
    /// file). A sent message's chips left the box with it.
    public func file(_ kind: String, _ id: String) {
        if kind == "retry" { attachments.retry(id, session: session) } else { attachments.remove(id) }
    }

    /// A send waiting for its uploads, cancelled (the draft and its chips stay).
    public func cancelQueued() {
        guard queued != nil else { return }
        queued = nil
        publish()
    }

    /// The chips changed. A send waiting for them goes once they are all uploaded (none failed); a list without
    /// one of the chips it waits for (removed, or another conversation's) ends the wait.
    private func chipsChanged() {
        if let q = queued, !q.allSatisfy({ id in attachments.chips.contains { $0.id == id } }) { queued = nil }
        if queued != nil, !attachments.hasUploading {
            queued = nil
            if !attachments.hasFailed { send(force: false) }
        }
        onFiles?(attachments.chips)
        publish()
    }

    // MARK: - The `/` list's actions (chat.js `insertCommand`, `dismissPopups`)

    /// A row of the list chosen: its command is the draft (a space after one that takes arguments); the field keeps
    /// the keyboard. A command without arguments is complete: the list stays closed for it.
    public func command(_ text: String) {
        guard composer.mode == "send", let c = catalog?.commands.first(where: { $0.text == text }) else { return }
        draft = ZeroKitCommandCatalog.insertion(for: c)
        closedFor = (c.argumentHint ?? "").isEmpty ? draft : nil
        onDraft?(draft)
        focusRev += 1
        publish()
    }

    /// The list closed by the user (a tap outside it, the keyboard put away): closed for this draft; a change of the
    /// draft opens it again.
    public func dismissCommands() {
        guard menu() != nil else { return }
        closedFor = draft
        publish()
    }
}

/// The ZeroKit composer model as the touch message box's backend.
@MainActor final class ZeroKitComposerBackend: ChatComposerBackend {
    let model: ZeroKitComposerModel
    private let paneOf: @MainActor () -> (machineId: String, paneId: String)?
    private let hiddenOf: @MainActor () -> Bool

    init(model: ZeroKitComposerModel, pane: @escaping @MainActor () -> (machineId: String, paneId: String)?,
         hidden: @escaping @MainActor () -> Bool) {
        self.model = model; paneOf = pane; hiddenOf = hidden
    }

    var pane: (machineId: String, paneId: String)? { paneOf() }
    var composerHidden: Bool { hiddenOf() }
    func input(_ text: String) { model.input(text) }
    func send() { model.sendOrStop() }
    func act(_ kind: String) { model.act(kind) }
    func setting(_ category: String, _ value: String) { model.setting(category, value) }
    func picker(_ category: String) { model.picker(category) }
    func context(_ open: Bool) { model.context(open) }
    func task(_ id: String) { model.task(id) }
    func dismissTask(_ id: String) { model.dismissTask(id) }
    func dismissFinishedTasks() { model.dismissFinishedTasks() }
    func jumpToTask(_ id: String) { model.jumpToTask(id) }
    func attach(_ source: String) { model.attach(source) }
    func file(_ kind: String, _ id: String) { model.file(kind, id) }
    func cancelQueued() { model.cancelQueued() }
    func focused() {}
    func open(_ url: String) { model.open(url) }
    func dropText(_ text: String, quote: Bool) { model.dropText(text, quote: quote) }
    func dropFile(_ suggested: String?, type: UTType, data: Data) { model.dropFile(suggested, type: type, data: data) }
    func command(_ text: String) { model.command(text) }
    func dismissCommands() { model.dismissCommands() }
}
