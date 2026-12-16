#if os(macOS)
import AppKit
import TerminalSession
import Testing
@testable import TerminalKit

/// A right click on a link in a Mac terminal (`LinkSurface`'s row: "docs" at 0–3, the URL at 9–29): the
/// pane's host is asked for the menu once the session answered, for the text it answered; a newer right
/// click replaces the request, a cancel drops it. Away from a link, or without a resolver, the menu is
/// asked for at once with the row's text.
@MainActor @Suite("Mac link context menu", .serialized)
struct LinkContextMenuTests {
    typealias Resolver = HostedSurfaceLinkResolveTests.Resolver

    /// The pane's host: records each menu it is asked for (its link's hit and text; whether it came with the
    /// session's resolution of that hit) and gives none (nothing pops up).
    @MainActor final class Host: NSView, TerminalMenuHost {
        var asked: [TerminalMenuLink?] = []
        var resolved: [Bool] = []

        func terminalMenu(for event: NSEvent, link: TerminalMenuLink?) -> NSMenu? {
            asked.append(link.map { TerminalMenuLink(hit: $0.hit, text: $0.text) })
            resolved.append(link?.resolution?.hit == link?.hit && link?.resolution != nil)
            return nil
        }
    }

    static let whole = "https://example.com/bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb/c.html"

    private func surface(_ resolver: Resolver?) async throws -> (LinkSurface, Host) {
        let s = try await LinkSurface()
        let host = Host(frame: s.view.frame)
        host.addSubview(s.view)
        s.view.linkResolver = resolver?.resolve
        return (s, host)
    }

    /// A right click in the middle of a cell (the view has no window: window points are its own, from its
    /// bottom left); → the link under it.
    private func rightClick(_ v: TerminalSurfaceView, _ col: Int, _ row: Int) -> TerminalLinkHit? {
        let z = v.viewSize()!
        let scale = NSScreen.main?.backingScaleFactor ?? 2
        let x = (CGFloat(col) + 0.5) * CGFloat(z.cellWidthPx) / scale, y = (CGFloat(row) + 0.5) * CGFloat(z.cellHeightPx) / scale
        let e = NSEvent.mouseEvent(with: .rightMouseDown, location: NSPoint(x: x, y: v.frame.height - y), modifierFlags: [], timestamp: 0,
                                   windowNumber: 0, context: nil, eventNumber: 0, clickCount: 1, pressure: 1)!
        let hit = v.linkUnder(e)
        v.rightMouseDown(with: e)
        return hit
    }

    /// Lets what was answered reach the view: main-actor jobs, then the run loop's blocks.
    private func settle() async {
        for _ in 0..<5 {
            await LinkSurface.drainMain()
            runBlocks()
        }
    }

    private func runBlocks() { RunLoop.main.run(until: Date().addingTimeInterval(0.02)) }

    @Test func theMenuIsAskedForOnceTheAnswerIsThereWithTheAnsweredText() async throws {
        let resolver = Resolver()
        let (s, host) = try await surface(resolver)
        defer { s.view.close() }
        let hit = try #require(rightClick(s.view, 15, 0))
        await settle()
        #expect(resolver.asked == [hit])
        #expect(host.asked.isEmpty, "no menu before the answer: \(host.asked)")
        resolver.answer(Self.whole, for: hit)
        await settle()
        #expect(host.asked == [TerminalMenuLink(hit: hit, text: Self.whole)], "\(host.asked)")
        #expect(host.resolved == [true], "built for the resolution its text came from")
    }

    @Test func aSecondRightClickBeforeTheAnswerReplacesTheFirst() async throws {
        let resolver = Resolver()
        let (s, host) = try await surface(resolver)
        defer { s.view.close() }
        let first = try #require(rightClick(s.view, 1, 0))
        let second = try #require(rightClick(s.view, 15, 0))
        await settle()
        #expect(resolver.asked == [first, second])
        resolver.answer(first.text, for: first)
        await settle()
        #expect(host.asked.isEmpty, "the older answer opens nothing: \(host.asked)")
        resolver.answer(Self.whole, for: second)
        await settle()
        #expect(host.asked == [TerminalMenuLink(hit: second, text: Self.whole)], "\(host.asked)")
    }

    /// Cancelled by the view's host (unbound, hidden) or by a click or a key press anywhere in the app.
    @Test func aCancelledWaitOpensNothing() async throws {
        let resolver = Resolver()
        let (s, host) = try await surface(resolver)
        defer { s.view.close() }
        let down = NSEvent.mouseEvent(with: .leftMouseDown, location: NSPoint(x: 5, y: 5), modifierFlags: [], timestamp: 0, windowNumber: 0,
                                      context: nil, eventNumber: 0, clickCount: 1, pressure: 1)!
        let key = NSEvent.keyEvent(with: .keyDown, location: .zero, modifierFlags: [], timestamp: 0, windowNumber: 0, context: nil,
                                   characters: "a", charactersIgnoringModifiers: "a", isARepeat: false, keyCode: 0)!
        let cancels: [(String, () -> Void)] = [
            ("the host", { s.view.cancelLinkMenu() }),
            ("a left click", { NSApplication.shared.sendEvent(down) }),
            ("a key press", { NSApplication.shared.sendEvent(key) }),
        ]
        for (name, cancel) in cancels {
            let hit = try #require(rightClick(s.view, 15, 0))
            await settle()
            cancel()
            resolver.answer(Self.whole, for: hit)
            await settle()
            #expect(host.asked.isEmpty, "\(name): \(host.asked)")
        }
    }

    /// Hiding or unbinding the hosted surface cancels the wait.
    @Test func hidingOrUnbindingTheSurfaceCancels() async throws {
        let resolver = Resolver()
        let s = HostedSurface(terminalId: "x1", mode: .rendered, runtime: try GhosttyRuntime(configText: GhosttyRuntime.defaultConfig))
        defer { s.close() }
        s.view.setFrameSize(NSSize(width: 1600, height: 400))
        s.pinGrid(cols: LinkSurface.cols, rows: LinkSurface.rows)
        await withCheckedContinuation { c in s.view.feed(Data(LinkSurface.row.utf8)) { @Sendable in c.resume() } }
        let host = Host(frame: s.view.frame)
        host.addSubview(s.view)
        s.setLinkResolver(resolver.resolve)

        let hidden = try #require(rightClick(s.view, 15, 0))
        await settle()
        s.setHidden(true)
        resolver.answer(Self.whole, for: hidden)
        await settle()
        #expect(host.asked.isEmpty, "hidden: \(host.asked)")

        s.setHidden(false)
        let unbound = try #require(rightClick(s.view, 15, 0))
        await settle()
        s.unbind()
        resolver.answer(Self.whole, for: unbound)
        await settle()
        #expect(host.asked.isEmpty, "unbound: \(host.asked)")
    }

    @Test func withoutAResolverOrAwayFromALinkTheMenuIsAskedForAtOnce() async throws {
        let (s, host) = try await surface(nil)
        defer { s.view.close() }
        let hit = try #require(rightClick(s.view, 15, 0))
        #expect(host.asked == [TerminalMenuLink(hit: hit, text: hit.text)], "no session to ask: \(host.asked)")
        let resolver = Resolver()
        s.view.linkResolver = resolver.resolve
        #expect(rightClick(s.view, 10, 3) == nil)
        #expect(host.asked.count == 2 && host.asked.last == .some(nil) && resolver.asked.isEmpty, "\(host.asked)")
    }
}
#endif
