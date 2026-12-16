#if os(macOS)
import AppKit
import AppState
import Foundation
import TerminalKit
import TerminalSession
import Testing
@testable import PaneLayout

/// A right-click on a link in a terminal: the link's items first, by its target, then a separator
/// and the pane's menu as it is without a link. Copy and the open item go to the view; Copy
/// Forwarded Address and Stop Forwarding to the forwards.
@Suite("Pane menu over a link", .serialized) @MainActor
struct PaneLinkMenuTests {
    /// A loopback link of any machine but this one forwards (remote port 3000).
    final class Forwards: ForwardAPI, @unchecked Sendable {
        var result: LinkOpen = .asIs("x")
        var stopped: [String] = []
        /// The URLs opened through `openLink` (Copy Forwarded Address among them).
        var opened: [String] = []
        func linkPlan(url: String, machineIsLocal: Bool) -> LinkPlan {
            let fwd = !machineIsLocal && url.contains("localhost")
            return LinkPlan(forward: fwd, remotePort: fwd ? 3000 : nil, url: url)
        }
        func linkRewrite(url: String, localPort: UInt16) -> String? { nil }
        func openLink(machineId: String, url: String, machineIsLocal: Bool) async throws -> LinkOpen {
            opened.append(url)
            return result
        }
        func forwardOpen(machineId: String, remotePort: UInt16) async throws -> ForwardInfo { throw FilesError(code: "x") }
        func forwardList() -> [ForwardInfo] { [] }
        func forwardStop(id: String) -> Bool { stopped.append(id); return true }
        func forwardEvents() -> (any ForwardFeedHandle)? { nil }
    }

    @MainActor final class Sent { var intents: [LinkIntent] = [] }

    /// A link whose row shows `row` (default: all of `text`) and which its session resolved to `text`.
    private func link(_ text: String, row: String? = nil, _ sent: Sent = Sent()) -> PaneMenuLink {
        PaneMenuLink(hit: TerminalLinkHit(text: row ?? text, osc8: false, start: ViewportCell(col: 2, row: 1),
                                          end: ViewportCell(col: 9, row: 1)), text: text) { sent.intents.append($0) }
    }

    /// Identifiers without the `yahui.pane.` prefix; "-" for a separator.
    private func ids(_ items: [NSMenuItem]) -> [String] {
        items.map { $0.isSeparatorItem ? "-" : String(($0.identifier?.rawValue ?? "").dropFirst("yahui.pane.".count)) }
    }

    private func run(_ item: NSMenuItem?) {
        guard let item, let action = item.action else { Issue.record("no item"); return }
        NSApplication.shared.sendAction(action, to: item.target, from: item)
    }

    private func model() -> (AppModel, Forwards) {
        let m = AppModel(storage: MemoryStorage())
        let f = Forwards()
        m.forwards.apiOverride = f
        return (m, f)
    }

    @Test func theLinksItemsComeFirstByTarget() async {
        let (m, f) = model()
        let plain = ids(PaneContextMenu.items(model: m, machineId: "box", paneId: "p1"))
        #expect(plain.first == "copy-herdr-address" && !plain.contains("copy-link-address"), "\(plain)")
        let cases: [(String, [String])] = [
            ("https://example.com/a", ["copy-link-address", "open-link"]),
            ("mailto:a@example.com", ["copy-link-address", "open-link"]),
            ("./x/y.rs:3", ["copy-link-address", "open-file"]),
            ("http://localhost:3000/x", ["copy-link-address", "open-through-forward", "copy-forwarded-address"]),
            ("ssh://example", ["copy-link-address"]),
        ]
        for (text, want) in cases {
            let got = ids(PaneContextMenu.items(model: m, machineId: "box", paneId: "p1", link: link(text)))
            #expect(got == want + ["-"] + plain, "\(text): \(got)")
        }
        // With the link's forward made: Stop Forwarding after Copy Forwarded Address.
        f.result = .forwarded("http://localhost:3001/x", ForwardInfo(id: "f1", machineId: "box", remotePort: 3000, localPort: 3001,
                                                                     localUrl: "http://localhost:3001", state: .active))
        _ = await m.forwards.open("http://localhost:3000/x", machineId: "box")
        let items = PaneContextMenu.items(model: m, machineId: "box", paneId: "p1", link: link("http://localhost:3000/x"))
        #expect(ids(items) == ["copy-link-address", "open-through-forward", "copy-forwarded-address", "stop-forwarding", "-"] + plain)
        #expect(items.prefix(4).map { $0.title } == ["Copy Link Address", "Open Through Forward", "Copy Forwarded Address", "Stop Forwarding"])
        #expect(items.prefix(4).allSatisfy { $0.isEnabled })
    }

    @Test func copyAndOpenGoToTheViewTheForwardItemsToTheForwards() async {
        let (m, f) = model()
        let sent = Sent()
        let web = PaneContextMenu.items(model: m, machineId: "box", paneId: "p1", link: link("https://example.com/a", sent))
        run(web.first { $0.identifier?.rawValue == "yahui.pane.copy-link-address" })
        run(web.first { $0.identifier?.rawValue == "yahui.pane.open-link" })
        #expect(sent.intents == [.copy, .open])

        let pasteboard = "local.yahui.test.pane-link-menu.\(ProcessInfo.processInfo.processIdentifier)"
        defer { NSPasteboard(name: NSPasteboard.Name(pasteboard)).releaseGlobally() }
        await YahuiPasteboard.$scoped.withValue(pasteboard) {
            f.result = .forwarded("http://localhost:3001/x", ForwardInfo(id: "f1", machineId: "box", remotePort: 3000, localPort: 3001,
                                                                         localUrl: "http://localhost:3001", state: .active))
            let fwdSent = Sent()
            let fwd = PaneContextMenu.items(model: m, machineId: "box", paneId: "p1", link: link("http://localhost:3000/x", fwdSent))
            run(fwd.first { $0.identifier?.rawValue == "yahui.pane.copy-forwarded-address" })
            let board = NSPasteboard(name: NSPasteboard.Name(pasteboard))
            let deadline = ContinuousClock.now + .seconds(10)
            while board.string(forType: .string) == nil, ContinuousClock.now < deadline { try? await Task.sleep(for: .milliseconds(10)) }
            #expect(board.string(forType: .string) == "http://localhost:3001/x")
            #expect(fwdSent.intents.isEmpty, "the forward's own address, not the view's copy")

            let again = PaneContextMenu.items(model: m, machineId: "box", paneId: "p1", link: link("http://localhost:3000/x"))
            run(again.first { $0.identifier?.rawValue == "yahui.pane.stop-forwarding" })
            #expect(f.stopped == ["f1"] && m.forwards.forwards.isEmpty)
        }
    }

    /// What a terminal's session was given for each action on a link, and the menu its container was asked for.
    @MainActor final class Terminal {
        var shown: [(text: String, intent: LinkIntent)] = []
        var menuLink: PaneMenuLink?
    }

    /// A terminal's right-click menu, built for its link as resolved (the whole URL, its row showing only a part): Copy
    /// and Open go to the terminal's session with the menu's text, never the row's.
    @Test func aTerminalsMenuActsOnItsText() async throws {
        let registry = SurfaceRegistry(runtime: try GhosttyRuntime(configText: GhosttyRuntime.defaultConfig))
        let surface = try #require(registry.factory("x1", .rendered) { _ in } as? HostedSurface)
        defer { surface.close() }
        let t = Terminal()
        surface.setLinkHandler { _, _, shown, intent in
            t.shown.append((shown ?? "nothing shown", intent))
            return true
        }
        let container = SurfaceContainerView(frame: NSRect(x: 0, y: 0, width: 400, height: 300))
        container.host(surface)
        container.contextMenu = { link in
            t.menuLink = link
            return NSMenu()
        }
        let whole = "https://example.com/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/b/c.html"
        let hit = TerminalLinkHit(text: "aaaaaaaaaa/b/c.html", osc8: false, start: ViewportCell(col: 0, row: 1), end: ViewportCell(col: 18, row: 1))
        let e = NSEvent.mouseEvent(with: .rightMouseDown, location: .zero, modifierFlags: [], timestamp: 0, windowNumber: 0, context: nil,
                                   eventNumber: 0, clickCount: 1, pressure: 1)!
        _ = container.terminalMenu(for: e, link: TerminalMenuLink(hit: hit, text: whole))
        let link = try #require(t.menuLink)
        #expect(link.text == whole)
        link.send(.copy)
        link.send(.open)
        let deadline = ContinuousClock.now + .seconds(10)
        while t.shown.count < 2, ContinuousClock.now < deadline { try? await Task.sleep(for: .milliseconds(5)) }
        #expect(t.shown.map { $0.text } == [whole, whole] && t.shown.map { $0.intent } == [.copy, .open], "\(t.shown)")
    }

    /// The second row of a wrapped URL reads as a path; its session resolved it to the whole URL: the
    /// items are the URL's, and the pane's items below are the same as without a link.
    @Test func theItemsAreThoseOfTheResolvedText() {
        let (m, _) = model()
        let plain = ids(PaneContextMenu.items(model: m, machineId: "box", paneId: "p1"))
        let items = PaneContextMenu.items(model: m, machineId: "box", paneId: "p1",
                                          link: link("https://example.com/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/b/c.html", row: "aaaaaaaaaa/b/c.html"))
        #expect(ids(items) == ["copy-link-address", "open-link", "-"] + plain, "\(ids(items))")
        #expect(items.prefix(2).map { $0.title } == ["Copy Link Address", "Open Link"])
    }

    /// A wrapped localhost URL whose forward exists: Copy Forwarded Address asks for the resolved URL, not the row's part.
    @Test func copyForwardedAddressUsesTheResolvedText() async {
        let (m, f) = model()
        let pasteboard = "local.yahui.test.pane-link-menu-joined.\(ProcessInfo.processInfo.processIdentifier)"
        defer { NSPasteboard(name: NSPasteboard.Name(pasteboard)).releaseGlobally() }
        await YahuiPasteboard.$scoped.withValue(pasteboard) {
            let whole = "http://localhost:3000/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/b/c.html"
            f.result = .forwarded("http://localhost:3001/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/b/c.html",
                                  ForwardInfo(id: "f1", machineId: "box", remotePort: 3000, localPort: 3001, localUrl: "http://localhost:3001",
                                              state: .active))
            _ = await m.forwards.open("http://localhost:3000/x", machineId: "box")
            f.opened = []
            let items = PaneContextMenu.items(model: m, machineId: "box", paneId: "p1", link: link(whole, row: "http://localhost:3000/aaaaaaaa"))
            #expect(ids(items).prefix(4) == ["copy-link-address", "open-through-forward", "copy-forwarded-address", "stop-forwarding"])
            run(items.first { $0.identifier?.rawValue == "yahui.pane.copy-forwarded-address" })
            let board = NSPasteboard(name: NSPasteboard.Name(pasteboard))
            let deadline = ContinuousClock.now + .seconds(10)
            while board.string(forType: .string) == nil, ContinuousClock.now < deadline { try? await Task.sleep(for: .milliseconds(10)) }
            #expect(f.opened == [whole], "\(f.opened)")
            #expect(board.string(forType: .string) == "http://localhost:3001/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/b/c.html")
        }
    }
}
#endif
