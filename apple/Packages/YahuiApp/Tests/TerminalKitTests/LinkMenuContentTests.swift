#if os(macOS)
import TerminalSession
import Testing
@testable import TerminalKit

/// A touch link menu shows nothing of its link before the link's one resolution arrived: known at once, the link's
/// own menu; on its way, a deferred element whose provider completes once, with the resolved link, when it arrives.
@MainActor @Suite("Touch link menu content")
struct LinkMenuContentTests {
    typealias Resolver = HostedSurfaceLinkResolveTests.Resolver

    static let hit = TerminalLinkHit(text: "https://example.com/aaaa", osc8: false, start: ViewportCell(col: 16, row: 2),
                                     end: ViewportCell(col: 39, row: 2))
    static let whole = "https://example.com/aaaaaaaa/b.html"

    @Test func withoutAResolverTheRowsTextAtOnce() {
        #expect(LinkMenuContent(Self.hit, resolver: nil) == .now(TerminalMenuLink(hit: Self.hit, text: Self.hit.text)))
    }

    @Test func aResolutionKnownAtOnceIsTheMenuAtOnce() {
        let r = Resolver()
        r.atOnce = [Self.hit.text]
        let content = LinkMenuContent(Self.hit, resolver: r.resolve)
        #expect(content == .now(TerminalMenuLink(hit: Self.hit, text: Self.hit.text, resolution: r.given.first)) && r.asked == [Self.hit])
    }

    @Test func aResolutionOnItsWayCompletesTheDeferredElementOnceItArrives() async throws {
        let r = Resolver()
        let content = LinkMenuContent(Self.hit, resolver: r.resolve)
        let resolution = try #require(r.given.first)
        #expect(content == .later(resolution), "nothing of the link yet")
        guard case .later(let pending) = content else { return }
        var completed: [TerminalMenuLink] = []
        LinkMenuContent.provide(pending) { completed.append($0) }
        for _ in 0..<20 { await Task.yield() }
        #expect(completed.isEmpty, "the loading row until the answer")
        r.answer(Self.whole, for: Self.hit)
        let deadline = ContinuousClock.now + .seconds(10)
        while completed.isEmpty, ContinuousClock.now < deadline { try? await Task.sleep(for: .milliseconds(2)) }
        for _ in 0..<20 { await Task.yield() }
        #expect(completed == [TerminalMenuLink(hit: Self.hit, text: Self.whole, resolution: resolution)], "\(completed)")
        #expect(r.asked == [Self.hit], "one resolution")
    }
}
#endif
