@testable import AppState
import Foundation
import Observation
import Testing
@testable import ChatHost

/// A conversation that records what the composer asks of it and answers as told.
@MainActor final class RecordingComposerSession: ZeroKitComposerSession {
    var calls: [String] = []
    var sendReceipt = SendReceipt(receipt: "delivered", commandId: "c1")
    var settingReceipt = "delivered"
    /// The attachments of each send.
    var sentAttachments: [[String]] = []
    /// The conversation's limits for attachments (nil: it takes none) and the uploads it began, by file name.
    var policy: AttachmentPolicy?
    var uploads: [String: ManualUpload] = [:]

    func send(_ text: String, attachments: [String], force: Bool) async -> SendReceipt {
        calls.append("send:\(text):\(force)")
        sentAttachments.append(attachments)
        return sendReceipt
    }
    var attachmentPolicy: AttachmentPolicy? { policy }
    func attachFile(path: String) throws -> any AttachmentUpload {
        try attachBytes(name: (path as NSString).lastPathComponent, data: Data(count: 1))
    }
    func attachBytes(name: String, data: Data) throws -> any AttachmentUpload {
        let u = ManualUpload(name: name, size: UInt64(data.count))
        uploads[name] = u
        return u
    }
    func stop() async -> (receipt: String, reason: String?, message: String?) { calls.append("stop"); return ("delivered", nil, nil) }
    func setSetting(category: String, value: String) async -> (receipt: String, reason: String?, message: String?, resultJSON: String?) {
        calls.append("set:\(category)=\(value)")
        return (settingReceipt, nil, nil, nil)
    }
    func verifySession() async -> (commandId: String?, receipt: String, reason: String?, message: String?, resultJSON: String?) {
        calls.append("verify")
        return (nil, "delivered", nil, nil, #"{"outcome":"not_verified","reason":"panel_not_seen"}"#)
    }
    func check(_ id: String) async { calls.append("check:\(id)") }
    func resolve(_ id: String) async -> String? { calls.append("resolve:\(id)"); return nil }
    func retry(_ id: String) async -> (receipt: String, reason: String?, message: String?, commandId: String?) {
        calls.append("retry:\(id)")
        return ("delivered", nil, nil, "c2")
    }
    func dismiss(_ id: String) { calls.append("dismiss:\(id)") }
    /// Contents by id; a missing one is gone, `readError` fails every read.
    var contents: [String: Data] = [:]
    var readError: ChatSendError?
    func readContent(id: String, version: String, size: UInt64, offset: UInt64, maxBytes: UInt64) async throws
        -> (text: String?, data: Data, nextOffset: UInt64, eof: Bool, size: UInt64) {
        calls.append("read:\(id)@\(version)")
        if let readError { throw readError }
        guard let d = contents[id] else { throw ChatSendError(code: "not_found", message: "") }
        return (nil, d, UInt64(d.count), true, UInt64(d.count))
    }
}

/// The conversation a box sends into: the box's text (`read`) when each bubble began.
@MainActor final class BoxAtTheBubble: ZeroKitSentBubbles {
    let read: () -> String
    var box: [String] = []
    init(read: @escaping () -> String) { self.read = read }
    func beginSend(_ text: String, attachments: [SentAttachment]) -> String {
        box.append(read())
        return "sent:local-\(box.count)"
    }
    func endSend(_ id: String, receipt: SendReceipt, withdraw: Bool) {}
}

/// Dismissed task keys kept as the app's chat store keeps them (observed).
@MainActor @Observable final class DismissedStore { var keys: [String] = [] }

@MainActor
@Suite("ZeroKit composer model and the touch box's state", .serialized)
struct ZeroKitComposerModelTests {
    typealias Header = ZeroKitChatTimeline.HeaderState

    private func header(available: Set<String> = ["prompt.submit"], unavailable: [String: String] = [:],
                        overridable: Set<String> = [], gate: String? = nil, working: Bool = false) -> Header {
        var h = Header()
        h.agentName = "Agent"
        h.capabilities.available = available
        h.capabilities.unavailable = unavailable
        h.capabilities.overridable = overridable
        h.capabilities.gateCommand = gate
        h.isWorking = working
        return h
    }

    private func make(_ h: Header, outbox: [OutboxEntryValue] = [], composer: ComposerState = ComposerState(mode: "send", canSend: true),
                      draft: String = "") -> (ZeroKitComposerModel, RecordingComposerSession) {
        let m = ZeroKitComposerModel(), s = RecordingComposerSession()
        m.session = s
        m.reset(draft: draft)
        m.update(header: h, outbox: outbox, composer: composer)
        return (m, s)
    }

    private func box(_ m: ZeroKitComposerModel) -> ComposerBox {
        guard let b = ComposerBox.decode(m.boxJSON()) else {
            Issue.record("the box state does not decode: \(m.boxJSON())")
            return .initial
        }
        return b
    }

    // MARK: - Mode, placeholder, Send and Stop

    @Test func idleWithAnEmptyDraftOffersSendOffAndTheAgentsPlaceholder() {
        let (m, s) = make(header())
        // Send needs the conversation the box sends to.
        defer { withExtendedLifetime(s) {} }
        let b = box(m)
        #expect(b.mode == "send")
        #expect(b.placeholder == "Message Agent")
        #expect(b.fieldEditable)
        #expect(b.control == ComposerBox.Control(look: .send, enabled: false, label: "Send"))
        #expect(b.hintLine == nil)
        m.input("hello")
        let typed = box(m)
        #expect(typed.text == "hello")
        #expect(typed.control.enabled)
    }

    @Test func workingWithAnEmptyDraftIsStopAndATypedDraftIsSend() {
        let (m, s) = make(header(available: ["prompt.submit", "agent.interrupt"], working: true))
        #expect(box(m).control == ComposerBox.Control(look: .stop, enabled: true, label: "Stop response"))
        m.sendOrStop()
        m.input("more")
        #expect(box(m).control.look == .send)
        m.update(header: header(available: ["prompt.submit", "agent.interrupt"], working: true),
                 outbox: [OutboxEntryValue(commandId: "i1", kind: "agent.interrupt", receipt: "pending")], composer: ComposerState(mode: "send", canSend: true))
        m.input("")
        #expect(box(m).control.look == .stopping)
        _ = s
    }

    /// The box is empty when its send's bubble begins: the box's state and the bubble change in one frame.
    @Test func theBoxIsEmptyWhenItsBubbleBegins() async {
        let (m, s) = make(header(), draft: "Rebuild the index")
        var published: String?
        m.onState = { published = $0 }
        let bubbles = BoxAtTheBubble { published.flatMap(ComposerBox.decode)?.text ?? "?" }
        m.bubbles = bubbles
        await m.sendOrStop()?.value
        #expect(bubbles.box == [""], "the box's text as published when the bubble began: \(bubbles.box)")
        #expect(s.calls == ["send:Rebuild the index:false"])
    }

    @Test func stopSendsTheInterrupt() async {
        let (m, s) = make(header(available: ["prompt.submit", "agent.interrupt"], working: true))
        await m.sendOrStop()?.value
        #expect(s.calls == ["stop"])
    }

    @Test func disabledAndReadOnlyModesSayWhyAndOfferNothing() {
        let (m, _) = make(header(), composer: ComposerState(mode: "disabled", reason: "Sending is not available"))
        var b = box(m)
        #expect(b.mode == "disabled")
        #expect(b.placeholder == "Sending is not available")
        #expect(!b.control.enabled)
        m.update(header: header(), outbox: [], composer: ComposerState(mode: "readonly", reason: "View only on this device"))
        b = box(m)
        #expect(b.readOnly)
        #expect(b.reason == "View only on this device")
        #expect(b.chips.isEmpty && b.context == nil && b.links.isEmpty)
    }

    @Test func aDialogOpenAsksForTheAnswerNotAMessage() {
        let (m, _) = make(header(available: [], unavailable: ["prompt.submit": "request_pending"]),
                          composer: ComposerState(mode: "send", canSend: false, sendReason: "request_pending"), draft: "x")
        let b = box(m)
        #expect(b.asking)
        #expect(!b.editable)
        #expect(b.placeholder == "Answer the request above first")
        #expect(b.hint == nil)
        #expect(!b.control.enabled)
    }

    // MARK: - The send gate and Send anyway

    @Test func aBlockedSendSaysWhyWithOpenTerminalAndSendAnyway() async {
        let (m, s) = make(header(available: [], unavailable: ["prompt.submit": "draft_present"], overridable: ["prompt.submit"]),
                          composer: ComposerState(mode: "send", canSend: false, sendReason: "draft_present"), draft: "fix it")
        let b = box(m)
        #expect(!b.control.enabled)
        #expect(b.hint?.text == "Agent's input box in the terminal has text you haven't sent")
        #expect(b.hint?.terminal == true)
        #expect(b.hint?.acts.map(\.act) == ["open-terminal", "anyway"])
        m.act("anyway")
        #expect(box(m).anywayQuestion == "Yahui can't check Agent's screen, so the text is typed as is, added to what is already in the terminal's input box.")
        await m.act("anyway-go")?.value
        #expect(box(m).confirm == nil)
        #expect(s.calls == ["send:fix it:true"])
    }

    @Test func sendAnywayWithAnEmptyDraftAsksNothing() {
        let (m, _) = make(header(available: [], unavailable: ["prompt.submit": "menu_open"], overridable: ["prompt.submit"]),
                          composer: ComposerState(mode: "send", canSend: false, sendReason: "menu_open"))
        m.act("anyway")
        #expect(box(m).confirm == nil)
    }

    @Test func anotherDevicesUnknownWriteOffersUnblock() async {
        let (m, s) = make(header(available: [], unavailable: ["prompt.submit": "outcome_unknown"], gate: "g1"),
                          composer: ComposerState(mode: "send", canSend: false, sendReason: "outcome_unknown"))
        #expect(box(m).hint?.acts.map(\.act) == ["resolve-gate"])
        await m.act("resolve-gate")?.value
        #expect(s.calls == ["resolve:g1"])
    }

    @Test func checkSessionIsOffWithItsReasonOrSaysWhatTheCheckFound() async {
        let (m, s) = make(header(available: ["agent.verify_session"], unavailable: ["prompt.submit": "session_unclear"]),
                          composer: ComposerState(mode: "send", canSend: false, sendReason: "session_unclear"))
        #expect(box(m).hint?.acts.first == ComposerBox.Status.Act(act: "verify-session", label: "Check session", enabled: true))
        await m.act("verify-session")?.value
        #expect(s.calls == ["verify"])
        #expect(box(m).hint?.note == "Agent didn't show which session it's in. Look at the terminal: the command may be in its input box")
        m.update(header: header(available: [], unavailable: ["prompt.submit": "session_unclear", "agent.verify_session": "agent_busy"]),
                 outbox: [], composer: ComposerState(mode: "send", canSend: false, sendReason: "session_unclear"))
        let off = box(m).hint
        #expect(off?.acts.first?.on == false)
        #expect(off?.note == "Can't do this while Agent is working")
    }

    // MARK: - Its own send

    /// The conversation's side of a send: the bubbles begun and ended.
    @MainActor final class RecordingBubbles: ZeroKitSentBubbles {
        var begun: [String] = []
        var ended: [(id: String, receipt: String, withdraw: Bool)] = []
        func beginSend(_ text: String, attachments: [SentAttachment]) -> String {
            begun.append(text)
            return "sent:local-\(begun.count)"
        }
        func endSend(_ id: String, receipt: SendReceipt, withdraw: Bool) { ended.append((id, receipt.receipt, withdraw)) }
    }

    private var settingCatalog: ZeroKitCommandCatalog {
        ZeroKitCommandCatalog(settings: [.init(category: "model", switchKind: "command", scope: "default",
                                               options: [.init(value: "model-a", label: "Model A"), .init(value: "model-b", label: "Model B")])])
    }

    @Test func itsOwnSendClearsTheBoxAtTheClickAndOnlySendWaits() async {
        var h = header(available: ["prompt.submit", "setting.set"])
        h.infoSettings = [.init(category: "model", value: "model-a", label: "model-a")]
        let (m, s) = make(h, draft: "hello")
        m.setCatalog(settingCatalog)
        let bubbles = RecordingBubbles()
        m.bubbles = bubbles
        let t = m.send(force: false)
        // The click: the bubble is begun and the box is empty and editable in the same turn.
        #expect(bubbles.begun == ["hello"])
        var b = box(m)
        #expect(b.text == "" && b.fieldEditable && !b.locked)
        #expect(b.control == ComposerBox.Control(look: .sending, enabled: false, label: "Sending"))
        // The previous send holds the terminal (`input_busy`): no line above the box, the chips as they are.
        var busy = h
        busy.capabilities.available = []
        busy.capabilities.unavailable = ["prompt.submit": "input_busy", "setting.set": "input_busy"]
        m.update(header: busy, outbox: [], composer: ComposerState(mode: "send", canSend: false, sendReason: "input_busy"))
        m.input("next one")
        b = box(m)
        #expect(b.text == "next one" && b.fieldEditable)
        #expect(b.hint == nil && b.status == nil)
        #expect(b.chip("model")?.action == "menu")
        // Only Send waits: Enter keeps the text in the box.
        #expect(m.send(force: false) == nil)
        #expect(box(m).text == "next one")
        await t?.value
        #expect(s.calls == ["send:hello:false"])
        #expect(bubbles.ended.map(\.withdraw) == [false])
        #expect(box(m).text == "next one" && !m.sending)
    }

    /// With the agent working and the box empty the touch box's button stays Stop from the click on: while its own send
    /// holds the terminal's write gate (`agent.interrupt` off for `input_busy`), before its receipt and after it until
    /// the gate is let go; not for another device's write. Before: Sending, off, then Send, off, for as long as the
    /// gate was held.
    @Test func stopStaysWhileItsOwnSendHoldsTheGate() async {
        let working = header(available: ["prompt.submit", "agent.interrupt"], working: true)
        func gated(_ command: String?) -> Header {
            header(available: [], unavailable: ["prompt.submit": "input_busy", "agent.interrupt": "input_busy"], gate: command, working: true)
        }
        let busy = ComposerState(mode: "send", canSend: false, sendReason: "input_busy")
        let stop = ComposerBox.Control(look: .stop, enabled: true, label: "Stop response")
        let (m, s) = make(working, draft: "kiwi")
        #expect(box(m).control.look == .send)
        let t = m.send(force: false)
        #expect(box(m).control == stop, "the click: the box is empty")
        m.update(header: gated(nil), outbox: [], composer: busy)
        #expect(box(m).control == stop, "its send holds the gate, its receipt not in")
        await t?.value
        m.update(header: gated("c1"), outbox: [OutboxEntryValue(commandId: "c1", kind: "prompt.submit", text: "kiwi", receipt: "delivered")],
                 composer: busy)
        #expect(box(m).control == stop, "its receipt in, the gate still naming its send")
        m.update(header: working, outbox: [], composer: ComposerState(mode: "send", canSend: true))
        #expect(box(m).control == stop, "the gate let go")
        m.update(header: gated("c9"), outbox: [], composer: busy)
        #expect(box(m).control == ComposerBox.Control(look: .send, enabled: false, label: "Send"), "another device's send holds the gate")
        #expect(s.calls == ["send:kiwi:false"])
    }

    /// Stop pressed while its own send holds the gate goes once that send's receipt is in (the gate refuses a stop until
    /// then). Before: the button was not Stop, and pressing it sent nothing.
    @Test func stopPressedWhileItsOwnSendWaitsGoesAfterItsReceipt() async {
        let (m, s) = make(header(available: ["prompt.submit", "agent.interrupt"], working: true), draft: "kiwi")
        let t = m.send(force: false)
        m.update(header: header(available: [], unavailable: ["prompt.submit": "input_busy", "agent.interrupt": "input_busy"], working: true),
                 outbox: [], composer: ComposerState(mode: "send", canSend: false, sendReason: "input_busy"))
        let pressed = m.sendOrStop()
        #expect(pressed != nil, "Stop is offered")
        await pressed?.value
        await t?.value
        #expect(s.calls == ["send:kiwi:false", "stop"])
    }

    @Test func refusedWithAnEmptyBoxTheTextComesBackWithTheReason() async {
        for overridable in [true, false] {
            let (m, s) = make(header(), draft: "hello")
            let bubbles = RecordingBubbles()
            m.bubbles = bubbles
            s.sendReceipt = SendReceipt(receipt: "refused", reason: "menu_open", commandId: "c9", overridable: overridable)
            await m.send(force: false)?.value
            let b = box(m)
            #expect(b.text == "hello" && b.fieldEditable)
            #expect(b.status?.bad == true && b.status?.head == "Not sent")
            #expect(b.status?.words == "A menu is open in Agent's terminal")
            #expect(b.status?.acts.map(\.act) == ["open-terminal"] + (overridable ? ["anyway"] : []) + ["dismiss-receipt"])
            // The box emptied by the user: nothing to send anyway; Dismiss stays.
            m.input("")
            #expect(box(m).status?.acts.map(\.act) == ["open-terminal", "dismiss-receipt"])
            m.input("hello")
            // Withdrawn: its bubble goes and its entry is let go.
            #expect(bubbles.ended.map(\.withdraw) == [true])
            #expect(s.calls == ["send:hello:false", "dismiss:c9"])
            m.act("dismiss-receipt")
            #expect(box(m).status == nil)
        }
    }

    @Test func refusedWithTextInTheBoxNothingIsOverwritten() async {
        let (m, s) = make(header(), draft: "hello")
        let bubbles = RecordingBubbles()
        m.bubbles = bubbles
        s.sendReceipt = SendReceipt(receipt: "refused", reason: "menu_open", commandId: "c9", overridable: true)
        let t = m.send(force: false)
        m.input("something else")
        await t?.value
        let b = box(m)
        #expect(b.text == "something else" && b.status == nil)
        // The bubble stays, marked Not sent, its entry kept for its actions.
        #expect(bubbles.ended.map(\.withdraw) == [false])
        #expect(s.calls == ["send:hello:false"])
    }

    @Test func aRefusalForAnUnsupportedVersionSaysSoWithItsDetails() async {
        let (m, s) = make(header(), draft: "hello")
        s.sendReceipt = SendReceipt(receipt: "refused", reason: "screen_unknown", commandId: nil,
                                    diagnosis: ScreenDiagnosisValue(screenShape: "box:3", agentVersion: "1.2.0"))
        await m.send(force: false)?.value
        let b = box(m)
        #expect(b.status?.words == "Yahui doesn't support Agent 1.2 yet")
        #expect(b.status?.details == ComposerBox.Status.Details(screenShape: "box:3", agentVersion: "1.2.0"))
    }

    @Test func anUnknownOrUnconfirmedResultIsTheBubblesNotTheBoxs() async {
        let (m, s) = make(header(), draft: "hello")
        s.sendReceipt = SendReceipt(receipt: "unknown", commandId: "c3")
        await m.send(force: false)?.value
        for e in [OutboxEntryValue(commandId: "c3", kind: "prompt.submit", text: "hello", receipt: "unknown"),
                  OutboxEntryValue(commandId: "c3", kind: "prompt.submit", text: "hello", receipt: "delivered", unconfirmed: "source_lost")] {
            m.update(header: header(), outbox: [e], composer: ComposerState(mode: "send", canSend: true))
            m.input("next")
            let b = box(m)
            #expect(b.status == nil && b.fieldEditable && b.control.enabled)
        }
    }

    // MARK: - Model, effort, context, links

    private var catalog: ZeroKitCommandCatalog {
        ZeroKitCommandCatalog(settings: [
            .init(category: "model", switchKind: "command", scope: "default",
                  options: [.init(value: "model-a", label: "Model A"), .init(value: "model-b", label: "Model B", description: "Faster")]),
            .init(category: "effort", switchKind: "terminal", terminalCommand: "/effort"),
        ])
    }

    @Test func settingChipsFollowTheCapabilities() async {
        var h = header(available: ["prompt.submit", "setting.set"])
        h.infoSettings = [.init(category: "model", value: "model-a", label: "model-a"), .init(category: "effort", value: "high", label: "High")]
        let (m, s) = make(h)
        m.setCatalog(catalog)
        var b = box(m)
        #expect(b.chip("model")?.action == "menu")
        #expect(b.chip("model")?.label == "Model A")
        #expect(b.chip("model")?.note == "Also becomes the default for new sessions")
        #expect(b.choice("model") == .options([.init(value: "model-a", label: "Model A", detail: nil, checked: true),
                                               .init(value: "model-b", label: "Model B", detail: "Faster", checked: false)]))
        #expect(b.chip("effort")?.action == "terminal")
        #expect(b.chip("effort")?.command == "/effort")
        let t = m.setting("model", "model-b")
        #expect(box(m).capsule?.busy == true)
        await t?.value
        b = box(m)
        #expect(s.calls == ["set:model=model-b"])
        #expect(b.chip("model")?.unconfirmed == true)
        #expect(b.chip("model")?.label == "Model B")
        // Without `setting.set` the menu is not offered.
        var off = h; off.capabilities.available = ["prompt.submit"]
        m.update(header: off, outbox: [], composer: ComposerState(mode: "send", canSend: true))
        #expect(box(m).chip("model")?.action == "none")
    }

    /// An alias is current by the model it resolves to (`resolved_model`), as the source lists aliases (the default
    /// with `[1m]`, several aliases on one model); a model several aliases resolve to marks none, also by their
    /// repeated label. The effort menu follows the matched model. Constructed protocol data.
    @Test func anAliasIsCurrentByTheModelItResolvesTo() {
        let json = """
        {"settings": [
          {"category": "model", "switch": "command", "options": [
            {"value": "default", "label": "Default (recommended)", "resolved_model": "router/model-a[1m]"},
            {"value": "opus", "label": "router/model-a", "resolved_model": "router/model-a"},
            {"value": "fable", "label": "Fable", "description": "Fable 5.2 · Most capable", "resolved_model": "claude-fable-5-2", "efforts": ["low", "high"]},
            {"value": "sonnet", "label": "router/model-a", "resolved_model": "router/model-a"}]},
          {"category": "effort", "switch": "command", "options": [{"value": "low"}, {"value": "medium"}, {"value": "high"}]}]}
        """
        let checked = { (b: ComposerBox) -> [String] in
            guard case .options(let rows) = b.choice("model") else { return ["no menu"] }
            return rows.filter(\.checked).map(\.value)
        }
        for (model, label, marked) in [("claude-fable-5-2", "Fable", ["fable"]), ("router/model-a[1m]", "Default (recommended)", ["default"]),
                                       ("router/model-a", "router/model-a", [String]())] {
            var h = header(available: ["prompt.submit", "setting.set"])
            h.infoSettings = [.init(category: "model", value: model, label: model), .init(category: "effort", value: "low", label: "low")]
            let (m, _) = make(h)
            m.setCatalog(ZeroKitCommandCatalog.parse(json))
            let b = box(m)
            #expect(b.chip("model")?.label == label, "\(model)")
            #expect(checked(b) == marked, "\(model)")
        }
        let catalog = ZeroKitCommandCatalog.parse(json)
        #expect(catalog?.efforts(forModel: "claude-fable-5-2") == ["low", "high"])
        #expect(catalog?.efforts(forModel: "router/model-a") == nil)
    }

    @Test func aRefusedSettingMarksTheChipFailed() async {
        var h = header(available: ["prompt.submit", "setting.set"])
        h.infoSettings = [.init(category: "model", value: "model-a", label: "model-a")]
        let (m, s) = make(h)
        m.setCatalog(catalog)
        s.settingReceipt = "refused"
        await m.setting("model", "model-b")?.value
        #expect(box(m).capsule?.failed == true)
        #expect(box(m).chip("model")?.label == "Model A")
    }

    @Test func contextUsageAsTheRingAndThePopoversReading() {
        var h = header()
        h.usedTokens = 50_000; h.windowTokens = 200_000
        let (m, _) = make(h)
        var c = box(m).context
        #expect(c?.percent == 25)
        #expect(c?.label == "Context 50k / 200k · 25%")
        #expect(c?.top == ComposerBox.Context.Top(head: "25% used", amount: "50k / 200k"))
        #expect(c?.open == false)
        m.context(true)
        c = box(m).context
        #expect(c?.open == true)
        h.windowEstimated = true; h.usedTokens = 12_345
        m.update(header: h, outbox: [], composer: ComposerState(mode: "send", canSend: true))
        c = box(m).context
        #expect(c?.label == "Context 12k / ~200k · ~6% · window estimated")
        #expect(c?.top?.amount == "12.3k / ~200k")
    }

    /// A breakdown as an agent reports it (03.03 §7.2.1): counted categories, the room, a deferred one, the lists.
    static let report = #"""
    {"estimated":true,"used_tokens":98400,"window_tokens":200000,
     "categories":[{"kind":"system_prompt","label":"System prompt","tokens":3100},
                   {"kind":"messages","label":"Messages","tokens":73900,"percent":36.95},
                   {"kind":"free","label":"Free space","tokens":69200},
                   {"kind":"autocompact_buffer","label":"Autocompact buffer","tokens":45000},
                   {"kind":"system_tools","label":"System tools (deferred)","tokens":4400,"deferred":true},
                   {"kind":"novel","label":"Something new","tokens":1000}],
     "memory_files":[{"name":"/Users/example/src/kingfish/AGENTS.md","source":"Project","tokens":1200},
                     {"name":"/Users/example/.config/agent/RULES.md","source":"User","tokens":476}],
     "mcp_servers":[{"name":"demo-docs","count":30,"tokens":9600},{"name":"demo-search","source":"Plugin","count":4,"tokens":1250000}]}
    """#

    private func breakdownHeader(at: Int? = 98_400, version: String = "v1") -> Header {
        var h = header()
        h.usedTokens = 98_400; h.windowTokens = 200_000; h.cwd = "/Users/example/src/kingfish"
        h.breakdown = .init(contentId: "bd-1", version: version, size: UInt64(Self.report.utf8.count), observedAt: "2026-01-05T10:00:00Z",
                            atUsedTokens: at)
        return h
    }

    @Test func theOpenPopoverReadsTheBreakdownOnceAndShowsItAsThePageDoes() async throws {
        let (m, s) = make(breakdownHeader())
        s.contents["bd-1"] = Data(Self.report.utf8)
        m.home = "/Users/example"
        m.now = { ZeroKitContextBreakdown.date("2026-01-05T10:05:30Z")! }
        // Closed: nothing read, no detail.
        #expect(box(m).context?.detail == nil)
        #expect(s.calls.isEmpty)
        let read = m.context(true)
        // Open: loading until the content is in.
        #expect(box(m).context?.detail?.state == "loading")
        await read?.value
        let c = try #require(box(m).context)
        let d = try #require(c.detail)
        #expect(s.calls == ["read:bd-1@v1"])
        #expect(d.state == "ready" && !d.stale && d.update == nil && d.message == nil)
        #expect(d.foot == "Estimated as of 5 min ago")
        #expect(c.top == .init(head: "49% used", amount: "98.4k / 200k"), "the report's own total")
        #expect(d.rows.map(\.label) == ["System prompt", "Messages", "Something new", "Free space", "Autocompact buffer", "System tools (deferred)"])
        #expect(d.rows.map(\.part) == ["counted", "counted", "counted", "room", "room", "deferred"])
        #expect(d.rows.map(\.kind) == ["system_prompt", "messages", "other", "free", "autocompact_buffer", "system_tools"])
        #expect(d.rows.map(\.tokens) == ["3.1k", "73.9k", "1k", "69.2k", "45k", "4.4k"])
        #expect(d.rows.map(\.percent) == ["1.6%", "37%", "0.5%", "34.6%", "22.5%", "—"])
        #expect(d.bar?.segs.map(\.kind) == ["system_prompt", "messages", "other", "free", "autocompact_buffer"])
        #expect(d.bar?.rest == 7800)
        #expect(d.groups.map(\.head) == ["Memory files", "Deferred MCP tools"])
        #expect(d.groups[0].rows.map(\.name) == ["AGENTS.md", "~/.config/agent/RULES.md"])
        #expect(d.groups[0].count == 2)
        #expect(d.groups[1].count == 34)
        #expect(d.groups[1].rows.map(\.source) == ["30 tools", "Plugin · 4 tools"])
        #expect(d.groups[1].rows.map(\.tokens) == ["9.6k", "1.3M"])
        // Closed and opened again: not read again.
        m.context(false)
        #expect(box(m).context?.detail == nil)
        await m.context(true)?.value
        #expect(s.calls == ["read:bd-1@v1"])
        // The reading moved since the report: stale, with how to update it.
        var moved = breakdownHeader(); moved.usedTokens = 120_000
        m.update(header: moved, outbox: [], composer: ComposerState(mode: "send", canSend: true))
        #expect(box(m).context?.detail?.stale == true)
        #expect(box(m).context?.detail?.update == "Run /context to update")
    }

    @Test func aBreakdownThatCannotBeReadSaysSoAndIsReadAgainWhenOpenedAgain() async {
        let (m, s) = make(breakdownHeader())
        s.readError = ChatSendError(code: "unreachable", message: "")
        await m.context(true)?.value
        #expect(box(m).context?.detail?.state == "failed")
        #expect(box(m).context?.detail?.message == "Couldn't load it")
        s.readError = nil
        s.contents["bd-1"] = Data(Self.report.utf8)
        m.context(false)
        await m.context(true)?.value
        #expect(box(m).context?.detail?.state == "ready")
        #expect(s.calls == ["read:bd-1@v1", "read:bd-1@v1"])
        // A new version while open is read; one no longer there is gone.
        m.update(header: breakdownHeader(version: "v2"), outbox: [], composer: ComposerState(mode: "send", canSend: true))
        for _ in 0..<50 where box(m).context?.detail?.state == "loading" { await Task.yield() }
        #expect(s.calls.last == "read:bd-1@v2")
        s.contents = [:]
        m.update(header: { var h = breakdownHeader(version: "v3"); h.breakdown = .init(contentId: "bd-9", version: "v3", size: 10, observedAt: nil, atUsedTokens: nil); return h }(),
                 outbox: [], composer: ComposerState(mode: "send", canSend: true))
        for _ in 0..<50 where box(m).context?.detail?.state == "loading" { await Task.yield() }
        #expect(box(m).context?.detail?.state == "gone")
        #expect(box(m).context?.detail?.message == "No longer available")
        #expect(box(m).context?.detail?.stale == true, "no reading when it was reported: stale once there is one")
    }

    @Test func theConversationsAgentNamesThePlaceholder() {
        let tl = ZeroKitChatTimeline()
        tl.apply(.apply(headerJSON: #"{"conversation":{"id":"c1","agent":{"kind":"claude"},"generation":"g1"}}"#, upserts: [], removed: []))
        #expect(tl.header.agentName == "Claude")
        tl.apply(.apply(headerJSON: #"{"conversation":{"id":"c1","agent":{"kind":"codex","name":"Ferret"},"generation":"g1"}}"#, upserts: [], removed: []))
        #expect(tl.header.agentName == "Ferret")
        let m = ZeroKitComposerModel()
        m.update(header: tl.header, outbox: [], composer: ComposerState(mode: "send", canSend: true))
        #expect(box(m).placeholder == "Message Ferret")
    }

    // MARK: - The tasks

    private func task(_ id: String, kind: String? = "subagent", title: String? = nil, state: String?, child: String? = nil,
                      launchedBy: String? = nil, parent: String? = nil, started: String? = nil, ms: Int? = nil) -> ZeroKitChatTimeline.LiveTaskItem {
        .init(id: id, kind: kind, title: title, state: state, childConversationId: child, launchedBy: launchedBy, parentTaskId: parent,
              model: nil, lastEvent: nil, startedAt: started, durationMs: ms, toolCalls: nil, tokens: nil)
    }

    private func withTasks(_ tasks: [ZeroKitChatTimeline.LiveTaskItem]) -> Header {
        var h = header(); h.tasks = tasks; return h
    }

    @Test func theTasksAreTheButtonAndTheSheetsRowsAsThePageSendsThem() throws {
        // A finished parent with a running child: the child at the top level by its own state; a running parent's
        // finished child beneath it; one waiting on background work; a task without a title named by its launch.
        let (m, _) = make(withTasks([
            task("done-1", title: "Old review", state: "completed", child: "conv-d1", ms: 125_000),
            task("run-1", title: "Explore the reader", state: "running", child: "conv-r1", started: "2026-01-05T10:00:00Z"),
            task("sh-1", kind: "background_shell", state: "completed", launchedBy: "call-7", parent: "run-1", ms: 40_000),
            task("kid-1", title: "Child of old", state: "running", parent: "done-1"),
            task("wait-1", title: "Waiting one", state: "waiting_background", child: "conv-w1", started: "2026-01-05T09:00:00Z"),
            task("mon-1", kind: "file_watch", title: "Watch", state: "pending"),
        ]))
        m.launchName = { $0 == "call-7" ? "npm test" : nil }
        let b = box(m)
        let t = try #require(b.tasks)
        #expect(t.rows.map(\.id) == ["run-1", "sh-1", "kid-1", "mon-1", "wait-1", "done-1"])
        #expect(t.rows.map(\.parent) == [nil, "run-1", nil, nil, nil, nil])
        #expect(t.rows.map(\.name) == ["Explore the reader", "npm test", "Child of old", "Watch", "Waiting one", "Old review"])
        #expect(t.rows.map(\.kindLabel) == ["Sub-agent", "Background shell", "Sub-agent", "File watch", "Sub-agent", "Sub-agent"])
        #expect(t.rows.map(\.since) == ["2026-01-05T10:00:00Z", nil, nil, nil, nil, nil], "only a running one is timed")
        #expect(t.rows.map(\.duration) == [nil, "40s", nil, nil, nil, "2m 05s"])
        #expect(t.rows.map(\.child) == ["conv-r1", nil, nil, nil, "conv-w1", "conv-d1"])
        #expect(b.tasksButton == 3, "run-1, kid-1 and mon-1 run")
        #expect(t.sections.running.map(\.id) == ["run-1", "sh-1", "kid-1", "mon-1"])
        #expect(t.sections.running.map(\.depth) == [0, 1, 0, 0])
        #expect(t.sections.waiting.map(\.id) == ["wait-1"])
        #expect(t.sections.finished.map { $0.map(\.id) } == [["done-1"]])
        // No task: no button.
        m.update(header: withTasks([]), outbox: [], composer: ComposerState(mode: "send", canSend: true))
        #expect(box(m).tasks == nil && box(m).tasksButton == nil)
    }

    @Test func dismissedTasksLeaveTheBoxWhenTheyAreDismissed() async {
        let store = DismissedStore()
        let (m, _) = make(withTasks([task("a", title: "A", state: "running"), task("b", title: "B", state: "completed", started: "2026-01-05T10:00:00Z")]))
        m.dismissedOf = { store.keys }
        #expect(box(m).tasks?.rows.map(\.id) == ["a", "b"])
        store.keys = ["b@2026-01-05T10:00:00Z"]
        for _ in 0..<50 where box(m).tasks?.rows.count == 2 { await Task.yield() }
        #expect(box(m).tasks?.rows.map(\.id) == ["a"], "a dismissal updates the box without a new header")
        // A running task with that key is not dismissed.
        store.keys = ["a"]
        for _ in 0..<50 where box(m).tasks?.rows.count == 1 { await Task.yield() }
        #expect(box(m).tasks?.rows.map(\.id) == ["a", "b"])
    }

    @Test func aSubAgentRowOpensItsConversationAndItsStateFollows() {
        let (m, _) = make(withTasks([task("r", title: "Reader", state: "running", child: "conv-r"), task("s", kind: "background_shell", title: "Shell", state: "running")]))
        var opened: [String] = [], states: [String] = []
        m.onOpenTask = { opened.append("\($0)|\($1)|\($2 ?? "-")") }
        m.onTaskState = { states.append("\($0)|\($1 ?? "-")") }
        m.task("s")
        #expect(opened.isEmpty, "a shell opens nothing")
        m.task("r")
        #expect(opened == ["conv-r|Reader|running"])
        m.update(header: withTasks([task("r", title: "Reader", state: "completed", child: "conv-r")]), outbox: [], composer: ComposerState(mode: "send", canSend: true))
        #expect(states == ["conv-r|completed"])
        m.taskSheetClosed()
        m.update(header: withTasks([task("r", title: "Reader", state: "failed", child: "conv-r")]), outbox: [], composer: ComposerState(mode: "send", canSend: true))
        #expect(states == ["conv-r|completed"], "not followed once the sheet closed")
    }

    @Test func webLinksOnly() {
        var h = header()
        h.links = [.init(url: "https://example.com/pr/1", label: "#1", kind: "pull_request"), .init(url: "file:///tmp/x", label: "x", kind: nil)]
        let (m, _) = make(h)
        #expect(box(m).links == [ComposerBox.Link(url: "https://example.com/pr/1", label: "#1", kind: "pull_request")])
    }

    // MARK: - The backends

    @Test func theZeroKitBackendRoutesEachBoxActionToTheModel() async {
        let (m, s) = make(header(available: ["prompt.submit", "setting.set"]))
        m.setCatalog(catalog)
        var opened: [String] = []
        m.onOpenLink = { opened.append($0) }
        let link = ChatComposerLink()
        link.backend = ZeroKitComposerBackend(model: m, pane: { ("machine-a", "p1") }, hidden: { false })
        m.onState = { [weak link] in link?.update($0) }
        link.input("hi")
        #expect(m.draft == "hi")
        link.context(true)
        #expect(m.contextOpen == false)  // no reading: no popover
        link.open("https://example.com")
        #expect(opened == ["https://example.com"])
        link.dropText("quoted", quote: true)
        #expect(m.draft == "hi\n\n> quoted")
        link.send()
        #expect(m.sending)
        while m.sending { await Task.yield() }
        #expect(s.calls == ["send:hi\n\n> quoted:false"])
        #expect(link.pane?.machineId == "machine-a")
        #expect(ComposerBox.decode(link.stateJSON ?? "")?.text == "")
    }

    @Test func theWebBackendCallsThePageAsBefore() {
        var calls: [String] = []
        let link = ChatComposerLink()
        link.backend = ChatWebComposerBackend(run: { calls.append($0) })
        link.input("a\"b")
        link.send()
        link.act("retry")
        link.setting("model", "m-1")
        link.picker("effort")
        link.context(true)
        link.task("t1")
        link.attach("photos")
        link.removeFile("f1")
        link.retryFile("f2")
        link.cancelQueued()
        link.focused()
        link.dropText("q", quote: true)
        #expect(calls == [
            "yahuiChat.composer.input(\(ChatWebController.js("a\"b")))",
            "yahuiChat.composer.send()",
            "yahuiChat.composer.act(\(ChatWebController.js("retry")))",
            "yahuiChat.composer.setting(\(ChatWebController.js("model")),\(ChatWebController.js("m-1")))",
            "yahuiChat.composer.picker(\(ChatWebController.js("effort")))",
            "yahuiChat.composer.context(true)",
            "yahuiChat.composer.task(\(ChatWebController.js("t1")))",
            "yahuiChat.composer.attach(\(ChatWebController.js("photos")))",
            "yahuiChat.composer.file(\(ChatWebController.js("remove")),\(ChatWebController.js("f1")))",
            "yahuiChat.composer.file(\(ChatWebController.js("retry")),\(ChatWebController.js("f2")))",
            "yahuiChat.composer.cancelQueued()",
            "yahuiChat.composer.focused()",
            "yahuiChat.composer.drop(\(ChatWebController.js("q")),true)",
        ])
    }

    @Test func aZeroKitChatsBoxHasASourceOnceTheConversationSaysWhatItCanDo() async {
        let c = ZeroKitChatController(machineId: "machine-a", paneId: "p1", model: nil)
        c.applyPush(.composer(ComposerState(mode: "send", canSend: true)))
        for _ in 0..<200 where c.composerLink.stateJSON == nil { await Task.yield() }
        let b = ComposerBox.decode(c.composerLink.stateJSON ?? "")
        #expect(b?.mode == "send")
        #expect(b?.fieldEditable == true)
    }
}
