#if os(macOS)
import AppKit
import TerminalSession
import Testing
@testable import TerminalKit

/// The pill of the hovered link shows what opening it would open, and nothing of it before the link's one
/// resolution arrived: at once when that reads nothing, else its session's answer for the link at the pointer (a
/// plain link the terminal wrapped is its whole text), while the hover is still that one. A surface without a session
/// asks nothing and shows the row's text. An action on a link goes to the session with its resolution and the text
/// shown for it (nothing, while the pill waits), once that resolution arrived.
@MainActor @Suite("Hosted surface link resolve", .serialized)
struct HostedSurfaceLinkResolveTests {
    /// One ask of the resolver: answered when the test says so.
    @MainActor final class Ask {
        let hit: TerminalLinkHit
        private var text: String?
        private var continuation: CheckedContinuation<String, Never>?
        private(set) var isAnswered = false

        init(_ hit: TerminalLinkHit) { self.hit = hit }

        func answer(_ t: String) {
            isAnswered = true
            if let c = continuation {
                continuation = nil
                c.resume(returning: t)
            } else {
                text = t
            }
        }

        func wait() async -> String {
            if let text { return text }
            return await withCheckedContinuation { continuation = $0 }
        }
    }

    /// A session's resolver that answers each ask when the test says so (or at once for the texts in `atOnce`, as
    /// for a link that needs no reads), and records the asks and the resolutions it gave.
    @MainActor final class Resolver {
        private(set) var asked: [TerminalLinkHit] = []
        private(set) var given: [TerminalLinkResolution] = []
        /// Answers returned to the surface so far.
        private(set) var answered = 0
        var atOnce: Set<String> = []
        private var waiting: [Ask] = []

        var resolve: TerminalLinkResolver {
            { [self] hit in
                asked.append(hit)
                let r: TerminalLinkResolution
                if atOnce.contains(hit.text) {
                    r = TerminalLinkResolution(hit: hit, text: hit.text)
                } else {
                    let ask = Ask(hit)
                    waiting.append(ask)
                    r = TerminalLinkResolution(hit: hit, later: Task { @MainActor in
                        let text = await ask.wait()
                        self.answered += 1
                        return text
                    })
                }
                given.append(r)
                return r
            }
        }

        /// Answers the oldest ask for `hit` not answered yet with `text`.
        func answer(_ text: String, for hit: TerminalLinkHit) {
            guard let ask = waiting.first(where: { $0.hit == hit && !$0.isAnswered }) else {
                Issue.record("no ask for \(hit.text)")
                return
            }
            ask.answer(text)
        }
    }

    // see https://ex.com/a|     (row 0: the link ends at the last column)
    // aaa/b.html ok             (row 1: the link starts at column 0)
    static let frame = "\u{1b}[2J\u{1b}[1;1Hsee https://ex.com/a\u{1b}[2;1Haaa/b.html ok"
    static let first = TerminalLinkHit(text: "https://ex.com/a", osc8: false, start: ViewportCell(col: 4, row: 0),
                                       end: ViewportCell(col: 19, row: 0))
    static let second = TerminalLinkHit(text: "aaa/b.html", osc8: false, start: ViewportCell(col: 0, row: 1),
                                        end: ViewportCell(col: 9, row: 1))
    static let whole = "https://ex.com/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/end.html"

    /// A rendered session's surface on a 20 × 4 grid showing `frame`.
    private func surface() async throws -> HostedSurface {
        let s = HostedSurface(terminalId: "x1", mode: .rendered, runtime: try GhosttyRuntime(configText: GhosttyRuntime.defaultConfig))
        s.view.setFrameSize(NSSize(width: 1600, height: 400))
        s.pinGrid(cols: 20, rows: 4)
        await withCheckedContinuation { c in s.view.feed(Data(Self.frame.utf8)) { @Sendable in c.resume() } }
        return s
    }

    /// The middle of a cell, in the view's own points from its bottom left (it has no window: window points are its own).
    private func at(_ s: HostedSurface, _ col: Int, _ row: Int) -> NSPoint {
        let z = s.view.viewSize()!
        let scale = NSScreen.main?.backingScaleFactor ?? 2
        let x = (CGFloat(col) + 0.5) * CGFloat(z.cellWidthPx) / scale, y = (CGFloat(row) + 0.5) * CGFloat(z.cellHeightPx) / scale
        return NSPoint(x: x, y: s.view.frame.height - y)
    }

    /// A ⌘-click on a cell: the press and the release, as the view gets them.
    private func commandClick(_ s: HostedSurface, _ col: Int, _ row: Int) async {
        for type in [NSEvent.EventType.leftMouseDown, .leftMouseUp] {
            let e = NSEvent.mouseEvent(with: type, location: at(s, col, row), modifierFlags: .command, timestamp: 0, windowNumber: 0,
                                       context: nil, eventNumber: 0, clickCount: 1, pressure: 1)!
            if type == .leftMouseDown { s.view.mouseDown(with: e) } else { s.view.mouseUp(with: e) }
        }
        await LinkSurface.drainMain()
    }

    /// The pointer moved to the middle of a cell with ⌘ held, and Ghostty's report delivered.
    private func move(_ s: HostedSurface, _ col: Int, _ row: Int) async {
        let e = NSEvent.mouseEvent(with: .mouseMoved, location: at(s, col, row), modifierFlags: .command,
                                   timestamp: 0, windowNumber: 0, context: nil, eventNumber: 0, clickCount: 1, pressure: 1)!
        s.view.mouseMoved(with: e)
        await LinkSurface.drainMain()
    }

    private func until(_ cond: () -> Bool, sourceLocation: SourceLocation = #_sourceLocation) async {
        let deadline = ContinuousClock.now + .seconds(10)
        while ContinuousClock.now < deadline {
            if cond() { return }
            await Task.yield()
            try? await Task.sleep(for: .milliseconds(2))
        }
        if !cond() { Issue.record("timed out waiting for the condition", sourceLocation: sourceLocation) }
    }

    /// Both links touch a row's edge (they may go on on another row): the pill shows nothing of either until its
    /// resolution arrived, then exactly the answer, which is the row's text when the session found nothing more.
    @Test func aLinkThatNeedsTheReadsShowsNothingUntilItsResolution() async throws {
        let s = try await surface()
        defer { s.close() }
        let r = Resolver()
        s.setLinkResolver(r.resolve)
        await move(s, 12, 0)
        #expect(r.asked == [Self.first], "the link at the pointer is resolved")
        #expect(s.linkHover.text == nil, "no pill before the answer, not the row's text")
        for _ in 0..<20 { await Task.yield() }
        #expect(s.linkHover.text == nil)
        r.answer(Self.whole, for: Self.first)
        await until { s.linkHover.text == Self.whole }

        // Along the same link: the same report; the pill keeps the whole link and nothing is asked again.
        await move(s, 16, 0)
        await move(s, 19, 0)
        #expect(s.linkHover.text == Self.whole && r.asked.count == 1)

        // An answer that is the row's text is shown as it is, once it came.
        await move(s, 2, 1)
        #expect(r.asked.count == 2 && s.linkHover.text == nil)
        r.answer(Self.second.text, for: Self.second)
        await until { s.linkHover.text == Self.second.text }
    }

    /// A link whose resolution reads nothing (an OSC 8 hyperlink, a plain link away from the row's edges) shows at once.
    @Test func aLinkKnownAtOnceShowsAtOnce() async throws {
        let s = try await surface()
        defer { s.close() }
        let r = Resolver()
        r.atOnce = [Self.first.text]
        s.setLinkResolver(r.resolve)
        await move(s, 12, 0)
        #expect(s.linkHover.text == Self.first.text && r.asked == [Self.first])
    }

    @Test func anAnswerAfterTheHoverEndedOrChangedChangesNothing() async throws {
        let s = try await surface()
        defer { s.close() }
        let r = Resolver()
        s.setLinkResolver(r.resolve)

        // The pointer leaves the link (a blank cell) before the answer.
        await move(s, 12, 0)
        #expect(r.asked.count == 1)
        await move(s, 12, 3)
        #expect(s.linkHover.text == nil)
        r.answer(Self.whole, for: Self.first)
        await until { r.answered == 1 }
        await LinkSurface.drainMain()
        #expect(s.linkHover.text == nil, "ended")

        // The pointer goes on to another link before the answer: the other link's own answer still counts.
        await move(s, 12, 0)
        #expect(r.asked.count == 2)
        await move(s, 2, 1)
        #expect(r.asked.count == 3 && s.linkHover.text == nil)
        r.answer(Self.whole, for: Self.first)
        await until { r.answered == 2 }
        await LinkSurface.drainMain()
        #expect(s.linkHover.text == nil, "changed")
        r.answer("https://ex.com/aaa/b.html", for: Self.second)
        await until { s.linkHover.text == "https://ex.com/aaa/b.html" }

        // ⌘ released before the answer.
        await move(s, 12, 0)
        #expect(r.asked.count == 4)
        s.view.flagsChanged(with: NSEvent.keyEvent(with: .flagsChanged, location: .zero, modifierFlags: [], timestamp: 0, windowNumber: 0,
                                                   context: nil, characters: "", charactersIgnoringModifiers: "", isARepeat: false,
                                                   keyCode: 0x37)!)
        await LinkSurface.drainMain()
        #expect(s.linkHover.text == nil)
        r.answer(Self.whole, for: Self.first)
        await until { r.answered == 4 }
        await LinkSurface.drainMain()
        #expect(s.linkHover.text == nil, "⌘ released")

        // The surface hidden before the answer (Ghostty ignores a move to its last place: another cell of the link).
        await move(s, 14, 0)
        #expect(r.asked.count == 5)
        s.setHidden(true)
        #expect(s.linkHover.text == nil)
        r.answer(Self.whole, for: Self.first)
        await until { r.answered == 5 }
        await LinkSurface.drainMain()
        #expect(s.linkHover.text == nil, "hidden")
        s.setHidden(false)
    }

    /// A session's link handler: records what each action on a link was given, and answers `acted` (default: it went).
    @MainActor final class Session {
        private(set) var got: [(hit: TerminalLinkHit, resolution: TerminalLinkResolution?, shown: String?, intent: LinkIntent)] = []
        var acted = true
        var handler: TerminalLinkHandler {
            { [self] hit, resolution, shown, intent in
                got.append((hit, resolution, shown, intent))
                return acted
            }
        }
    }

    /// A ⌘-click on a link whose resolution is on its way: the pill never showed the row's text, and the click goes to
    /// the session once the answer arrived, with the hover's resolution (asked once) and nothing shown. A second click
    /// before the answer replaces the first; the pointer leaving the link does not drop it.
    @Test func aCommandClickBeforeTheAnswerWaitsForItsResolution() async throws {
        let s = try await surface()
        defer { s.close() }
        let r = Resolver(), session = Session()
        s.setLinkResolver(r.resolve)
        s.setLinkHandler(session.handler)
        await move(s, 12, 0)
        #expect(s.linkHover.text == nil)
        await commandClick(s, 12, 0)
        await commandClick(s, 14, 0)
        await move(s, 12, 3)
        for _ in 0..<20 { await Task.yield() }
        #expect(session.got.isEmpty, "nothing before the answer")
        #expect(s.linkHover.text == nil, "no pill with the row's text")
        r.answer(Self.whole, for: Self.first)
        await until { session.got.count == 1 }
        for _ in 0..<20 { await Task.yield() }
        let got = try #require(session.got.first)
        #expect(session.got.count == 1, "the second click replaced the first")
        #expect(got.hit == Self.first && got.shown == nil && got.intent == .open)
        #expect(got.resolution == r.given.first && r.asked == [Self.first], "the hover's one resolution")
    }

    /// A click waiting for its link's resolution goes nowhere once the view lost its session or was hidden.
    @Test func aWaitingClickEndsWithTheView() async throws {
        let s = try await surface()
        defer { s.close() }
        let r = Resolver(), session = Session()
        s.setLinkResolver(r.resolve)
        s.setLinkHandler(session.handler)
        await move(s, 12, 0)
        await commandClick(s, 12, 0)
        s.setHidden(true)
        r.answer(Self.whole, for: Self.first)
        await until { r.answered == 1 }
        for _ in 0..<20 { await Task.yield() }
        #expect(session.got.isEmpty, "hidden")
        s.setHidden(false)
    }

    /// A ⌘-click goes to the session with the hover's resolution and the text the pill shows for it (its answer); a
    /// menu's action with the menu's link; a click on a link the pill is not on with neither.
    @Test func anActionCarriesTheResolutionAndTheTextShown() async throws {
        let s = try await surface()
        defer { s.close() }
        let r = Resolver(), session = Session()
        s.setLinkResolver(r.resolve)
        s.setLinkHandler(session.handler)
        await move(s, 12, 0)
        r.answer(Self.whole, for: Self.first)
        await until { s.linkHover.text == Self.whole }

        s.view.onLink?(Self.first, nil, .open)
        await until { session.got.count == 1 }
        #expect(session.got.last?.shown == Self.whole && session.got.last?.intent == .open, "the pill's text")
        #expect(session.got.last?.resolution == r.given.first, "the pill's resolution")
        let menu = TerminalMenuLink(hit: Self.first, text: "https://ex.com/menu", resolution: TerminalLinkResolution(hit: Self.first, text: "https://ex.com/menu"))
        s.view.onLink?(Self.first, menu, .copy)
        await until { session.got.count == 2 }
        #expect(session.got.last?.shown == "https://ex.com/menu" && session.got.last?.resolution == menu.resolution
                && session.got.last?.intent == .copy, "the menu's link")
        s.view.onLink?(Self.second, nil, .open)
        await until { session.got.count == 3 }
        #expect(session.got.last?.shown == nil && session.got.last?.resolution == nil, "the pill is on another link")
        #expect(s.linkHover.text == Self.whole && r.asked.count == 1)
    }

    /// The session refused the action (the cells under the link changed since it was taken): the pill shows the link
    /// at the pointer afresh: a new resolution, nothing shown until it arrived.
    @Test func aRefusedActionShowsTheHoveredLinkAfresh() async throws {
        let s = try await surface()
        defer { s.close() }
        let r = Resolver(), session = Session()
        s.setLinkResolver(r.resolve)
        s.setLinkHandler(session.handler)
        await move(s, 12, 0)
        r.answer(Self.whole, for: Self.first)
        await until { s.linkHover.text == Self.whole }

        session.acted = false
        s.view.onLink?(Self.first, nil, .open)
        await until { session.got.count == 1 }
        await until { r.asked.count == 2 }
        #expect(s.linkHover.text == nil, "nothing until the new resolution")
        r.answer("https://ex.com/other", for: Self.first)
        await until { s.linkHover.text == "https://ex.com/other" }
    }

    /// The text a surface draws in its cells (what the session compares before acting on a link) is the frame's: the
    /// hit's cells and, for a link joined across rows, the characters of the rows around it.
    @Test func theSurfaceTellsTheTextDrawnUnderALink() async throws {
        let s = try await surface()
        defer { s.close() }
        #expect(s.drawnText(from: Self.first.start, to: Self.first.end) == Self.first.text)
        #expect(s.drawnText(from: Self.second.start, to: Self.second.end) == Self.second.text)
        let joined = WrappedLink.Joined(head: Self.first.text, link: Self.second.text)
        let before = WrappedLink.cells(joined, hit: Self.second, cols: 20, rows: 4) { s.drawnText(from: $0, to: $1) }
        #expect(before == [Self.second.text, Self.first.text])
        await withCheckedContinuation { c in s.view.feed(Data("\u{1b}[1;5Hhttps://ex.com/b".utf8)) { @Sendable in c.resume() } }
        let after = WrappedLink.cells(joined, hit: Self.second, cols: 20, rows: 4) { s.drawnText(from: $0, to: $1) }
        #expect(after == [Self.second.text, "https://ex.com/b"])
    }

    @Test func aSurfaceWithoutASessionAsksNothing() async throws {
        let s = try await surface()
        defer { s.close() }
        let r = Resolver()
        await move(s, 12, 0)
        #expect(s.linkHover.text == Self.first.text)

        s.setLinkResolver(r.resolve)
        s.unbind()
        #expect(s.view.linkResolver == nil, "no session: no resolver")
        await move(s, 12, 3)
        await move(s, 12, 0)
        #expect(s.linkHover.text == Self.first.text)
        for _ in 0..<20 { await Task.yield() }
        #expect(r.asked.isEmpty)
    }
}
#endif
