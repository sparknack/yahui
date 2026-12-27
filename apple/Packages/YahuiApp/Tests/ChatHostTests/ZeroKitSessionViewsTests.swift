#if os(macOS)
import AppKit
import AppState
import CoreGraphics
import DesignSystem
import Foundation
import Testing
@testable import ChatHost
import ZeroKitCore
import ZeroKitMac

/// A conversation with a constructed header (its live state and capabilities) and items; records what it is asked.
private final class SessionConversation: ConversationHandle, @unchecked Sendable {
    private let lock = NSLock()
    private var headerValue: ConversationHeaderValue
    private let itemsById: [String: String]
    private let order: [String]
    private var outboxValue: [OutboxEntryValue] = []
    private var sentTexts: [String] = []
    private var forcedTexts: [String] = []
    private var steers = 0

    init(header: ConversationHeaderValue, items: [(String, String)]) {
        headerValue = header
        order = items.map(\.0)
        itemsById = Dictionary(uniqueKeysWithValues: items)
    }

    private func locked<T>(_ body: () -> T) -> T { lock.lock(); defer { lock.unlock() }; return body() }
    var sent: [String] { locked { sentTexts } }
    /// Those of `sent` sent with `force`.
    var forced: [String] { locked { forcedTexts } }
    var steered: Int { locked { steers } }
    func setLive(_ live: String?) { locked { headerValue.liveJSON = live; headerValue.revision = UUID().uuidString } }
    func setCapabilities(_ c: String) { locked { headerValue.capabilitiesJSON = c; headerValue.revision = UUID().uuidString } }
    func setOutbox(_ o: [OutboxEntryValue]) { locked { outboxValue = o } }

    func next() async -> ConversationSignal? { nil }
    func header() -> ConversationHeaderValue? { locked { headerValue } }
    func itemStamps() -> [String: ItemStampValue] {
        Dictionary(uniqueKeysWithValues: order.map { ($0, ItemStampValue(revision: "2", head: false)) })
    }
    func items(ids: [String]) -> [String] { ids.compactMap { itemsById[$0] } }
    func loadEarlier(limit: UInt32?) async throws -> Int { 0 }
    func loadItems(ids: [String], runs: [String], head: Bool, since: String?) async throws -> Int { 0 }
    func readContent(id: String, version: String, size: UInt64, offset: UInt64, maxBytes: UInt64) async throws -> ContentChunkValue {
        ContentChunkValue(data: Data(), nextOffset: 0, eof: true, size: 0)
    }
    func outbox() -> [OutboxEntryValue] { locked { outboxValue } }
    /// Runs while a send is on its way (after the client tracked it, before its receipt).
    var whileSending: (@MainActor (String) async -> Void)?
    func sendPrompt(_ text: String) async throws -> SentValue {
        locked { sentTexts.append(text) }
        if let whileSending { await whileSending(text) }
        return SentValue(commandId: "c\(locked { sentTexts.count })", receipt: "delivered")
    }
    func sendPrompt(_ text: String, attachments: [String], force: Bool) async throws -> SentValue {
        if force { locked { forcedTexts.append(text) } }
        return try await sendPrompt(text)
    }
    func stop() async throws -> SentValue { SentValue(commandId: "s1", receipt: "delivered") }
    func steer() async throws -> SentValue { locked { steers += 1 }; return SentValue(commandId: "st1", receipt: "delivered") }
    func answer(requestId: String, optionId: String, text: String?, answers: [QuestionAnswerValue]) async throws -> SentValue {
        SentValue(commandId: "a1", receipt: "delivered")
    }
    func check(commandId: String) async throws {}
    func resolve(commandId: String) async throws {}
    func dismiss(commandId: String) {}
    func close() {}
}

/// Machine m1 as its catalog shows it (pane p1 on terminal x1, with or without a launch), answering the launch
/// commands with `answer`; records what is submitted.
private final class LaunchClient: ClientAPI, @unchecked Sendable {
    private let lock = NSLock()
    private var snapshot: CatalogSnapshot
    private var submitted: [(kind: String, input: String)] = []
    private let answer: @Sendable (String) -> SubmitOutcome

    init(launch: Bool = true, answer: @escaping @Sendable (String) -> SubmitOutcome = { _ in SubmitOutcome(commandId: "c-l", status: .accepted) }) {
        self.answer = answer
        var t = TerminalInfo(id: "x1", runtimeId: "r1", label: "example", paneIds: ["p1"])
        if launch { t.launch = TerminalLaunchInfo(id: "l1", agent: "example", name: "Example", state: .starting, isFinal: false, json: #"{"id":"l1"}"#) }
        snapshot = CatalogSnapshot(
            machineId: "m1", runtimes: [RuntimeInfo(id: "r1", backend: "herdr", live: true, capabilities: ["agent.launch", "launch.answer", "launch.send"])],
            workspaces: [WorkspaceInfo(id: "w1", runtimeId: "r1", label: "one", order: 0, tabIds: ["t1"], activeTabId: "t1")],
            tabs: [TabInfo(id: "t1", workspaceId: "w1", runtimeId: "r1", label: "1", order: 0, paneIds: ["p1"], layout: .pane("p1"))],
            panes: [PaneInfo(id: "p1", runtimeId: "r1", workspaceId: "w1", tabId: "t1", content: .terminal("x1"))],
            terminals: [t])
    }

    var submits: [(kind: String, input: String)] { lock.withLock { submitted } }

    func edit(_ change: (inout CatalogSnapshot) -> Void) {
        lock.withLock {
            change(&snapshot)
            snapshot.revision = String((Int(snapshot.revision) ?? 0) + 1)
        }
    }

    func signals() -> AsyncStream<ClientSignal> { AsyncStream { _ in } }
    func hubs() -> [HubInfo] { [HubInfo(index: 0, gatewayId: "g", connected: true)] }
    func machines() -> [MachineInfo] { [MachineInfo(id: "m1", label: "Machine A", reachable: true, link: "online")] }
    func discoverySettled() -> Bool { true }
    func catalog(machineId: String) -> CatalogSnapshot? { machineId == "m1" ? lock.withLock { snapshot } : nil }
    func watchCatalog(machineId: String) {}
    func unwatchCatalog(machineId: String) {}
    func sidebar(preferences: SidebarPreferences) -> SidebarTree { SidebarTree(machines: []) }
    func submit(machineId: String, kind: String, inputJSON: String, runtimeId: String?, timeoutMs: UInt32) async throws -> SubmitOutcome {
        lock.withLock { submitted.append((kind, inputJSON)) }
        return answer(kind)
    }
    func worktrees(machineId: String, runtimeId: String, workspaceId: String) async throws -> [WorktreeEntry] { [] }
    func command(machineId: String, commandId: String) async throws -> CommandRecordInfo {
        CommandRecordInfo(id: commandId, kind: "", state: .accepted)
    }
    func openView(machineId: String, tabId: String, cols: UInt16, rows: UInt16, theme: TerminalThemeValue, terminals: [String: TerminalCells]) async throws -> any TerminalViewHandle {
        throw ViewInputError.closed(code: "unreachable")
    }
    func openTerminalView(machineId: String, terminalId: String, cols: UInt16, rows: UInt16, theme: TerminalThemeValue) async throws -> any TerminalViewHandle {
        throw ViewInputError.closed(code: "unreachable")
    }
    func shutdown() {}
}

/// The session's state around the transcript in the ZeroKit chat: the launch drawn in place of the conversation (its
/// ask, the sign-in and needs-terminal cards, the messages held until the agent takes them), the banner above the
/// transcript and the messages queued at the agent, each laid out without overlap as it comes and goes.
@Suite("ZeroKit session views", .serialized)
@MainActor
struct ZeroKitSessionViewsTests {
    static let starting = #"{"id":"l1","agent":"example","name":"Example","state":"starting"}"#
    static let ready = #"{"id":"l1","agent":"example","name":"Example","state":"ready"}"#
    static let asking = #"{"id":"l1","agent":"example","name":"Example","state":"asking","ask":{"id":"ask1","kind":"question","title":"Trust the files in this folder?","options":[{"id":"yes","label":"Yes, continue","kind":"allow_once"},{"id":"no","label":"No, exit","kind":"deny"}]}}"#
    static let signedOut = #"{"id":"l1","agent":"example","name":"Example","state":"needs_terminal","reason":"signed_out","detail":"Run the login command in the terminal"}"#
    static let needsTerminal = #"{"id":"l1","agent":"example","name":"Example","state":"needs_terminal","reason":"command_not_found","detail":"example: command not found","diagnosis":{"screen_shape":"$ example\nexample: command not found\n$ _"}}"#
    /// Needs the terminal on Yahui's own reading of the screen: a message may be sent anyway.
    static let overridable = #"{"id":"l1","agent":"example","name":"Example","state":"needs_terminal","reason":"screen_unknown","overridable":true,"detail":"An unfamiliar prompt","diagnosis":{"screen_shape":"rule(─,full)\nprompt(›,bold)"}}"#
    /// Sending is off while the agent is signed out; the capabilities let a message be sent anyway.
    static let signedOutCapabilities = #"{"available":[],"unavailable":{"prompt.submit":"signed_out"},"overridable":["prompt.submit"]}"#
    static let signedOutLive = #"{"activity":{"state":"idle"},"auth":{"state":"signed_out","detail":"Session expired"}}"#

    static let capabilities = #"{"available":["prompt.submit","agent.steer","agent.edit_queued"]}"#
    /// A five-hour limit that resets in about two hours.
    static var limitLive: String {
        let at = ISO8601DateFormatter().string(from: Date().addingTimeInterval(2 * 3600 + 754))
        return #"{"activity":{"state":"idle"},"limit":{"window":"five_hour","resets_at":"\#(at)"}}"#
    }
    static let queueLive = #"{"activity":{"state":"working"},"queue":[{"id":"q1","text":{"text":"Also run the linter"},"delivery":"queued"},{"id":"q2","text":{"text":"Then update the notes"},"delivery":"queued"}]}"#

    @MainActor
    final class Fixture {
        let model = AppModel(storage: MemoryStorage())
        let controller: ZeroKitChatController
        let canvas: ZeroKitCanvasView
        fileprivate let conversation: SessionConversation
        let session: ChatSession
        let viewport: CGSize
        let light: Bool
        private var now = 10.0

        init(light: Bool = true, width: CGFloat = 760, height: CGFloat = 620, live: String? = #"{"activity":{"state":"idle"}}"#,
             capabilities: String = ZeroKitSessionViewsTests.capabilities, launch: String? = nil, attached: Bool = true, rows: Int = 6) throws {
            self.light = light
            viewport = CGSize(width: width, height: height)
            var items: [(String, String)] = []
            for i in 0..<rows {
                let kind = i % 2 == 0 ? "user_message" : "assistant_message"
                let text = i % 2 == 0 ? "Question number \(i / 2 + 1) about the build" : "Answer \(i / 2 + 1): the build passes and the notes are up to date."
                items.append(("i\(i)", #"{"id":"i\#(i)","position":"\#(100 + i)","revision":"2","turn_id":"t\#(i / 2)","kind":"\#(kind)","blocks":[{"type":"text","body":{"text":"\#(text)"}}]}"#))
            }
            let header = ConversationHeaderValue(conversationId: "c1", agentKind: "example", agentName: "Example", generation: "g1", revision: "2",
                                                 title: "Session", infoJSON: #"{"title":"Session","cwd":"/Users/example/project"}"#,
                                                 liveJSON: live, capabilitiesJSON: capabilities)
            conversation = SessionConversation(header: header, items: items)
            session = ChatSession(machineId: "m1", conversationId: "c1", handle: conversation)
            controller = ZeroKitChatController(machineId: "m1", paneId: "p1", model: model)
            controller.theme = Theme.system(for: light ? .light : .dark)
            canvas = try ZeroKitCanvasView(frame: NSRect(origin: .zero, size: viewport))
            canvas.isLightMode = light
            canvas.controller = controller
            controller.canvasView = canvas
            session.refresh()
            controller.attach(session: attached ? session : nil, launchJSON: launch)
            canvas.layoutSubtreeIfNeeded()
            _ = try settle()
        }

        /// Draws until every motion has ended, at the top; the hit regions of the last frame. `shot`: also writes the
        /// frame when `YAHUI_SESSION_SHOTS_DIR` is set.
        @discardableResult
        func settle(shot: String? = nil, top: Bool = true) throws -> [HitRegion] {
            _ = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
            for _ in 0..<90 {
                _ = controller.step(dt: 1.0 / 60.0, viewportPt: viewport, now: now)
                now += 1.0 / 60.0
            }
            if top {
                controller.isAutoFollow = false
                controller.scroll.snapTo(0)
            }
            let snap = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
            if let shot { saveShot(snap.image, name: shot) }
            return snap.scene.hitRegions
        }

        func click(_ id: String) { controller.handleAction(id: id, pointPt: .zero, modifiers: [], clickCount: 1) }

        /// The machine's catalog and its launch commands from `client`.
        fileprivate func connect(_ client: LaunchClient) async {
            model.attach(client)
            await wait("the catalog") { model.catalog.catalog("m1") != nil }
        }

        /// The conversation's send gate has come, and the composer model has taken it (once per turn of the main queue).
        func composerSettled() async {
            await wait("the composer's state") {
                controller.timeline.composer.sendReason != nil && controller.composer.composer == controller.timeline.composer
            }
        }

        /// Pushes a new live state the way the source does.
        func setLive(_ live: String?) {
            conversation.setLive(live)
            session.refresh()
        }

        func wait(_ what: String, _ cond: () -> Bool) async {
            for _ in 0..<300 {
                if cond() { return }
                try? await Task.sleep(for: .milliseconds(10))
            }
            Issue.record("timed out: \(what)")
        }

        /// The top of the first transcript line drawn.
        var firstLineTop: CGFloat? { controller.textSelection.lines.map(\.rectPt.minY).min() }

        private func saveShot(_ image: CGImage, name: String) {
            guard let dir = ProcessInfo.processInfo.environment["YAHUI_SESSION_SHOTS_DIR"], !dir.isEmpty,
                  let ctx = CGContext(data: nil, width: image.width, height: image.height, bitsPerComponent: 8, bytesPerRow: 0,
                                      space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue) else { return }
            let light = controller.theme.appearance == .light
            ctx.setFillColor(light ? CGColor(red: 1, green: 1, blue: 1, alpha: 1) : CGColor(red: 0.11, green: 0.11, blue: 0.12, alpha: 1))
            ctx.fill(CGRect(x: 0, y: 0, width: image.width, height: image.height))
            ctx.draw(image, in: CGRect(x: 0, y: 0, width: image.width, height: image.height))
            guard let flat = ctx.makeImage(), let png = ZeroKitRichBlockRasterizer.encodePNG(flat) else { return }
            try? FileManager.default.createDirectory(atPath: dir, withIntermediateDirectories: true)
            try? png.write(to: URL(fileURLWithPath: dir).appendingPathComponent("\(name).png"))
        }
    }

    static func ids(_ hits: [HitRegion]) -> Set<String> { Set(hits.map(\.id)) }

    // MARK: - Launch views

    /// Each launch state draws its view in place of the conversation, with the one action its card offers.
    @Test(arguments: [(starting, "starting"), (ready, "ready"), (asking, "ask"), (signedOut, "signin"), (needsTerminal, "terminal")])
    func launchDrawsItsViewInPlaceOfTheConversation(json: String, name: String) throws {
        for light in [true, false] {
            for narrow in [false, true] {
                let f = try Fixture(light: light, width: narrow ? 390 : 760, launch: json, attached: false)
                let hits = try f.settle(shot: "launch-\(name)-\(light ? "light" : "dark")\(narrow ? "-narrow" : "")")
                let ids = Self.ids(hits)
                switch name {
                case "ask":
                    #expect(ids.contains("launch-opt:ask1:yes") && ids.contains("launch-opt:ask1:no"))
                    #expect(f.controller.sessionActions["launch-opt:ask1:yes"] == .launchAnswer(requestId: "ask1", optionId: "yes", inTerminal: false))
                case "signin":
                    #expect(ids.contains("auth-terminal"))
                    #expect(f.controller.sessionActions["auth-terminal"] == .openTerminal)
                    let card = f.controller.signInCard(name: "Example", auth: ZeroKitAuth(state: "signed_out", detail: nil))
                    #expect(card.title == "Example needs you to sign in" && card.kicker == "Example is signed out")
                case "terminal":
                    #expect(ids.contains("launch-terminal") && ids.contains("launch-details"))
                    #expect(f.controller.sessionActions["launch-terminal"] == .openTerminal)
                default:
                    #expect(!ids.contains { $0.hasPrefix("launch-") || $0.hasPrefix("auth-") })
                }
                // Every control sits inside the pane.
                for h in hits where h.id.hasPrefix("launch-") || h.id.hasPrefix("auth-") {
                    #expect(h.rectPt.minX >= 0 && h.rectPt.maxX <= f.viewport.width, "\(h.id) at \(h.rectPt)")
                }
            }
        }
    }

    /// A card's buttons go on to the next line where one line is too narrow for them; none leaves the card.
    @Test func cardButtonsWrapInsideTheCard() throws {
        let f = try Fixture(width: 390, launch: Self.overridable, attached: false)
        f.click("launch-details")
        _ = try f.settle()
        let card = f.controller.needsTerminalCard(try #require(ZeroKitLaunch.parse(Self.overridable)))
        #expect(card.buttons.count >= 2)
        let places = f.controller.cardButtonPlaces(card, width: 200, zoom: 1)
        #expect(places.allSatisfy { $0.x + $0.width <= 200 - 32 }, "\(places)")
        #expect(Set(places.map(\.row)).count == card.buttons.count, "one a line at this width")
        #expect(f.controller.noticeCardHeight(card, width: 200, zoom: 1) > f.controller.noticeCardHeight(card, width: 700, zoom: 1))
    }

    /// A launch's ask is answered on its card: its options are the card's buttons, the affirmative one filled.
    @Test func launchAskIsACardOfItsOptions() throws {
        let f = try Fixture(width: 390, launch: Self.asking, attached: false)
        let l = try #require(ZeroKitLaunch.parse(Self.asking))
        let card = f.controller.launchAskCard(l, try #require(l.ask))
        #expect(card.buttons.map(\.id) == ["launch-opt:ask1:yes", "launch-opt:ask1:no"])
        #expect(card.primary == 0)
        #expect(card.title == "Trust the files in this folder?" && card.kicker == "Example")
        #expect(card.mark == .ask)
    }

    /// The needs-terminal card says what is wrong in one sentence and opens the screen's diagnosis behind Details.
    @Test func needsTerminalCardOpensItsDiagnosis() throws {
        let l = try #require(ZeroKitLaunch.parse(Self.needsTerminal))
        #expect(l.view == .terminal)
        #expect(l.terminalText == ZeroKitCommandCatalog.reasonDescription("command_not_found", agentName: "Example").text)
        let f = try Fixture(launch: Self.needsTerminal, attached: false)
        let closed = try f.settle()
        let closedBottom = try #require(closed.first { $0.id == "launch-terminal" }).rectPt.maxY
        #expect(f.controller.needsTerminalCard(l).diagnosis == nil)
        f.click("launch-details")
        let open = try f.settle(shot: "launch-terminal-details-light")
        #expect(f.controller.needsTerminalCard(l).diagnosis?.first == "$ example")
        // The card grew around the open diagnosis: its buttons moved down, still inside the pane.
        let openRect = try #require(open.first { $0.id == "launch-terminal" }).rectPt
        #expect(openRect.maxY > closedBottom && openRect.maxY <= f.viewport.height)
        // A version names it: Yahui doesn't support it yet.
        let v = try #require(ZeroKitLaunch.parse(#"{"id":"l1","agent":"example","name":"Example","state":"needs_terminal","reason":"screen_unrecognized","diagnosis":{"screen_shape":"x","agent_version":"0.174.0"}}"#))
        #expect(v.terminalText == "Yahui doesn't support Example 0.174 yet")
    }

    /// A message sent while the agent starts waits in Yahui (its row says so, with Edit and Dismiss); a launch that
    /// ends without a conversation gives it back to the composer, and its rows go.
    @Test func heldMessageWaitsForTheLaunchAndComesBackWhenItEnds() async throws {
        let f = try Fixture(launch: Self.starting, attached: false)
        // The touch box sends through the composer model: the launch holds it.
        f.controller.composer.input("Fix the failing test")
        #expect(f.controller.composer.sendState().disabled == false)
        f.controller.composer.send(force: false)
        #expect(f.controller.composer.draft.isEmpty)
        #expect(f.controller.hold("Then run the build", until: .launch))
        #expect(f.controller.heldMessages.map(\.text) == ["Fix the failing test", "Then run the build"])
        for light in [true, false] {
            f.controller.theme = Theme.system(for: light ? .light : .dark)
            f.canvas.isLightMode = light
            let ids = Self.ids(try f.settle(shot: "launch-held-\(light ? "light" : "dark")"))
            #expect(ids.isSuperset(of: ["held-edit:h1", "held-dismiss:h1", "held-edit:h2", "held-dismiss:h2"]))
        }
        f.click("held-dismiss:h2")
        #expect(f.controller.heldMessages.map(\.id) == ["h1"])
        // Ended without a conversation: the waiting message is a draft again.
        f.controller.attach(session: nil, launchJSON: nil)
        await f.wait("the draft back") { f.controller.composer.draft.contains("Fix the failing test") }
        #expect(f.controller.heldMessages.isEmpty)
        #expect(!Self.ids(try f.settle()).contains { $0.hasPrefix("held-") })
    }

    /// A launch that needs the terminal does not hold: what waited goes back into the composer.
    @Test func launchThatNeedsTheTerminalGivesTheWaitingMessagesBack() async throws {
        let f = try Fixture(launch: Self.starting, attached: false)
        #expect(f.controller.hold("Fix it", until: .launch))
        f.controller.attach(session: nil, launchJSON: Self.needsTerminal)
        #expect(f.controller.heldMessages.isEmpty)
        await f.wait("the draft back") { f.controller.composer.draft == "Fix it" }
        #expect(!f.controller.hold("Another", until: .launch))
    }

    /// Handed over (the conversation bound as the launch goes), the held messages go with prompt.submit, one at a
    /// time; the launch's view gives way to the transcript.
    @Test func heldMessagesGoToTheConversationTheLaunchHandsOverTo() async throws {
        let f = try Fixture(launch: Self.starting, attached: false)
        #expect(f.controller.hold("First message", until: .launch))
        #expect(f.controller.hold("Second message", until: .launch))
        f.controller.attach(session: f.session, launchJSON: nil)
        await f.wait("both sent") { f.conversation.sent == ["First message", "Second message"] }
        await f.wait("rows gone") { f.controller.heldMessages.isEmpty }
        let hits = try f.settle()
        #expect(!Self.ids(hits).contains { $0.hasPrefix("held-") || $0.hasPrefix("launch-") })
        #expect(f.controller.launch == nil && f.firstLineTop != nil)
    }

    // MARK: - A ready launch's settings

    static let readyWithSettings = #"{"id":"l1","agent":"example","name":"Example","state":"ready","settings":[{"category":"effort","value":"low"},{"category":"model","value":"provider/example-model"}]}"#

    /// The chips under the message box: the touch box's (`chipStates`) and the Mac row's entries.
    static func chips(_ f: Fixture) -> (touch: [[String]], mac: [ZeroKitChipEntry]) {
        let c = f.controller.composer
        let touch = c.chipStates().map { [$0["cat"] as? String ?? "", $0["label"] as? String ?? "", $0["action"] as? String ?? ""] }
        let mac = ZeroKitChipEntry.settings(header: c.header, launch: c.chipLaunch, catalog: c.catalog) { cat in
            ZeroKitBoxChips.opens(c.chipAction(cat))
        }
        return (touch, mac)
    }

    /// The touch box's "+" (`attach.can`, `attach.waits`).
    static func attach(_ c: ZeroKitComposerModel) -> [String: Bool] {
        let a = c.boxState()["attach"] as? [String: Bool] ?? [:]
        return ["can": a["can"] ?? false, "waits": a["waits"] ?? false]
    }

    /// Before any conversation, a ready launch's settings are the chips under the message box, model then effort, and
    /// open nothing: on the Mac the model shortens and the effort is a read-only label.
    @Test func aReadyLaunchShowsItsSettingsAsReadOnlyChips() throws {
        let f = try Fixture(launch: Self.readyWithSettings, attached: false)
        let (touch, mac) = Self.chips(f)
        #expect(touch == [["model", "provider/example-model", "none"], ["effort", "low", "none"]])
        #expect(mac == [ZeroKitChipEntry(id: "model", text: "provider/example-model", kind: .shortens),
                        ZeroKitChipEntry(id: "effort", text: "low", kind: .label)])
    }

    /// A ready launch whose screen shows no setting has no chips.
    @Test func aReadyLaunchWithoutSettingsHasNoChips() throws {
        let f = try Fixture(launch: Self.ready, attached: false)
        let (touch, mac) = Self.chips(f)
        #expect(touch.isEmpty && mac.isEmpty)
    }

    /// The conversation bound in the launch's place shows its own chips; the model it shows the same keeps its id and
    /// its place, the effort it does not show leaves.
    @Test func theBoundConversationsChipsTakeOverAndTheSameModelKeepsItsId() async throws {
        let f = try Fixture(live: #"{"activity":{"state":"idle"},"settings":[{"category":"model","value":"provider/example-model"}]}"#,
                            launch: Self.readyWithSettings, attached: false)
        #expect(Self.chips(f).mac.map(\.id) == ["model", "effort"])
        f.controller.attach(session: f.session, launchJSON: nil)
        await f.wait("the conversation's settings") { !f.controller.composer.header.settings.isEmpty }
        let (touch, mac) = Self.chips(f)
        #expect(touch == [["model", "provider/example-model", "none"]])
        #expect(mac.map(\.id) == ["model"] && mac.first?.text == "provider/example-model")
    }

    /// A ready launch and no conversation: "+" is drawn off in its place (the touch box's `attach.waits`, the Mac's
    /// `.waiting`), so the chips stand where they stay when the conversation binds; a launch still starting has none,
    /// and a conversation that takes attachments has it live.
    @Test func aReadyLaunchDrawsAttachOffInItsPlace() throws {
        let f = try Fixture(launch: Self.readyWithSettings, attached: false)
        let c = f.controller.composer
        #expect(ZeroKitBoxChips.attach(takesAttachments: false, header: c.header, launch: c.chipLaunch) == .waiting)
        #expect(Self.attach(c) == ["can": false, "waits": true])
        #expect(ZeroKitBoxChips.attach(takesAttachments: true, header: c.header, launch: c.chipLaunch) == .live)
        let s = try Fixture(launch: Self.starting, attached: false)
        let sc = s.controller.composer
        #expect(ZeroKitBoxChips.attach(takesAttachments: false, header: sc.header, launch: sc.chipLaunch) == .none)
        #expect(Self.attach(sc) == ["can": false, "waits": false])
    }

    /// Handed over (the launch gone, the conversation's settings not come yet): the launch's chips and the "+" off in
    /// its place stay; the conversation's own settings then take over, and "+" leaves as it takes no attachments.
    @Test func handedOverTheLaunchsChipsStayUntilTheConversationShowsItsOwn() async throws {
        let f = try Fixture(launch: Self.readyWithSettings, attached: false)
        let before = Self.chips(f)
        #expect(before.mac.map(\.id) == ["model", "effort"])
        f.controller.attach(session: f.session, launchJSON: nil)
        await f.wait("the conversation's header") { !f.controller.composer.header.capabilities.available.isEmpty }
        #expect(f.controller.composer.launch == nil && f.controller.composer.header.settings.isEmpty)
        let held = Self.chips(f)
        #expect(held.touch == before.touch, "touch: \(held.touch)")
        #expect(held.mac == before.mac, "mac: \(held.mac.map(\.id))")
        #expect(Self.attach(f.controller.composer) == ["can": false, "waits": true])
        f.setLive(#"{"activity":{"state":"idle"},"settings":[{"category":"model","value":"provider/other-model"}]}"#)
        await f.wait("its own settings") { !f.controller.composer.header.settings.isEmpty }
        let own = Self.chips(f)
        #expect(own.touch == [["model", "provider/other-model", "none"]])
        #expect(own.mac.map(\.id) == ["model"])
        #expect(Self.attach(f.controller.composer) == ["can": false, "waits": false])
    }

    /// A chip with no value is drawn only while it opens something: the effort a model cannot change and no effort
    /// shown is not drawn; with a menu it is the setting's name; a change on its way keeps it; a value shown stays
    /// drawn though it cannot be changed.
    @Test func aChipWithNoValueIsDrawnOnlyWhenItOpensSomething() async throws {
        let f = try Fixture(live: #"{"activity":{"state":"idle"},"settings":[{"category":"model","value":"provider/fixed-model"}]}"#,
                            capabilities: #"{"available":["prompt.submit","setting.set"]}"#)
        await f.wait("its settings and its capabilities") {
            !f.controller.composer.header.settings.isEmpty && f.controller.composer.header.capabilities.available.contains("setting.set")
        }
        let c = f.controller.composer
        // The conversation's own commands are read once it binds (this one lists none: an empty catalog); the catalogs
        // set below come after that answer, so it cannot land on top of them.
        await f.wait("the conversation's commands") { c.catalog != nil }
        func catalog(efforts: [String]?) -> ZeroKitCommandCatalog {
            ZeroKitCommandCatalog(settings: [
                .init(category: "model", switchKind: "command",
                      options: [.init(value: "provider/fixed-model", label: "provider/fixed-model", efforts: efforts)]),
                .init(category: "effort", switchKind: "command", options: [.init(value: "low", label: "Low"), .init(value: "high", label: "High")]),
            ])
        }
        c.setCatalog(catalog(efforts: []))
        let fixed = Self.chips(f)
        #expect(fixed.touch.map { $0[0] } == ["model"])
        #expect(fixed.mac.map(\.id) == ["model"])
        #expect(ZeroKitChipEntry.settings(header: c.header, launch: nil, catalog: c.catalog, busy: "effort") { _ in false }.map(\.id)
                == ["model", "effort"], "a change on its way")
        c.setCatalog(catalog(efforts: nil))
        let menu = Self.chips(f)
        #expect(menu.touch == [["model", "provider/fixed-model", "menu"], ["effort", "Effort", "menu"]])
        #expect(menu.mac.map(\.id) == ["model", "effort"] && menu.mac.last?.text == "Effort")
        c.setCatalog(catalog(efforts: []))
        f.setLive(#"{"activity":{"state":"idle"},"settings":[{"category":"model","value":"provider/fixed-model"},{"category":"effort","value":"low"}]}"#)
        await f.wait("the effort shown") { f.controller.composer.header.settings.count == 2 }
        let shown = Self.chips(f)
        #expect(shown.touch == [["model", "provider/fixed-model", "menu"], ["effort", "Low", "none"]])
        #expect(shown.mac.map(\.id) == ["model", "effort"])
    }

    // MARK: - What Send does

    /// One rule decides what the box's Send does with its text, for the Mac's box and the touch box alike: sent, held
    /// for the launch or the sign-in, sent anyway to the launch, or refused with its words; and whether Send is on.
    @Test func theSendRuleIsOneForBothBoxes() throws {
        let open = ComposerState(mode: "send", canSend: true)
        let signedOut = ComposerState(mode: "send", canSend: false, sendReason: "signed_out")
        let gated = ComposerState(mode: "send", canSend: false, sendReason: "draft_present")
        func box(_ text: String = "Fix it", files: Bool = false, busy: Bool = false, readOnly: Bool = false, dialog: Bool = false,
                 launch: String? = nil, composer: ComposerState = open) -> ZeroKitSend.Box {
            ZeroKitSend.Box(text: text, hasFiles: files, busy: busy, readOnly: readOnly, dialogOpen: dialog, launch: ZeroKitLaunch.parse(launch),
                            composer: composer, hasSession: launch == nil, agentName: "Example")
        }
        func of(_ b: ZeroKitSend.Box, force: Bool = false) -> ZeroKitSend { ZeroKitSend.of(b, force: force) }
        func words(_ code: String) -> String { ZeroKitCommandCatalog.reasonDescription(code, agentName: "Example").text }

        #expect(of(box()) == .submit(force: false))
        #expect(of(box(""), force: true) == .nothing && of(box(busy: true)) == .nothing && of(box(readOnly: true)) == .nothing)
        #expect(of(box(dialog: true), force: true) == .nothing, "a dialog is answered first")
        #expect(of(box("", files: true)) == .submit(force: false), "attachments alone")
        // A launch takes the text: it waits while the launch holds; sent anyway it goes with launch.send.
        #expect(of(box(launch: Self.starting)) == .holdForLaunch && of(box(launch: Self.ready)) == .holdForLaunch)
        #expect(of(box(launch: Self.overridable)) == .refuse(why: nil), "the card says why")
        #expect(of(box(launch: Self.overridable), force: true) == .launchAnyway)
        #expect(of(box(files: true, launch: Self.starting)) == .refuse(why: "Attachments can't wait for Example to start"))
        #expect(of(box(launch: Self.signedOut)) == .refuse(why: nil), "a launch's sign-in holds nothing")
        // Signed out: held (not with attachments); sent anyway it goes with force.
        #expect(of(box(composer: signedOut)) == .holdForSignIn)
        #expect(of(box(files: true, composer: signedOut)) == .refuse(why: words("signed_out")))
        #expect(of(box(composer: signedOut), force: true) == .submit(force: true))
        // Off for another reason: refused with that reason's words; sent anyway with force.
        #expect(of(box(composer: gated)) == .refuse(why: words("draft_present")))
        #expect(of(box(composer: gated), force: true) == .submit(force: true))
        // Send is on while the box takes a message.
        #expect(ZeroKitSend.takes(box("")) && ZeroKitSend.takes(box(launch: Self.starting)) && ZeroKitSend.takes(box(composer: signedOut)))
        #expect(!ZeroKitSend.takes(box(composer: gated)) && !ZeroKitSend.takes(box(launch: Self.overridable))
                && !ZeroKitSend.takes(box(files: true, launch: Self.starting)))
    }

    /// Send anyway for the box's text, one rule for every line that offers it (the Mac's refused send and the sentence
    /// above its box, the touch box's status line and hint): only for a send that may be overridden, from a device
    /// that sends, while the box holds text or a file. An empty box, or one of white space only, offers nothing.
    @Test func sendAnywayIsOfferedOnlyWithSomethingInTheBox() {
        let gated = ComposerState(mode: "send", canSend: false, sendReason: "draft_present")
        func box(_ text: String, files: Bool = false, readOnly: Bool = false, mode: String = "send") -> ZeroKitSend.Box {
            var c = gated
            c.mode = mode
            return ZeroKitSend.Box(text: text, hasFiles: files, busy: false, readOnly: readOnly, dialogOpen: false, launch: nil,
                                   composer: c, hasSession: true, agentName: "Example")
        }
        #expect(!ZeroKitSend.offersAnyway(box(""), overridable: true), "an empty box")
        #expect(!ZeroKitSend.offersAnyway(box(" \n "), overridable: true), "white space only")
        #expect(ZeroKitSend.offersAnyway(box("Fix it"), overridable: true), "text")
        #expect(ZeroKitSend.offersAnyway(box("", files: true), overridable: true), "a file alone")
        #expect(!ZeroKitSend.offersAnyway(box("Fix it"), overridable: false), "a send that may not be overridden")
        #expect(!ZeroKitSend.offersAnyway(box("Fix it", readOnly: true), overridable: true), "a device that only views")
        #expect(!ZeroKitSend.offersAnyway(box("Fix it", mode: "readonly"), overridable: true), "a box that does not send")
    }

    // MARK: - Send anyway, held messages

    /// A launch that needs the terminal on Yahui's own reading of the screen offers Send anyway on its card: the box's
    /// text goes with launch.send and `force` after one question, and its row says what became of it. An empty box is
    /// asked nothing; the Mac's box gets the question itself; a launch that may not be overridden offers nothing.
    @Test func aLaunchThatNeedsTheTerminalOffersSendAnywayAfterOneQuestion() async throws {
        for light in [true, false] {
            for narrow in [false, true] {
                let g = try Fixture(light: light, width: narrow ? 390 : 760, launch: Self.overridable, attached: false)
                g.controller.composer.input("Run it anyway")
                let hits = try g.settle(shot: "launch-anyway-\(light ? "light" : "dark")\(narrow ? "-narrow" : "")")
                let btn = try #require(hits.first { $0.id == "launch-anyway" }).rectPt
                #expect(btn.minX >= 0 && btn.maxX <= g.viewport.width, "\(btn)")
                #expect(g.controller.sessionActions["launch-anyway"] == .launchAnyway)
            }
        }
        let client = LaunchClient()
        let f = try Fixture(launch: Self.overridable, attached: false)
        await f.connect(client)
        f.controller.composer.input("Run it anyway")
        _ = try f.settle()
        f.click("launch-anyway")
        #expect(f.controller.composer.anyway == ZeroKitAnywayAsk(target: .box, question: ZeroKitSend.anywayQuestion(reason: "screen_unknown", agentName: "Example")))
        #expect(client.submits.isEmpty, "nothing goes before the answer")
        f.controller.composer.act("anyway-go")
        #expect(f.controller.composer.draft.isEmpty && f.controller.composer.anyway == nil)
        await f.wait("launch.send") { client.submits.count == 1 }
        #expect(client.submits.first?.kind == "launch.send")
        #expect(client.submits.first?.input == #"{"force":true,"launch_id":"l1","terminal_id":"x1","text":"Run it anyway"}"#)
        await f.wait("its row says sent") { f.controller.heldMessages.first?.state == "sent" }
        let shown = try f.settle(shot: "launch-anyway-sent-light")
        #expect(!Self.ids(shown).contains { $0.hasPrefix("held-") }, "a message on its way has no Edit")
        // An empty box is asked nothing.
        f.click("launch-anyway")
        #expect(f.controller.composer.anyway == nil)
        // The Mac's box asks it itself.
        var asked: ZeroKitAnywayAsk?
        f.controller.onAskAnyway = { asked = $0 }
        f.click("launch-anyway")
        #expect(asked?.target == .box)
        // Not on Yahui's own reading: no Send anyway.
        let plain = try Fixture(launch: Self.needsTerminal, attached: false)
        #expect(!Self.ids(try plain.settle()).contains("launch-anyway"))
    }

    /// Sent while the agent is signed out, a message is held (never typed into the terminal): its row says so, with
    /// Send anyway, Edit and Dismiss. Signed in, the row says so and offers Send; nothing goes by itself, only Send
    /// sends it.
    @Test func aMessageSentWhileSignedOutIsHeldAndOnlyItsSendSendsIt() async throws {
        for light in [true, false] {
            for narrow in [false, true] {
                let g = try Fixture(light: light, width: narrow ? 390 : 760, live: Self.signedOutLive, capabilities: Self.signedOutCapabilities, rows: 2)
                await g.composerSettled()
                #expect(g.controller.hold("Run the tests again", until: .signIn))
                _ = try g.settle(shot: "signin-held-\(light ? "light" : "dark")\(narrow ? "-narrow" : "")", top: false)
            }
        }
        let f = try Fixture(live: Self.signedOutLive, capabilities: Self.signedOutCapabilities, rows: 2)
        await f.composerSettled()
        f.controller.composer.input("Run the tests again")
        #expect(f.controller.composer.sendState().disabled == false)
        f.controller.composer.send(force: false)
        #expect(f.controller.heldMessages.map(\.text) == ["Run the tests again"] && f.controller.heldMessages.first?.until == .signIn)
        #expect(f.controller.composer.draft.isEmpty && f.conversation.sent.isEmpty)
        let held = Self.ids(try f.settle(top: false))
        #expect(held.isSuperset(of: ["held-anyway:h1", "held-edit:h1", "held-dismiss:h1"]) && !held.contains("held-send:h1"))
        // Signed in: Send.
        f.conversation.setCapabilities(Self.capabilities)
        f.setLive(#"{"activity":{"state":"idle"}}"#)
        let ready = Self.ids(try f.settle(shot: "signin-held-ready-light", top: false))
        #expect(ready.contains("held-send:h1") && !ready.contains("held-anyway:h1"))
        try await Task.sleep(for: .milliseconds(100))
        #expect(f.conversation.sent.isEmpty, "nothing is sent by itself")
        f.click("held-send:h1")
        await f.wait("sent") { f.conversation.sent == ["Run the tests again"] }
        await f.wait("its row gone") { f.controller.heldMessages.isEmpty }
    }

    /// A message held for the sign-in may be sent anyway after one question; one left waiting when the pane shows
    /// another conversation is that conversation's draft again, not lost.
    @Test func aMessageHeldForTheSignInGoesAnywayOrStaysAsTheDraft() async throws {
        let f = try Fixture(live: Self.signedOutLive, capabilities: Self.signedOutCapabilities, rows: 2)
        await f.composerSettled()
        #expect(f.controller.hold("Check the logs", until: .signIn))
        _ = try f.settle(top: false)
        f.click("held-anyway:h1")
        #expect(f.controller.composer.anyway?.target == .held("h1"))
        #expect(f.conversation.sent.isEmpty)
        f.controller.composer.act("anyway-go")
        await f.wait("sent anyway") { f.conversation.forced == ["Check the logs"] }
        await f.wait("its row gone") { f.controller.heldMessages.isEmpty }
        #expect(f.controller.hold("Then the metrics", until: .signIn))
        f.model.chats.setDraft("A draft", key: "m1/c1")
        f.controller.attach(session: nil, launchJSON: nil)
        #expect(f.controller.heldMessages.isEmpty)
        #expect(f.model.chats.draft(key: "m1/c1") == "Then the metrics\nA draft")
    }

    /// A launch.send refused gives the message (and those waiting after it) back to the box, which says why in the
    /// words of its own refused send, with Send anyway where the refusal may be overridden; the Mac's box is told the
    /// refusal instead. Refused as not ready, a message waits again and says nothing.
    @Test func aRefusedLaunchSendGivesTheMessageBackAndSaysWhy() async throws {
        let client = LaunchClient { _ in
            var o = SubmitOutcome(commandId: "c-l", status: .rejected, errorCode: "capability_unavailable", errorMessage: "not recognised",
                                  errorReason: "screen_unknown")
            o.errorOverridable = true
            return o
        }
        let f = try Fixture(launch: Self.ready, attached: false)
        await f.connect(client)
        #expect(f.controller.hold("Fix the build", until: .launch))
        await f.wait("given back") { f.controller.composer.draft == "Fix the build" }
        #expect(f.controller.heldMessages.isEmpty)
        let status = f.controller.composer.boxState()["status"] as? [String: Any]
        #expect(status?["head"] as? String == "Not sent")
        #expect(status?["words"] as? String == ZeroKitCommandCatalog.reasonDescription("screen_unknown", agentName: "Example").text)
        #expect(((status?["acts"] as? [[String: Any]]) ?? []).contains { $0["act"] as? String == "anyway" })
        // The Mac's box.
        var said: ZeroKitComposerModel.Refusal?
        var back: [String] = []
        f.controller.onSendRefused = { said = $0 }
        f.controller.onTakeBackToComposer = { texts, _ in back += texts }
        #expect(f.controller.hold("Again", until: .launch))
        await f.wait("told") { said != nil }
        #expect(said?.reason == "screen_unknown" && said?.overridable == true && back == ["Again"])

        let notReady = LaunchClient { _ in SubmitOutcome(commandId: "c-n", status: .rejected, errorCode: "rejected", errorMessage: "x", errorReason: "not_ready") }
        let g = try Fixture(launch: Self.ready, attached: false)
        await g.connect(notReady)
        #expect(g.controller.hold("Wait for it", until: .launch))
        await g.wait("refused") { notReady.submits.count == 1 && g.controller.heldMessages.first?.state == nil }
        #expect(g.controller.composer.receipt == nil && g.controller.composer.draft.isEmpty)
    }

    /// A conversation taking over from a launch keeps what was typed in the box and not sent: it is that
    /// conversation's draft now (the Mac's box is told), and the pane's own key keeps nothing.
    @Test func takingOverFromALaunchKeepsWhatWasTypedInTheBox() async throws {
        let f = try Fixture(launch: Self.starting, attached: false)
        f.controller.composer.input("Half a thought")
        #expect(f.model.chats.draft(key: "m1/p1") == "Half a thought")
        var moved: String?
        f.controller.onComposerDraftMoved = { moved = $0 }
        f.controller.attach(session: f.session, launchJSON: nil)
        #expect(f.controller.composer.draft == "Half a thought")
        #expect(moved == "Half a thought")
        #expect(f.model.chats.draft(key: "m1/c1") == "Half a thought" && f.model.chats.draft(key: "m1/p1").isEmpty)
    }

    /// A launch that ends while the pane shows its terminal (no view updates the controller): the catalog's change
    /// is followed, and the waiting messages are a draft again, never sent by a later launch.
    @Test func aLaunchThatEndsWhileThePaneShowsItsTerminalGivesTheWaitingMessagesBack() async throws {
        let client = LaunchClient()
        let f = try Fixture(launch: Self.starting, attached: false)
        await f.connect(client)
        #expect(f.model.paneHasChatPage("m1", "p1"))
        #expect(f.controller.hold("Fix it", until: .launch))
        client.edit { $0.terminals[0].launch = nil }
        f.model.refreshAll()
        await f.wait("the draft back") { f.controller.composer.draft == "Fix it" }
        #expect(f.controller.heldMessages.isEmpty && f.controller.launch == nil)
        #expect(client.submits.isEmpty)
    }

    // MARK: - Banner

    @Test func bannerWords() throws {
        let now = try #require(ZeroKitBanner.date("2030-01-01T00:00:00Z"))
        let clock: (Date) -> String = { _ in "09:30" }
        let limit = ZeroKitBanner.limit(.init(window: "five_hour", resetsAt: "2030-01-01T01:02:03Z"))
        #expect(limit.words(now: now, windowNames: ["five_hour": "5-hour"], clock: clock)
                == .init(title: "5-hour limit", detail: "resets in 1:02:03 · won’t continue automatically · 09:30", tone: .bad, ticks: true))
        let scheduled = ZeroKitBanner.limit(.init(window: "weekly", continuesAt: "2030-01-01T00:05:00Z", autoContinue: "scheduled"))
        #expect(scheduled.words(now: now, windowNames: [:], clock: clock).detail == "continues automatically in 5:00 · 09:30")
        let passed = ZeroKitBanner.limit(.init(continuesAt: "2029-12-31T23:59:00Z", autoContinue: "scheduled"))
        #expect(passed.words(now: now, windowNames: [:], clock: clock) == .init(title: "Usage limit", detail: "about to continue", tone: .bad, ticks: false))
        let awaiting = ZeroKitBanner.limit(.init(resetsAt: "2029-12-31T23:00:00Z", autoContinue: "awaiting_user"))
        #expect(awaiting.words(now: now, windowNames: [:], clock: clock).detail == "has reset · waiting for you to continue")
        let retry = ZeroKitBanner.retry(.init(reason: "Overloaded\nmore", nextAt: "2030-01-01T00:00:12Z", attempt: 2, maxAttempts: 10))
        #expect(retry.words(now: now, windowNames: [:], clock: clock) == .init(title: "Overloaded", detail: "retrying in 0:12 · 2 of 10", tone: .warn, ticks: true))
        #expect(ZeroKitBanner.stale(observedAt: "2030-01-01T00:00:00Z").words(now: now, windowNames: [:], clock: clock).detail == "last update 09:30")
        // A limit wins over a retry, a retry over a stale activity.
        #expect(ZeroKitBanner.parse(live: ["limit": [:], "retry": [:]]).map { if case .limit = $0 { true } else { false } } == true)
        #expect(ZeroKitBanner.parse(live: ["activity": ["freshness": "stale", "observed_at": "x"]]) == .stale(observedAt: "x"))
        #expect(ZeroKitBanner.parse(live: ["activity": ["freshness": "live"]]) == nil)
    }

    /// The banner takes its own space at the top: the first message moves below it while it is shown, and back up
    /// when it is cleared; no row is drawn under it.
    @Test func bannerTakesItsOwnSpaceAndGivesItBack() throws {
        let f = try Fixture(rows: 4)
        let before = try #require(f.firstLineTop)
        f.setLive(Self.limitLive)
        #expect(f.controller.timeline.header.banner != nil)
        for light in [true, false] {
            for narrow in [false, true] {
                let g = try Fixture(light: light, width: narrow ? 390 : 760, live: Self.limitLive, rows: 4)
                _ = try g.settle(shot: "banner-\(light ? "light" : "dark")\(narrow ? "-narrow" : "")")
            }
        }
        _ = try f.settle()
        let with = try #require(f.firstLineTop)
        let bannerBottom = f.controller.bannerRowClip(CGRect(origin: .zero, size: f.viewport)).minY
        #expect(with >= bannerBottom, "the first line at \(with), the banner ends at \(bannerBottom)")
        #expect(with > before)
        f.setLive(#"{"activity":{"state":"idle"}}"#)
        _ = try f.settle()
        #expect(f.controller.timeline.header.banner == nil)
        #expect(abs((f.firstLineTop ?? 0) - before) < 0.5)
    }

    // MARK: - Queued at the agent

    /// A setting chip whose choice is made in the agent's own picker types the picker's command: that command is not a
    /// message of the user, so no bubble stands for it, neither while it is on its way nor after its delivery
    /// report; a prompt the user sends still has its bubble.
    @Test func aPickerCommandIsNeverABubble() async throws {
        let f = try Fixture(rows: 2)
        let pending = OutboxEntryValue(commandId: "c1", kind: "prompt.submit", text: "/model", receipt: "pending")
        final class Rows { var ids: [String] = [] }
        let onItsWay = Rows()
        f.conversation.whileSending = { _ in
            f.conversation.setOutbox([pending])
            await f.session.check("c1")
            _ = try? f.settle()
            onItsWay.ids = f.controller.cachedRows.map(\.id)
        }
        f.controller.composer.onPicker?("/model")
        await f.wait("the picker's command sent") { f.conversation.sent == ["/model"] && !onItsWay.ids.isEmpty }
        #expect(!onItsWay.ids.contains { $0.hasPrefix("sent:") }, "on its way: \(onItsWay.ids)")
        // Delivered, the entry still held until the client settles it.
        f.conversation.setOutbox([OutboxEntryValue(commandId: "c1", kind: "prompt.submit", text: "/model", receipt: "delivered")])
        await f.session.check("c1")
        _ = try f.settle()
        #expect(!f.controller.cachedRows.contains { $0.id.hasPrefix("sent:") }, "delivered: \(f.controller.cachedRows.map(\.id))")
        // A prompt of the user's own, sent the same way: its bubble.
        f.conversation.whileSending = nil
        f.conversation.setOutbox([OutboxEntryValue(commandId: "c2", kind: "prompt.submit", text: "Run the tests", receipt: "delivered")])
        await f.session.check("c2")
        _ = try f.settle()
        #expect(f.controller.cachedRows.contains { $0.id == "sent:c2" })
    }

    /// The messages the agent holds are user bubbles at the conversation's end, after the recorded transcript and the
    /// working line, in the order held, each with Edit and Send now as the capabilities offer on the line under it;
    /// one Yahui's own send draws is not drawn twice; they go when the queue drains, and so does their space.
    @Test func messagesQueuedAtTheAgentAreListedAndGoWhenTheQueueDrains() async throws {
        let f = try Fixture(live: Self.queueLive, rows: 2)
        for light in [true, false] {
            for narrow in [false, true] {
                let g = try Fixture(light: light, width: narrow ? 390 : 760, live: Self.queueLive, rows: 2)
                _ = try g.settle(shot: "at-agent-\(light ? "light" : "dark")\(narrow ? "-narrow" : "")")
            }
        }
        let hits = try f.settle()
        let ids = Self.ids(hits)
        #expect(ids.isSuperset(of: ["agentq-edit:q1", "agentq-steer:q1", "agentq-edit:q2", "agentq-steer:q2"]))
        #expect(f.controller.sessionActions["agentq-edit:q2"] == .queuedEdit("Then update the notes"))
        // The bubbles follow the transcript and the working line; each one's actions are under it, above the next.
        #expect(f.controller.cachedRows.suffix(3).map(\.id) == ["working", "sent:q:q1", "sent:q:q2"])
        let rows = f.controller.rowsOnScreenForTesting()
        #expect(rows.suffix(3).map(\.id) == ["working", "sent:q:q1", "sent:q:q2"], "on screen")
        for p in rows { #expect(abs(p.height - p.freshHeight) < 0.5, "\(p.id) is laid out at \(p.height), measures \(p.freshHeight)") }
        for (a, b) in zip(rows, rows.dropFirst()) { #expect(a.screenTop + a.height <= b.screenTop + 0.5, "\(a.id) ends below \(b.id)'s top") }
        let b1 = try #require(hits.first { $0.id == "msg:sent:q:q1" }).rectPt
        let b2 = try #require(hits.first { $0.id == "msg:sent:q:q2" }).rectPt
        let q1 = try #require(hits.first { $0.id == "agentq-steer:q1" }).rectPt
        let q2 = try #require(hits.first { $0.id == "agentq-steer:q2" }).rectPt
        let recordedEnd = try #require(f.controller.textSelection.lines.filter { $0.blockID == "i0" || $0.blockID == "i1" }.map(\.rectPt.maxY).max())
        #expect(b1.minY >= recordedEnd, "the first held bubble starts at \(b1.minY), the transcript ends at \(recordedEnd)")
        #expect(f.controller.textSelection.lines.filter { $0.blockID == "sent:q:q1" }.map(\.text) == ["Also run the linter"])
        #expect(q1.minY >= b1.maxY && q1.maxY <= b2.minY, "q1's actions at \(q1), between its bubble \(b1) and the next \(b2)")
        #expect(q2.minY >= b2.maxY)
        f.click("agentq-steer:q1")
        await f.wait("steered") { f.conversation.steered == 1 }
        // A held message naming Yahui's own send is that send's row.
        let paired = ZeroKitQueuedMessage.atAgent(
            [ZeroKitQueuedMessage(id: "q1", text: "a", delivery: "queued", commandId: "c9"), ZeroKitQueuedMessage(id: "q2", text: "Same  text", delivery: "queued", commandId: nil)],
            outbox: [OutboxEntryValue(commandId: "c9", kind: "prompt.submit", text: "a", receipt: "delivered"),
                     OutboxEntryValue(commandId: "c10", kind: "prompt.submit", text: "Same text", receipt: "delivered")])
        #expect(paired.isEmpty)
        f.setLive(#"{"activity":{"state":"idle"},"queue":[]}"#)
        let drained = try f.settle()
        #expect(!Self.ids(drained).contains { $0.hasPrefix("agentq-") })
        #expect(f.controller.sessionFooterHeight(widthPt: 600) == 0)
    }

    /// The agent's own sign-in in a conversation (`live.auth`): its card after the transcript, Open terminal on it.
    @Test func signInCardFollowsTheTranscript() throws {
        let f = try Fixture(live: #"{"activity":{"state":"idle"},"auth":{"state":"signed_out","detail":"Session expired"}}"#, rows: 2)
        let hits = try f.settle(shot: "signin-conversation-light")
        let btn = try #require(hits.first { $0.id == "auth-terminal" }).rectPt
        let lastLine = try #require(f.controller.textSelection.lines.map(\.rectPt.maxY).max())
        #expect(btn.minY > lastLine)
        f.setLive(#"{"activity":{"state":"idle"}}"#)
        #expect(!Self.ids(try f.settle()).contains("auth-terminal"))
    }
}
#endif
