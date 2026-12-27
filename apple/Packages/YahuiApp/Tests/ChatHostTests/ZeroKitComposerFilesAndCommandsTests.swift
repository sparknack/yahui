@testable import AppState
import Foundation
import Testing
import UniformTypeIdentifiers
@testable import ChatHost

/// An upload the test moves on: its progress, then ready, failed or cancelled.
final class ManualUpload: AttachmentUpload, @unchecked Sendable {
    let name: String
    let size: UInt64
    private let stream: AsyncStream<AttachmentProgress>
    private let feed: AsyncStream<AttachmentProgress>.Continuation
    private var iterator: AsyncStream<AttachmentProgress>.AsyncIterator?
    private(set) var cancelled = false

    init(name: String, size: UInt64) {
        self.name = name; self.size = size
        let pair = AsyncStream.makeStream(of: AttachmentProgress.self)
        stream = pair.stream
        feed = pair.continuation
        iterator = pair.stream.makeAsyncIterator()
    }

    func progress() -> AttachmentProgress { AttachmentProgress(name: name, size: size, sent: 0, state: .preparing) }
    func next() async -> AttachmentProgress? { await iterator?.next() }
    func cancel() { cancelled = true; feed.finish() }

    func sent(_ n: UInt64) { feed.yield(AttachmentProgress(name: name, size: size, sent: n, state: .uploading)) }
    func ready(_ id: String) {
        feed.yield(AttachmentProgress(name: name, size: size, sent: size,
                                      state: .ready(AttachmentInfo(id: id, kind: "upload", name: name, size: size, mime: nil, path: "/tmp/\(name)"))))
        feed.finish()
    }
    func fail(_ code: String) {
        feed.yield(AttachmentProgress(name: name, size: size, sent: 0, state: .failed(code: code, message: "")))
        feed.finish()
    }
}

/// The touch box's attachments and its `/` list as ZeroKit's composer model gives them, from constructed protocol
/// data (chat.js `sendState`, `send`, `setAttachments`, `attach`, `file`, `cancelQueued`; commands.js `menu`,
/// `insertion`, `warning`).
@MainActor
@Suite("ZeroKit composer: attachments and the / list", .serialized)
struct ZeroKitComposerFilesAndCommandsTests {
    typealias Header = ZeroKitChatTimeline.HeaderState

    /// The model holds its session weakly (the controller owns it): the test's sessions live as long as the test.
    private final class Kept { var sessions: [RecordingComposerSession] = [] }
    private let kept = Kept()

    private func header(available: Set<String> = ["prompt.submit"], working: Bool = false) -> Header {
        var h = Header()
        h.agentName = "Agent"
        h.capabilities.available = available
        h.isWorking = working
        return h
    }

    /// A composer on a conversation that takes up to three files of 1 KiB (`policy`), with its own draft key.
    private func make(policy: AttachmentPolicy? = AttachmentPolicy(maxBytes: 1024, maxCount: 3), header h: Header? = nil,
                      composer: ComposerState = ComposerState(mode: "send", canSend: true), draft: String = "",
                      key: String = "machine-a/conv-\(UUID().uuidString)") -> (ZeroKitComposerModel, RecordingComposerSession) {
        let m = ZeroKitComposerModel(), s = RecordingComposerSession()
        kept.sessions.append(s)
        s.policy = policy
        m.session = s
        m.reset(draft: draft)
        m.attachScope(machineId: "machine-a", draftKey: key)
        m.update(header: h ?? header(), outbox: [], composer: composer)
        return (m, s)
    }

    private func box(_ m: ZeroKitComposerModel) -> ComposerBox {
        guard let b = ComposerBox.decode(m.boxJSON()) else {
            Issue.record("the box state does not decode: \(m.boxJSON())")
            return .initial
        }
        return b
    }

    /// Waits (up to 2 s) for the uploads' progress to reach the model.
    private func settle(_ done: () -> Bool) async {
        for _ in 0..<400 where !done() { try? await Task.sleep(for: .milliseconds(5)) }
    }

    private func bytes(_ n: Int) -> Data { Data(repeating: 7, count: n) }

    // MARK: - Send anyway

    /// A send held back for a reason the user may override offers Send anyway only with something to send: text or a
    /// file. An empty box offers it not (its tap would send nothing).
    @Test func sendAnywayIsOfferedOnlyWithTextOrFiles() {
        var h = header(available: [])
        h.capabilities.unavailable = ["prompt.submit": "draft_present"]
        h.capabilities.overridable = ["prompt.submit"]
        let (m, _) = make(header: h, composer: ComposerState(mode: "send", canSend: false, sendReason: "draft_present"))
        let offered = { (self.box(m).hint?.acts.map(\.act) ?? []).contains("anyway") }
        #expect(box(m).hint != nil, "the sentence above the box says why Send is off")
        #expect(!offered(), "an empty box")
        m.input("fix it")
        #expect(offered(), "the box holds text")
        m.input("  ")
        #expect(!offered(), "white space only")
        m.addFile(name: "a.png", mime: "image/png", data: bytes(20))
        #expect(!m.attachments.chips.isEmpty)
        #expect(offered(), "a file alone")
    }

    // MARK: - "+"

    @Test func plusIsOfferedWhileTheConversationTakesAttachmentsAndTheBoxSends() {
        var picked: [String] = []
        let (none, _) = make(policy: nil)
        none.onPick = { picked.append($0) }
        #expect(box(none).attach == ComposerBox.Attach(can: false, queued: false))
        none.attach("photos")
        #expect(picked.isEmpty, "no pickers for a conversation that takes no attachments")

        let (m, _) = make()
        m.onPick = { picked.append($0) }
        #expect(box(m).attach.can)
        m.attach("photos")
        m.attach("anything")
        #expect(picked == ["photos", "files"])
        m.update(header: header(), outbox: [], composer: ComposerState(mode: "readonly", reason: "View only on this device"))
        #expect(!box(m).attach.can)
        m.attach("files")
        #expect(picked == ["photos", "files"], "not while the box does not send")
    }

    // MARK: - Chips

    @Test func aPickedFileIsAChipWithItsProgressUntilItIsReady() async throws {
        let (m, s) = make()
        let link = ChatComposerLink()
        m.onFiles = { [weak link] in link?.setFiles($0) }
        m.addFile(name: "plan.png", mime: "image/png", data: bytes(200))
        #expect(m.attachments.chips.map(\.state) == ["preparing"])
        #expect(link.files.map(\.name) == ["plan.png"])
        var b = box(m)
        #expect(b.send.uploading && b.send.progress == 0)
        #expect(b.control.look == .uploading(0))
        let up = try #require(s.uploads["plan.png"])
        up.sent(100)
        await settle { m.attachments.chips.first?.state == "uploading" }
        b = box(m)
        #expect(b.send.progress == 50)
        #expect(link.files.first?.fraction == 0.5)
        up.ready("att-1")
        await settle { m.attachments.chips.first?.state == "ready" }
        b = box(m)
        #expect(!b.send.uploading)
        #expect(b.control == ComposerBox.Control(look: .send, enabled: true, label: "Send"), "a file alone can be sent")
        #expect(link.files.first?.state == "ready")
    }

    @Test func aFileOverTheLimitsIsAFailedChipThatHoldsSendUntilRemovedOrRetried() async throws {
        let (m, s) = make(draft: "look at this")
        m.addFile(name: "big.bin", mime: nil, data: bytes(4096))
        #expect(m.attachments.chips.map(\.state) == ["failed"])
        #expect(m.attachments.chips.first?.error?.hasPrefix("Larger than") == true)
        var b = box(m)
        #expect(!b.control.enabled)
        #expect(b.send.why == "Remove or retry the attachment that failed")
        #expect(b.hintLine?.text == "Remove or retry the attachment that failed", "said next to the box")
        #expect(m.send(force: false) == nil)
        #expect(s.calls.isEmpty)
        m.file("remove", m.attachments.chips[0].id)
        b = box(m)
        #expect(m.attachments.chips.isEmpty)
        #expect(b.control.enabled && b.send.why == nil)

        // A failed upload: Retry attaches it again from its bytes.
        m.addFile(name: "notes.txt", mime: "text/plain", data: bytes(10))
        try #require(s.uploads["notes.txt"]).fail("connection_lost")
        await settle { m.attachments.chips.first?.state == "failed" }
        #expect(m.attachments.chips.first?.error == "The machine can't be reached. Retry when it's back.")
        let failed = m.attachments.chips[0].id
        m.file("retry", failed)
        #expect(m.attachments.chips.map(\.state) == ["preparing"])
        #expect(m.attachments.chips[0].id != failed)
    }

    @Test func aSendCarriesTheReadyAttachmentsAndTheChipsGoWithIt() async throws {
        let (m, s) = make(draft: "look")
        m.addFile(name: "a.png", mime: "image/png", data: bytes(20))
        try #require(s.uploads["a.png"]).ready("att-a")
        await settle { m.attachments.chips.first?.state == "ready" }
        let t = m.sendOrStop()
        // The chips leave the box with the message at the click: the bubble shows them.
        #expect(m.attachments.chips.isEmpty && box(m).text == "")
        await t?.value
        #expect(s.calls == ["send:look:false"])
        #expect(s.sentAttachments == [["att-a"]])
        #expect(m.attachments.chips.isEmpty)
        #expect(box(m).text == "")
        #expect(SentAttachments.shared.send(machineId: "machine-a", commandId: "c1")?.map(\.attachmentId) == ["att-a"],
                "kept for the transcript's row")

        // A file alone: sent with no text.
        m.addFile(name: "b.png", mime: "image/png", data: bytes(20))
        try #require(s.uploads["b.png"]).ready("att-b")
        await settle { m.attachments.chips.first?.state == "ready" }
        await m.sendOrStop()?.value
        #expect(s.calls.last == "send::false")
        #expect(s.sentAttachments.last == ["att-b"])
    }

    /// A picture sent is kept for the transcript at the click, before the receipt: its bubble draws it at once.
    /// Before: it was kept only once the receipt came.
    @Test func aSentPictureIsKeptForTheTranscriptAtTheClick() async throws {
        let (m, s) = make(draft: "see the sketch")
        m.addFile(name: "sketch.png", mime: "image/png", data: bytes(20))
        try #require(s.uploads["sketch.png"]).ready("att-sketch")
        await settle { m.attachments.chips.first?.state == "ready" }
        let t = m.sendOrStop()
        #expect(SentAttachments.shared.image(machineId: "machine-a", path: "/tmp/sketch.png") != nil, "kept at the click")
        await t?.value
    }

    @Test func aSendDuringAnUploadWaitsForItThenGoes() async throws {
        let (m, s) = make(draft: "when it is up")
        m.addFile(name: "a.png", mime: "image/png", data: bytes(20))
        #expect(m.sendOrStop() == nil)
        var b = box(m)
        #expect(b.attach.queued)
        #expect(b.control.look == .uploading(0) && b.control.enabled)
        #expect(s.calls.isEmpty, "nothing sent while it uploads")
        // Send anyway never waits.
        #expect(m.send(force: true) == nil)
        try #require(s.uploads["a.png"]).ready("att-a")
        await settle { !s.calls.isEmpty }
        #expect(s.calls == ["send:when it is up:false"])
        #expect(s.sentAttachments == [["att-a"]])
        b = box(m)
        #expect(!b.attach.queued)
    }

    @Test func aWaitingSendCancelledSendsNothing() async throws {
        let (m, s) = make(draft: "later")
        m.addFile(name: "a.png", mime: "image/png", data: bytes(20))
        m.sendOrStop()
        #expect(box(m).attach.queued)
        m.cancelQueued()
        #expect(!box(m).attach.queued)
        try #require(s.uploads["a.png"]).ready("att-a")
        await settle { m.attachments.chips.first?.state == "ready" }
        #expect(s.calls.isEmpty)
        #expect(box(m).text == "later" && m.attachments.chips.count == 1, "the draft and its file stay")
    }

    @Test func aWaitEndsWhenAChipItWaitsForGoesOrFails() async throws {
        let (m, s) = make(draft: "two")
        m.addFile(name: "a.png", mime: "image/png", data: bytes(20))
        m.addFile(name: "b.png", mime: "image/png", data: bytes(20))
        m.sendOrStop()
        #expect(box(m).attach.queued)
        m.file("remove", m.attachments.chips[1].id)
        #expect(!box(m).attach.queued, "removed: the send no longer waits")
        #expect(s.uploads["b.png"]?.cancelled == true, "its upload cancelled")

        m.sendOrStop()
        #expect(box(m).attach.queued)
        try #require(s.uploads["a.png"]).fail("store_full")
        await settle { !box(m).attach.queued }
        #expect(!box(m).attach.queued)
        #expect(s.calls.isEmpty, "a failed upload is not sent")
    }

    @Test func withAFileTheButtonIsSendNotStop() async throws {
        let (m, s) = make(header: header(available: ["prompt.submit", "agent.interrupt"], working: true))
        #expect(box(m).control.look == .stop)
        m.addFile(name: "a.png", mime: "image/png", data: bytes(20))
        try #require(s.uploads["a.png"]).ready("att-a")
        await settle { m.attachments.chips.first?.state == "ready" }
        #expect(box(m).control == ComposerBox.Control(look: .send, enabled: true, label: "Send"))
        await m.sendOrStop()?.value
        #expect(s.calls == ["send::false"])
    }

    @Test func aSendRefusedForAnAttachmentSaysSoOnItsChip() async throws {
        let (m, s) = make(draft: "with file")
        m.addFile(name: "a.png", mime: "image/png", data: bytes(20))
        try #require(s.uploads["a.png"]).ready("att-a")
        await settle { m.attachments.chips.first?.state == "ready" }
        s.sendReceipt = SendReceipt(receipt: "refused", reason: "attachment_expired")
        let t = m.sendOrStop()
        #expect(m.attachments.chips.isEmpty, "gone with the message at the click")
        await t?.value
        // Given back into the empty box: the chip again, failed with the reason.
        #expect(m.attachments.chips.map(\.state) == ["failed"])
        #expect(m.attachments.chips.first?.error == "This upload expired. Attach the file again.")
        let b = box(m)
        #expect(b.text == "with file" && b.fieldEditable)
        #expect(!b.control.enabled)
    }

    @Test func aDroppedFileIsAttachedOrTheConversationSaysItTakesNone() {
        var notices: [String] = []
        let (none, _) = make(policy: nil)
        none.onNotice = { notices.append($0) }
        none.dropFile("shot", type: .png, data: bytes(10))
        #expect(notices == ["This agent takes no attachments"])
        #expect(none.attachments.chips.isEmpty)

        let (m, s) = make()
        m.dropFile(nil, type: .png, data: bytes(10))
        m.dropFile("notes.txt", type: .plainText, data: bytes(10))
        #expect(m.attachments.chips.map(\.name) == ["Dropped.png", "notes.txt"])
        #expect(m.attachments.chips.first?.mime == "image/png")
        #expect(s.uploads.keys.sorted() == ["Dropped.png", "notes.txt"])
    }

    @Test func anotherConversationShowsItsOwnFilesAndEndsAWaitingSend() async throws {
        let a = "machine-a/conv-\(UUID().uuidString)", b = "machine-a/conv-\(UUID().uuidString)"
        let (m, _) = make(draft: "x", key: a)
        m.addFile(name: "a.png", mime: "image/png", data: bytes(20))
        m.sendOrStop()
        #expect(box(m).attach.queued)
        m.reset(draft: "")
        m.attachScope(machineId: "machine-a", draftKey: b)
        #expect(m.attachments.chips.isEmpty)
        #expect(!box(m).attach.queued)
        m.reset(draft: "x")
        m.attachScope(machineId: "machine-a", draftKey: a)
        #expect(m.attachments.chips.map(\.name) == ["a.png"], "its file stays with its draft")
        #expect(!box(m).attach.queued, "a send does not wait again until pressed again")
    }

    @Test func aMessageTakenBackBringsItsAttachments() async throws {
        let (m, s) = make(draft: "first")
        m.addFile(name: "a.png", mime: "image/png", data: bytes(20))
        try #require(s.uploads["a.png"]).ready("att-back")
        await settle { m.attachments.chips.first?.state == "ready" }
        await m.sendOrStop()?.value
        #expect(m.attachments.chips.isEmpty)
        let focus = box(m).focusRev
        m.takeBack(["first"], attachments: ["att-back"])
        #expect(box(m).text == "first")
        #expect(m.attachments.chips.map(\.state) == ["ready"])
        #expect(m.attachments.chips.first?.info?.id == "att-back")
        #expect(box(m).focusRev == focus + 1)
    }

    // MARK: - The `/` list

    private var commands: ZeroKitCommandCatalog {
        ZeroKitCommandCatalog(commands: [
            .init(text: "/compact", description: "Compact the conversation", origin: "builtin"),
            .init(text: "/context", description: "Show the context window", origin: "builtin"),
            .init(text: "/model", description: "Choose the model", argumentHint: "[name]", origin: "builtin", behavior: "picker"),
            .init(text: "/new", description: "Start a new session", origin: "builtin", behavior: "session_change"),
            .init(text: "/review", description: "Review the changes", argumentHint: "[branch]", origin: "project"),
            .init(text: "/doctor", description: "Check the installation", origin: "builtin", behavior: "terminal_answer"),
            .init(text: "$tidy", description: "Sort the imports", origin: "skill"),
        ])
    }

    /// A row's name as drawn: before the match, the match, after it.
    private func parts(_ r: ComposerBox.Commands.Row?) -> [String] {
        guard let p = r?.parts else { return [] }
        return [p.lead, p.match, p.rest]
    }

    @Test func theListOpensForACommandWordAndFiltersAsItGrows() throws {
        let (m, _) = make()
        m.setCatalog(commands)
        #expect(box(m).commands == nil)
        m.input("/")
        var c = try #require(box(m).commands)
        #expect(c.state == "rows")
        #expect(c.rows.map(\.text) == ["/compact", "/context", "/model", "/new", "/review", "/doctor", "$tidy"])
        #expect(c.rows.map(\.tag) == [nil, nil, "terminal", "new session", nil, "terminal", nil])
        #expect(c.rows.map(\.skill) == [false, false, false, false, false, false, true])
        #expect(c.rows[4].detail == "[branch] · Review the changes")
        m.input("/co")
        c = try #require(box(m).commands)
        #expect(c.rows.map(\.text) == ["/compact", "/context"])
        #expect(parts(c.rows[1]) == ["/", "co", "ntext"])
        m.input("/ont")
        #expect(box(m).commands?.rows.map(\.text) == ["/context"])
        #expect(parts(box(m).commands?.rows.first) == ["/c", "ont", "ext"], "a match inside the name")
        m.input("/conv")
        #expect(box(m).commands?.rows.map(\.text) == ["/compact"], "three letters or more: its description")
        m.input("$ti")
        #expect(box(m).commands?.rows.map(\.text) == ["$tidy"])
        m.input("/zzz")
        c = try #require(box(m).commands)
        #expect(c.state == "empty" && c.rows.isEmpty)
        #expect(c.text == "No commands match \"/zzz\". It's sent as typed.")
        m.input("/co x")
        #expect(box(m).commands == nil, "a word after it: no list")
        m.input("hi /co")
        #expect(box(m).commands == nil, "only a whole draft that is a command word")
    }

    @Test func theListSaysWhenTheCommandsAreNotInOrNoneAreListed() {
        let (m, _) = make()
        m.input("/c")
        #expect(box(m).commands == ComposerBox.Commands(state: "loading", text: "Loading commands from Agent…", rows: []))
        m.setCatalog(ZeroKitCommandCatalog.parse(nil))
        #expect(box(m).commands == ComposerBox.Commands(state: "unlisted",
                                                        text: "Agent's commands aren't listed here. Type it and press ↩; it's sent as typed.",
                                                        rows: []))
        m.update(header: header(), outbox: [], composer: ComposerState(mode: "readonly", reason: "View only on this device"))
        #expect(box(m).commands == nil, "not while the box does not send")
    }

    @Test func aRowChosenIsTheDraftAndTheFieldKeepsTheKeyboard() {
        let (m, _) = make()
        m.setCatalog(commands)
        var drafts: [String] = []
        m.onDraft = { drafts.append($0) }
        m.input("/co")
        let before = box(m)
        m.command("/compact")
        var b = box(m)
        #expect(b.text == "/compact")
        #expect(b.textRev > before.textRev, "the box takes the text")
        #expect(b.focusRev == before.focusRev + 1, "the field keeps the keyboard")
        #expect(b.commands == nil, "complete: closed for it")
        #expect(drafts.last == "/compact")
        m.input("/re")
        m.command("/review")
        b = box(m)
        #expect(b.text == "/review ", "one that takes arguments: a space after it")
        #expect(b.commands == nil)
        m.command("/nothing")
        #expect(box(m).text == "/review ", "a command not listed changes nothing")
    }

    @Test func dismissedTheListStaysClosedForThatDraft() {
        let (m, _) = make()
        m.setCatalog(commands)
        m.input("/c")
        #expect(box(m).commands != nil)
        m.dismissCommands()
        #expect(box(m).commands == nil)
        m.input("/co")
        #expect(box(m).commands != nil, "the draft changed: open again")
        m.input("/c")
        #expect(box(m).commands == nil, "closed for that draft")
        m.input("")
        #expect(box(m).commands == nil, "the sigil deleted")
        m.input("/")
        #expect(box(m).commands != nil)
    }

    @Test func aCommandTheChatCannotFollowIsWarnedAbove() async {
        let (m, _) = make()
        m.setCatalog(commands)
        var opened = 0
        m.onOpenTerminal = { opened += 1 }
        m.input("/model")
        #expect(box(m).commands != nil && box(m).warning == nil, "not while the list is open")
        m.command("/model")
        var w = box(m).warning
        #expect(w?.text == "/model opens a picker in Agent's terminal")
        #expect(w?.terminal == true)
        #expect(w?.acts.map(\.act) == ["open-terminal"])
        m.act("open-terminal")
        #expect(opened == 1)
        m.input("/model sonnet")
        #expect(box(m).warning == nil, "/model with a value is no picker")
        m.input("/new focus")
        w = box(m).warning
        #expect(w?.text == "/new moves Agent to another session. This chat stays on the session Agent started with until Agent is restarted.")
        #expect(w?.terminal == false && w?.acts.isEmpty == true)
        m.input("/doctor now")
        #expect(box(m).warning?.text == "Agent answers /doctor in its terminal")
        m.canOpenTerminal = false
        m.input("/doctor again")
        #expect(box(m).warning?.acts.isEmpty == true, "this device can't open the terminal")
        m.update(header: header(), outbox: [], composer: ComposerState(mode: "send", canSend: false, sendReason: "offline"))
        #expect(box(m).warning == nil, "only while a prompt can be typed")
    }

    // MARK: - The box's actions

    @Test func theBoxsFilesAndListActionsReachTheModelAndThePageTakesNone() async throws {
        let (m, s) = make()
        m.setCatalog(commands)
        var picked: [String] = []
        m.onPick = { picked.append($0) }
        let link = ChatComposerLink()
        let backend = ZeroKitComposerBackend(model: m, pane: { ("machine-a", "p1") }, hidden: { false })
        link.backend = backend
        m.onFiles = { [weak link] in link?.setFiles($0) }
        link.attach("photos")
        #expect(picked == ["photos"])
        backend.dropFile("drop", type: .png, data: bytes(10))
        #expect(link.files.map(\.name) == ["drop.png"])
        link.input("go")
        link.send()
        #expect(m.queued != nil)
        link.cancelQueued()
        #expect(m.queued == nil)
        link.removeFile(link.files[0].id)
        #expect(link.files.isEmpty)
        #expect(s.uploads["drop.png"]?.cancelled == true)
        link.input("/co")
        link.command("/context")
        #expect(m.draft == "/context")
        link.input("/c")
        link.dismissCommands()
        #expect(box(m).commands == nil)

        var calls: [String] = []
        let web = ChatComposerLink()
        web.backend = ChatWebComposerBackend(run: { calls.append($0) })
        web.command("/compact")
        web.dismissCommands()
        #expect(calls.isEmpty, "the page draws and takes its own list")
    }
}
