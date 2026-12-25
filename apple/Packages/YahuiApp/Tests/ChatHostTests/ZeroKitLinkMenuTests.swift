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

/// A conversation of constructed items.
final class LinkConversation: ConversationHandle, @unchecked Sendable {
    private let headerValue: ConversationHeaderValue
    private let itemsById: [String: String]
    private let order: [String]

    init(header: ConversationHeaderValue, items: [(String, String)]) {
        headerValue = header
        order = items.map(\.0)
        itemsById = Dictionary(uniqueKeysWithValues: items)
    }

    func next() async -> ConversationSignal? { nil }
    func header() -> ConversationHeaderValue? { headerValue }
    func itemStamps() -> [String: ItemStampValue] {
        Dictionary(uniqueKeysWithValues: order.map { ($0, ItemStampValue(revision: "2", head: false)) })
    }
    func items(ids: [String]) -> [String] { ids.compactMap { itemsById[$0] } }
    func loadEarlier(limit: UInt32?) async throws -> Int { 0 }
    func loadItems(ids: [String], runs: [String], head: Bool, since: String?) async throws -> Int { 0 }
    func readContent(id: String, version: String, size: UInt64, offset: UInt64, maxBytes: UInt64) async throws -> ContentChunkValue {
        ContentChunkValue(data: Data(), nextOffset: 0, eof: true, size: 0)
    }
    func outbox() -> [OutboxEntryValue] { [] }
    func sendPrompt(_ text: String) async throws -> SentValue { SentValue(commandId: "c1", receipt: "delivered") }
    func stop() async throws -> SentValue { SentValue(commandId: "c2", receipt: "delivered") }
    func steer() async throws -> SentValue { SentValue(commandId: "c3", receipt: "delivered") }
    func answer(requestId: String, optionId: String, text: String?, answers: [QuestionAnswerValue]) async throws -> SentValue {
        SentValue(commandId: "c4", receipt: "delivered")
    }
    func check(commandId: String) async throws {}
    func resolve(commandId: String) async throws {}
    func dismiss(commandId: String) {}
    func close() {}
}

/// A right-click on a link in the transcript puts the link's items first (`LinkRules.menu`), then the menu as it is
/// without a link; a file link adds Show Changes when its workspace's Changes list it. A file link whose text is
/// shorter than its address has the address as its label (`ZeroKitHoverTipTests` for how the label shows).
@Suite("ZeroKit link menu", .serialized)
@MainActor
struct ZeroKitLinkMenuTests {
    /// A loopback link forwards (the conversation's machine is not this Mac), remote port 3000.
    final class Forwards: ForwardAPI, @unchecked Sendable {
        var result: LinkOpen = .asIs("x")
        var stopped: [String] = []
        func linkPlan(url: String, machineIsLocal: Bool) -> LinkPlan {
            let fwd = !machineIsLocal && url.contains("localhost")
            return LinkPlan(forward: fwd, remotePort: fwd ? 3000 : nil, url: url)
        }
        func linkRewrite(url: String, localPort: UInt16) -> String? { nil }
        func openLink(machineId: String, url: String, machineIsLocal: Bool) async throws -> LinkOpen { result }
        func forwardOpen(machineId: String, remotePort: UInt16) async throws -> ForwardInfo { throw FilesError(code: "x") }
        func forwardList() -> [ForwardInfo] { [] }
        func forwardStop(id: String) -> Bool { stopped.append(id); return true }
        func forwardEvents() -> (any ForwardFeedHandle)? { nil }
    }

    static let answer = (
        "a1",
        #"{"id":"a1","position":"1","revision":"2","turn_id":"t1","kind":"assistant_message","blocks":[{"type":"text","body":{"text":"See [a.rs](src/a.rs), [the docs](https://example.com/docs) and [the server](http://localhost:3000/x)."}}]}"#
    )

    @MainActor final class Fixture {
        let model = AppModel(storage: MemoryStorage())
        let forwards = Forwards()
        let controller: ZeroKitChatController
        let canvas: ZeroKitCanvasView
        let session: ChatSession
        let viewport = CGSize(width: 760, height: 500)
        var hits: [HitRegion] = []

        init(items: [(String, String)] = [ZeroKitLinkMenuTests.answer], offersRendererSwitch: Bool = true) throws {
            // The renderer's two items end the menu only while they are offered (`AppModel.offersChatRendererSwitch`).
            model.preferences.showFrameRate = offersRendererSwitch
            model.forwards.apiOverride = forwards
            let header = ConversationHeaderValue(conversationId: "c1", agentKind: "example", agentName: "Example", generation: "g1", revision: "2",
                                                 title: "Links", turnsJSON: "[]",
                                                 infoJSON: #"{"title":"Links","cwd":"/Users/example/project"}"#,
                                                 liveJSON: #"{"activity":{"state":"idle"}}"#)
            session = ChatSession(machineId: "box", conversationId: "c1", handle: LinkConversation(header: header, items: items))
            controller = ZeroKitChatController(machineId: "box", paneId: "p1", model: model)
            controller.theme = Theme.system(for: .light)
            canvas = try ZeroKitCanvasView(frame: NSRect(origin: .zero, size: viewport))
            canvas.isLightMode = true
            canvas.controller = controller
            controller.canvasView = canvas
            session.refresh()
            controller.attach(session: session, launchJSON: nil)
            canvas.layoutSubtreeIfNeeded()
            var now = 10.0
            _ = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
            for _ in 0..<60 {
                _ = controller.step(dt: 1.0 / 60.0, viewportPt: viewport, now: now)
                now += 1.0 / 60.0
            }
            hits = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0).scene.hitRegions
        }

        /// The first region drawn for the link to `url`.
        func link(_ url: String) throws -> HitRegion {
            try #require(hits.first { controller.actionLinks[$0.id] == url }, "a link to \(url): \(hits.map(\.id))")
        }

        func menu(_ url: String) throws -> NSMenu {
            let hit = try link(url)
            return try #require(controller.contextMenu(at: CGPoint(x: hit.rectPt.midX, y: hit.rectPt.midY), hit: hit, defaultMenu: nil))
        }
    }

    /// Identifiers of the link's items without `yahui.chat.`; "-" for a separator; the rest of the menu by title.
    private func ids(_ menu: NSMenu) -> [String] {
        menu.items.map { item in
            if item.isSeparatorItem { return "-" }
            if let id = item.identifier?.rawValue, id.hasPrefix("yahui.chat.") { return String(id.dropFirst("yahui.chat.".count)) }
            return item.title
        }
    }

    private func run(_ menu: NSMenu, _ id: String) {
        guard let item = menu.items.first(where: { $0.identifier?.rawValue == "yahui.chat." + id }), let action = item.action else {
            Issue.record("no item \(id)"); return
        }
        NSApplication.shared.sendAction(action, to: item.target, from: item)
    }

    private static let rest = ["Switch to Web Chat", "Compare Web & ZeroKit Side by Side"]

    @Test func theLinksItemsComeFirstByTarget() async throws {
        let f = try Fixture()
        f.controller.linkHasChange = { _ in false }
        #expect(ids(try f.menu("https://example.com/docs")) == ["copy-link-address", "open-link", "-"] + Self.rest)
        #expect(try f.menu("https://example.com/docs").items.prefix(2).map(\.title) == ["Copy Link Address", "Open Link"])
        #expect(ids(try f.menu("src/a.rs")) == ["copy-link-address", "open-file", "-"] + Self.rest)
        #expect(ids(try f.menu("http://localhost:3000/x")) == ["copy-link-address", "open-through-forward", "copy-forwarded-address", "-"] + Self.rest)

        // With the link's forward made: Stop Forwarding after Copy Forwarded Address.
        f.forwards.result = .forwarded("http://localhost:3001/x", ForwardInfo(id: "f1", machineId: "box", remotePort: 3000, localPort: 3001,
                                                                             localUrl: "http://localhost:3001", state: .active))
        _ = await f.model.forwards.open("http://localhost:3000/x", machineId: "box")
        let fwd = try f.menu("http://localhost:3000/x")
        #expect(ids(fwd) == ["copy-link-address", "open-through-forward", "copy-forwarded-address", "stop-forwarding", "-"] + Self.rest)
        #expect(fwd.items.prefix(4).map(\.title) == ["Copy Link Address", "Open Through Forward", "Copy Forwarded Address", "Stop Forwarding"])

        // Off a link, none of them.
        #expect(ids(try #require(f.controller.contextMenu(at: .zero, hit: nil, defaultMenu: nil))) == Self.rest)
    }

    /// The switch to the web page's chat and the comparison are in the menu only with the ZeroKit setting and
    /// "Show frame rate" on; without them the menu ends at its last group, no line under it. Before: always there.
    @Test func theRenderersItemsAreThereOnlyWhileOffered() throws {
        let off = try Fixture(offersRendererSwitch: false)
        off.controller.linkHasChange = { _ in false }
        #expect(ids(try off.menu("https://example.com/docs")) == ["copy-link-address", "open-link"])
        #expect(ids(try #require(off.controller.contextMenu(at: .zero, hit: nil, defaultMenu: nil))) == [])

        let web = try Fixture()
        web.model.preferences.renderingEngine = .web
        web.controller.linkHasChange = { _ in false }
        #expect(ids(try web.menu("https://example.com/docs")) == ["copy-link-address", "open-link"])

        let on = try Fixture()
        on.controller.linkHasChange = { _ in false }
        #expect(ids(try on.menu("https://example.com/docs")) == ["copy-link-address", "open-link", "-"] + Self.rest)
    }

    @Test func aFileLinkInTheWorkspacesChangesGetsShowChanges() async throws {
        let f = try Fixture()
        var asked: [String] = []
        f.controller.linkHasChange = { asked.append($0); return true }
        let menu = try f.menu("src/a.rs")
        for _ in 0..<100 where menu.items.count < 6 { try await Task.sleep(for: .milliseconds(10)) }
        #expect(ids(menu) == ["copy-link-address", "open-file", "show-changes", "-"] + Self.rest)
        #expect(asked == ["src/a.rs"])
        let changes = try #require(menu.items.first { $0.identifier?.rawValue == "yahui.chat.show-changes" })
        #expect(changes.title == "Show Changes")
        #expect(changes.action == #selector(ZeroKitChatMenuTarget.showChanges(_:)) && changes.representedObject as? String == "src/a.rs")

        // A web link is not asked.
        _ = try f.menu("https://example.com/docs")
        try await Task.sleep(for: .milliseconds(50))
        #expect(asked == ["src/a.rs"])
    }

    @Test func eachItemDoesItsAction() async throws {
        let f = try Fixture()
        f.controller.linkHasChange = { _ in false }
        var opened: [URL] = []
        f.model.openExternal = { opened.append($0) }
        let pasteboard = "local.yahui.test.zerokit-link-menu.\(ProcessInfo.processInfo.processIdentifier)"
        defer { NSPasteboard(name: NSPasteboard.Name(pasteboard)).releaseGlobally() }
        try await YahuiPasteboard.$scoped.withValue(pasteboard) {
            let board = NSPasteboard(name: NSPasteboard.Name(pasteboard))
            run(try f.menu("src/a.rs"), "copy-link-address")
            #expect(board.string(forType: .string) == "/Users/example/project/src/a.rs", "a file's address with the conversation's folder")
            run(try f.menu("https://example.com/docs"), "copy-link-address")
            #expect(board.string(forType: .string) == "https://example.com/docs")

            run(try f.menu("https://example.com/docs"), "open-link")
            for _ in 0..<100 where opened.isEmpty { try await Task.sleep(for: .milliseconds(10)) }
            #expect(opened == [URL(string: "https://example.com/docs")!])
            #expect(try f.menu("src/a.rs").items.first { $0.identifier?.rawValue == "yahui.chat.open-file" }?.representedObject as? String == "src/a.rs")

            f.forwards.result = .forwarded("http://localhost:3001/x", ForwardInfo(id: "f1", machineId: "box", remotePort: 3000, localPort: 3001,
                                                                                 localUrl: "http://localhost:3001", state: .active))
            board.clearContents()
            run(try f.menu("http://localhost:3000/x"), "copy-forwarded-address")
            for _ in 0..<100 where board.string(forType: .string) == nil { try await Task.sleep(for: .milliseconds(10)) }
            #expect(board.string(forType: .string) == "http://localhost:3001/x")
            run(try f.menu("http://localhost:3000/x"), "stop-forwarding")
            #expect(f.forwards.stopped == ["f1"] && f.model.forwards.forwards.isEmpty)
        }
    }

    @Test func aFileLinkShorterThanItsAddressHasItsAddressAsTooltip() throws {
        let f = try Fixture()
        let file = try f.link("src/a.rs"), web = try f.link("https://example.com/docs")
        #expect(f.controller.linkToolTipText("src/a.rs", label: file.label) == "/Users/example/project/src/a.rs")
        #expect(f.controller.linkToolTipText("/Users/example/project/src/a.rs", label: "/Users/example/project/src/a.rs") == nil)
        #expect(f.controller.linkToolTipText("https://example.com/docs", label: "the docs") == nil)

        f.controller.handleHover(id: file.id, pointerPt: CGPoint(x: file.rectPt.midX, y: file.rectPt.midY))
        #expect(f.controller.hoverTip?.id == file.id)
        #expect(f.controller.hoverTip?.text == "/Users/example/project/src/a.rs")
        f.controller.handleHover(id: web.id, pointerPt: CGPoint(x: web.rectPt.midX, y: web.rectPt.midY))
        #expect(f.controller.hoverTip == nil, "a web link has none")
        f.controller.handleHover(id: file.id, pointerPt: CGPoint(x: file.rectPt.midX, y: file.rectPt.midY))
        f.controller.handleHover(id: nil, pointerPt: nil)
        #expect(f.controller.hoverTip == nil, "off the link, the label goes")
    }
}
#endif
