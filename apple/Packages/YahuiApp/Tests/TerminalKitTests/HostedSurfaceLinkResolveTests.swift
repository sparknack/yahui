#if os(macOS)
import AppKit
import TerminalSession
import Testing
@testable import TerminalKit

/// The pill of the hovered link shows what opening it would open: the row's text at once, then its session's answer
/// for the link at the pointer (a plain link the terminal wrapped is its whole text), while the hover is still that
/// one. A surface without a session asks nothing.
@MainActor @Suite("Hosted surface link resolve", .serialized)
struct HostedSurfaceLinkResolveTests {
    /// A session's resolver that answers each ask when the test says so, and records the asks.
    @MainActor final class Resolver {
        private(set) var asked: [TerminalLinkHit] = []
        /// Answers returned to the surface so far.
        private(set) var answered = 0
        private var waiting: [(hit: TerminalLinkHit, continuation: CheckedContinuation<String, Never>)] = []

        var resolve: TerminalLinkResolver {
            { [self] hit in
                let text = await withCheckedContinuation { c in
                    asked.append(hit)
                    waiting.append((hit, c))
                }
                answered += 1
                return text
            }
        }

        /// Answers the oldest ask for `hit` with `text`.
        func answer(_ text: String, for hit: TerminalLinkHit) {
            guard let i = waiting.firstIndex(where: { $0.hit == hit }) else {
                Issue.record("no ask for \(hit.text)")
                return
            }
            waiting.remove(at: i).continuation.resume(returning: text)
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

    /// The pointer moved to the middle of a cell with ⌘ held, and Ghostty's report delivered.
    private func move(_ s: HostedSurface, _ col: Int, _ row: Int) async {
        let z = s.view.viewSize()!
        let scale = NSScreen.main?.backingScaleFactor ?? 2
        let x = (CGFloat(col) + 0.5) * CGFloat(z.cellWidthPx) / scale, y = (CGFloat(row) + 0.5) * CGFloat(z.cellHeightPx) / scale
        // The view has no window: window points are its own, from its bottom left.
        let e = NSEvent.mouseEvent(with: .mouseMoved, location: NSPoint(x: x, y: s.view.frame.height - y), modifierFlags: .command,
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

    @Test func theRowsTextShowsAtOnceThenTheResolvedLink() async throws {
        let s = try await surface()
        defer { s.close() }
        let r = Resolver()
        s.setLinkResolver(r.resolve)
        await move(s, 12, 0)
        #expect(s.linkHover.text == Self.first.text, "the row's text at once")
        await until { r.asked.count == 1 }
        #expect(r.asked == [Self.first], "the link at the pointer is resolved")
        r.answer(Self.whole, for: Self.first)
        await until { r.answered == 1 }
        #expect(s.linkHover.text == Self.whole)

        // Along the same link: the same report; the pill keeps the whole link and nothing is asked again.
        await move(s, 16, 0)
        await move(s, 19, 0)
        #expect(s.linkHover.text == Self.whole && r.asked.count == 1)

        // An answer that is the row's text changes nothing.
        await move(s, 2, 1)
        await until { r.asked.count == 2 }
        r.answer(Self.second.text, for: Self.second)
        await until { r.answered == 2 }
        #expect(s.linkHover.text == Self.second.text)
    }

    @Test func anAnswerAfterTheHoverEndedOrChangedChangesNothing() async throws {
        let s = try await surface()
        defer { s.close() }
        let r = Resolver()
        s.setLinkResolver(r.resolve)

        // The pointer leaves the link (a blank cell) before the answer.
        await move(s, 12, 0)
        await until { r.asked.count == 1 }
        await move(s, 12, 3)
        #expect(s.linkHover.text == nil)
        r.answer(Self.whole, for: Self.first)
        await until { r.answered == 1 }
        #expect(s.linkHover.text == nil, "ended")

        // The pointer goes on to another link before the answer: the other link's own answer still counts.
        await move(s, 12, 0)
        await until { r.asked.count == 2 }
        await move(s, 2, 1)
        await until { r.asked.count == 3 }
        #expect(s.linkHover.text == Self.second.text)
        r.answer(Self.whole, for: Self.first)
        await until { r.answered == 2 }
        #expect(s.linkHover.text == Self.second.text, "changed")
        r.answer("https://ex.com/aaa/b.html", for: Self.second)
        await until { r.answered == 3 }
        #expect(s.linkHover.text == "https://ex.com/aaa/b.html")

        // ⌘ released before the answer.
        await move(s, 12, 0)
        await until { r.asked.count == 4 }
        s.view.flagsChanged(with: NSEvent.keyEvent(with: .flagsChanged, location: .zero, modifierFlags: [], timestamp: 0, windowNumber: 0,
                                                   context: nil, characters: "", charactersIgnoringModifiers: "", isARepeat: false,
                                                   keyCode: 0x37)!)
        await LinkSurface.drainMain()
        #expect(s.linkHover.text == nil)
        r.answer(Self.whole, for: Self.first)
        await until { r.answered == 4 }
        #expect(s.linkHover.text == nil, "⌘ released")

        // The surface hidden before the answer (Ghostty ignores a move to its last place: another cell of the link).
        await move(s, 14, 0)
        await until { r.asked.count == 5 }
        s.setHidden(true)
        #expect(s.linkHover.text == nil)
        r.answer(Self.whole, for: Self.first)
        await until { r.answered == 5 }
        #expect(s.linkHover.text == nil, "hidden")
        s.setHidden(false)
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
