#if os(macOS)
import AppKit
import AppState
import CoreGraphics
import DesignSystem
import Foundation
import Testing
@testable import ChatHost
import ZeroKitCore
import ImageIO
import ZeroKitMac

/// Two machines whose catalogs change while the chat is shown: machine-a (m1, Herdr and herdr-core runtimes) and
/// devbox (m2, herdr-core only).
final class AddressClient: ClientAPI, @unchecked Sendable {
    private let lock = NSLock()
    private var snapshots: [String: CatalogSnapshot]

    static func pane(_ id: String, _ rt: String, _ w: String, _ t: String, _ address: String?, terminal: String? = nil) -> PaneInfo {
        var p = PaneInfo(id: id, runtimeId: rt, workspaceId: w, tabId: t, content: .terminal(terminal ?? "x-" + id))
        p.herdrAddress = address
        return p
    }

    init() {
        let m1Panes = [Self.pane("p1", "r1", "w-a", "t-a", "w1:t1:p1"), Self.pane("p3", "r1", "w-a", "t-b", "w1:t2:p3"),
                       Self.pane("pc", "r2", "w-c", "t-c", "t5k")]
        let m1 = CatalogSnapshot(
            machineId: "m1",
            runtimes: [RuntimeInfo(id: "r1", backend: "herdr"), RuntimeInfo(id: "r2", backend: "herdr-core")],
            workspaces: [WorkspaceInfo(id: "w-a", runtimeId: "r1", label: "one", order: 0, tabIds: ["t-a", "t-b"], activeTabId: "t-a"),
                         WorkspaceInfo(id: "w-c", runtimeId: "r2", label: "core", order: 1, tabIds: ["t-c"], activeTabId: "t-c")],
            tabs: [TabInfo(id: "t-a", workspaceId: "w-a", runtimeId: "r1", label: "1", order: 0, paneIds: ["p1"], layout: .pane("p1")),
                   TabInfo(id: "t-b", workspaceId: "w-a", runtimeId: "r1", label: "2", order: 1, paneIds: ["p3"], layout: .pane("p3")),
                   TabInfo(id: "t-c", workspaceId: "w-c", runtimeId: "r2", label: "1", order: 0, paneIds: ["pc"], layout: .pane("pc"))],
            panes: m1Panes,
            terminals: m1Panes.map { TerminalInfo(id: "x-" + $0.id, runtimeId: $0.runtimeId, label: $0.id, paneIds: [$0.id]) })
        let m2 = CatalogSnapshot(
            machineId: "m2",
            runtimes: [RuntimeInfo(id: "r9", backend: "herdr-core")],
            workspaces: [WorkspaceInfo(id: "w-d", runtimeId: "r9", label: "dev", order: 0, tabIds: ["t-d", "t-e"], activeTabId: "t-d")],
            tabs: [TabInfo(id: "t-d", workspaceId: "w-d", runtimeId: "r9", label: "1", order: 0, paneIds: ["pd"], layout: .pane("pd")),
                   TabInfo(id: "t-e", workspaceId: "w-d", runtimeId: "r9", label: "2", order: 1, paneIds: ["pe"], layout: .pane("pe"))],
            panes: [Self.pane("pd", "r9", "w-d", "t-d", "t2w"), Self.pane("pe", "r9", "w-d", "t-e", "t7q")],
            terminals: [TerminalInfo(id: "x-pd", runtimeId: "r9", label: "pd", paneIds: ["pd"]),
                        TerminalInfo(id: "x-pe", runtimeId: "r9", label: "pe", paneIds: ["pe"])])
        snapshots = ["m1": m1, "m2": m2]
    }

    func edit(_ machine: String, _ change: (inout CatalogSnapshot) -> Void) {
        lock.withLock {
            guard var s = snapshots[machine] else { return }
            change(&s)
            s.revision = String((Int(s.revision) ?? 0) + 1)
            snapshots[machine] = s
        }
    }

    func signals() -> AsyncStream<ClientSignal> { AsyncStream { _ in } }
    func hubs() -> [HubInfo] { [HubInfo(index: 0, gatewayId: "g", connected: true)] }
    func machines() -> [MachineInfo] {
        var a = MachineInfo(id: "m1", label: "Studio", reachable: true, link: "online")
        a.herdrName = "machine-a"
        return [a, MachineInfo(id: "m2", label: "devbox", reachable: true, link: "online")]
    }
    func discoverySettled() -> Bool { true }
    func catalog(machineId: String) -> CatalogSnapshot? { lock.withLock { snapshots[machineId] } }
    func watchCatalog(machineId: String) {}
    func unwatchCatalog(machineId: String) {}
    func sidebar(preferences: SidebarPreferences) -> SidebarTree { SidebarTree(machines: []) }
    func submit(machineId: String, kind: String, inputJSON: String, runtimeId: String?, timeoutMs: UInt32) async throws -> SubmitOutcome {
        SubmitOutcome(commandId: "c", status: .accepted)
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

/// Pane addresses in the ZeroKit chat are links exactly while a pane has them, read from the pane the message is
/// shown in, for both Herdr runtimes; links come and go with the panes without moving any text.
@Suite("ZeroKit Herdr links", .serialized)
@MainActor
struct ZeroKitHerdrLinksTests {
    static let text = "Open machine-a:w1:t2:p3 or w1:t2:p9, not text:plain; devbox/t2w, t5k and t7q too."

    struct Frame {
        var links: Set<String>
        var rowHeight: CGFloat
        var pieces: [CGRect]
    }

    @MainActor final class Fixture {
        let client = AddressClient()
        let model = AppModel(storage: MemoryStorage())
        let controller: ZeroKitChatController
        let canvas: ZeroKitCanvasView

        init(text: String = ZeroKitHerdrLinksTests.text, light: Bool = true) async throws {
            controller = ZeroKitChatController(machineId: "m1", paneId: "p1", model: model)
            controller.theme = Theme.system(for: light ? .light : .dark)
            let item: [String: Any] = [
                "id": "a1", "position": "100", "revision": "1", "kind": "assistant_message",
                "blocks": [["type": "text", "body": ["text": text]]]
            ]
            let json = String(decoding: try JSONSerialization.data(withJSONObject: item), as: UTF8.self)
            controller.applyPush(.apply(headerJSON: #"{"info":{"title":"Links"}}"#, upserts: [json], removed: []))
            canvas = try ZeroKitCanvasView(frame: NSRect(origin: .zero, size: CGSize(width: 720, height: 600)))
            canvas.isLightMode = light
            canvas.controller = controller
            controller.canvasView = canvas
            model.attach(client)
            for _ in 0..<300 where model.catalog.catalog("m1") == nil || model.catalog.catalog("m2") == nil {
                try await Task.sleep(for: .milliseconds(10))
            }
            canvas.layoutSubtreeIfNeeded()
            controller.isAutoFollow = false
            controller.scroll.snapTo(0)
        }

        /// `shot`: also writes the frame as a PNG when `YAHUI_HERDR_LINK_SHOTS_DIR` is set.
        func frame(shot: String? = nil) throws -> Frame {
            controller.drawnInlinePieces = []
            let snap = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
            if let shot, let dir = ProcessInfo.processInfo.environment["YAHUI_HERDR_LINK_SHOTS_DIR"], !dir.isEmpty,
               let dest = CGImageDestinationCreateWithURL(URL(fileURLWithPath: dir).appendingPathComponent(shot + ".png") as CFURL,
                                                          "public.png" as CFString, 1, nil) {
                CGImageDestinationAddImage(dest, snap.image, nil)
                CGImageDestinationFinalize(dest)
            }
            let links = Set(snap.scene.hitRegions.filter { $0.id.hasPrefix("herdr:") }.compactMap(\.label))
            let row = snap.scene.hitRegions.first { $0.id == "msg:a1" }?.rectPt.height ?? -1
            return Frame(links: links, rowHeight: row, pieces: (controller.drawnInlinePieces ?? []).map(\.rectPt))
        }

        func change(_ machine: String, _ edit: (inout CatalogSnapshot) -> Void) {
            client.edit(machine, edit)
            model.refreshAll()
        }
    }

    @Test func anAddressIsALinkExactlyWhileAPaneHasIt() async throws {
        let f = try await Fixture()
        let before = try f.frame(shot: "light-before")
        #expect(before.links == ["machine-a:w1:t2:p3", "devbox/t2w", "t5k"],
                "a Herdr pane, a herdr-core pane on another machine, a bare ID on the message's machine: \(before.links)")
        #expect(!before.links.contains("w1:t2:p9") && !before.links.contains("text:plain") && !before.links.contains("t7q"),
                "no pane: plain text (t7q is a terminal of devbox only)")

        // The pane opens: its address becomes a link where it stands.
        f.change("m1") { $0.panes.append(AddressClient.pane("p9", "r1", "w-a", "t-b", "w1:t2:p9")) }
        let opened = try f.frame(shot: "light-opened")
        #expect(opened.links == before.links.union(["w1:t2:p9"]))
        #expect(opened.rowHeight == before.rowHeight && opened.pieces == before.pieces, "nothing moved")

        // It closes again, and devbox's terminal goes with its machine's catalog.
        f.change("m1") { $0.panes.removeAll { $0.id == "p9" } }
        f.change("m2") { $0.panes.removeAll { $0.id == "pd" } }
        let closed = try f.frame()
        #expect(closed.links == ["machine-a:w1:t2:p3", "t5k"])
        #expect(closed.rowHeight == before.rowHeight && closed.pieces == before.pieces, "nothing moved")
    }

    @Test func darkLinksKeepTheirPlace() async throws {
        let f = try await Fixture(light: false)
        let before = try f.frame(shot: "dark-before")
        f.change("m1") { $0.panes.append(AddressClient.pane("p9", "r1", "w-a", "t-b", "w1:t2:p9")) }
        let opened = try f.frame(shot: "dark-opened")
        #expect(opened.links.contains("w1:t2:p9") && opened.pieces == before.pieces)
    }

    @Test func nothingIsLookedUpAgainWhileTheAddressesStayTheSame() async throws {
        let f = try await Fixture()
        _ = try f.frame()
        let lookups = f.controller.herdrAddressLookups
        let generation = f.model.catalog.herdrAddressGeneration
        #expect(lookups == 6, "each written address once: \(lookups)")
        _ = try f.frame()
        f.change("m1") { $0.terminals[0].status = "working"; $0.panes[0].title = "renamed" }
        #expect(f.model.catalog.catalog("m1")?.panes[0].title == "renamed")
        let after = try f.frame()
        #expect(f.model.catalog.herdrAddressGeneration == generation, "the same addresses")
        #expect(f.controller.herdrAddressLookups == lookups, "no lookup again")
        #expect(after.links.count == 3)
        f.change("m2") { $0.panes.append(AddressClient.pane("pf", "r9", "w-d", "t-d", "t9x")) }
        _ = try f.frame()
        #expect(f.model.catalog.herdrAddressGeneration != generation)
        #expect(f.controller.herdrAddressLookups == lookups + 6, "a new set: the shown row's addresses again")
    }

    @Test func aClickOnAHerdrCoreAddressAsksForItsPane() async throws {
        let f = try await Fixture()
        let snap = try f.canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
        let hit = try #require(snap.scene.hitRegions.first { $0.id.hasPrefix("herdr:") && $0.label == "devbox/t2w" })
        f.controller.handleAction(id: hit.id, pointPt: .zero, modifiers: [], clickCount: 1)
        #expect(f.model.dialogs.herdrJump?.target == PaneLocation(machineId: "m2", workspaceId: "w-d", tabId: "t-d", paneId: "pd"))
    }

    /// Candidates by the loose shape: Herdr's two to four parts ending in `t…:p…`, herdr-core's `machine/t…` and a
    /// bare `t` and digit; never inside a longer word, a path, a URL or an e-mail address.
    @Test func candidatesByTheirShape() {
        func herdr(_ nodes: [ZeroKitMarkdown.InlineNode]) -> [String] {
            nodes.compactMap {
                if case .text(_, let st) = $0, case .herdr(let addr) = st.target { return addr }
                return nil
            }
        }
        for a in ["machine-a:w11:tF:p2T", "w11:tF:p2T", "tF:p2T", "text:plain", "machine-a/t2w", "t2w", "t1hg"] {
            #expect(ZeroKitMarkdown.isHerdrAddress(a), "\(a)")
            #expect(herdr(ZeroKitMarkdown.linkifyPlainText("go to \(a) now")) == [a], "plain text: \(a)")
            #expect(herdr(ZeroKitMarkdown.parseInline("see \(a).")) == [a], "Markdown text: \(a)")
            #expect(herdr(ZeroKitMarkdown.parseInline("in `\(a)`")) == [a], "a code span: \(a)")
        }
        for s in ["w1:t2", "a:b:c:t1:p2", "/usr/t2w", "src/t2w/x", "x-t2w", "user@t2w", "t2w.example", "the", "time"] {
            #expect(herdr(ZeroKitMarkdown.linkifyPlainText("go to \(s) now")).isEmpty, "plain text: \(s)")
        }
        #expect(herdr(ZeroKitMarkdown.parseInline("in `t2w and t5k`")).isEmpty, "a code span with more than one")
        let fenced = ZeroKitMarkdown.parse("```\nt2w w1:t2:p3\n```")
        #expect(fenced.allSatisfy { if case .codeBlock = $0 { return true } else { return false } }, "not in a fenced block")
    }

    /// One 20,000-word message with 200 Herdr-shaped candidates and many words starting with `t`, against 5,000
    /// panes: parsed and every candidate looked up well inside a bound a quadratic pass would miss.
    @Test func recognisingInALongMessageIsCheap() {
        var machines: [HerdrAddressMachine] = []
        var catalogs: [CatalogSnapshot] = []
        for m in 0..<20 {
            machines.append(HerdrAddressMachine(id: "m\(m)", label: "machine-\(m)", herdrName: nil))
            catalogs.append(CatalogSnapshot(machineId: "m\(m)", panes: (0..<250).map { i in
                AddressClient.pane("p\(i)", "r", "w\(i % 10)", "t\(i % 25)", i % 2 == 0 ? "w\(i % 10):t\(i % 25):p\(i)" : "t\(i)k")
            }))
        }
        let index = HerdrAddressIndex(machines: machines, catalogs: catalogs)
        var words: [String] = []
        for i in 0..<20_000 {
            switch i % 100 {
            case 0: words.append("machine-\(i % 20):w\(i % 10):t\(i % 25):p\(i % 250)")
            case 1...30: words.append(["the", "then", "this", "t\(i % 9 + 1)k", "terminal", "tab"][i % 6])
            default: words.append("word")
            }
        }
        let message = words.joined(separator: " ")
        let start = Date()
        let blocks = ZeroKitMarkdown.parse(message)
        var candidates = 0, links = 0
        for case .paragraph(let inlines) in blocks {
            for case .text(_, let st) in inlines {
                guard case .herdr(let addr)? = st.target else { continue }
                candidates += 1
                if index.names(addr, machineId: "m0", workspaceId: "w0") { links += 1 }
            }
        }
        let ms = Date().timeIntervalSince(start) * 1000
        print("[cost] recognising 20000 words, \(candidates) candidates, \(links) links: \(String(format: "%.1f", ms)) ms")
        #expect(candidates >= 200 && links > 0)
        #expect(ms < 3000, "\(ms) ms")
    }
}
#endif
