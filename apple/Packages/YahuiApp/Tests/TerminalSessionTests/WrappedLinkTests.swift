import AppState
import Foundation
import Testing
@testable import TerminalSession

/// A plain link a rendered view matched on one row, joined with the rest of its terminal line
/// (rows written by hand, 20 columns, the frame at terminal row 100, revision 7).
@Suite("Wrapped links")
struct WrappedLinkTests {
    static let frame = TerminalFrameFacts(topRow: 100, contentRevision: 7)

    static func hit(_ text: String, _ c0: Int, _ r0: Int, _ c1: Int, _ r1: Int, osc8: Bool = false) -> TerminalLinkHit {
        TerminalLinkHit(text: text, osc8: osc8, start: ViewportCell(col: c0, row: r0), end: ViewportCell(col: c1, row: r1))
    }

    static func cell(_ row: UInt64, _ col: UInt16) -> TerminalCellPoint { TerminalCellPoint(row: row, col: col) }

    struct Case {
        var name: String
        var hit: TerminalLinkHit
        /// The answers of the read before the hit (its last line ends with the hit) and after it.
        var before: String
        var after: String
        var expected: String
    }

    /// Screens of 20 columns; `|` marks the right edge of a full row in the comments.
    static let cases: [Case] = [
        // go https://ex.com/aa|
        // aaaaaa/b ok
        Case(name: "a URL wrapped once, clicked on its first row", hit: hit("https://ex.com/aa", 3, 3, 19, 3),
             before: "$ cat urls\ngo https://ex.com/aa", after: "https://ex.com/aaaaaaaa/b ok\n$",
             expected: "https://ex.com/aaaaaaaa/b"),
        // see https://ex.com/a|
        // aaa/bbbbbbb/cc.dd/ee|
        // e/f.html done
        Case(name: "a URL wrapped twice, clicked on its first row", hit: hit("https://ex.com/a", 4, 1, 19, 1),
             before: "$ cat urls\nsee https://ex.com/a", after: "https://ex.com/aaaa/bbbbbbb/cc.dd/eee/f.html done\n$",
             expected: "https://ex.com/aaaa/bbbbbbb/cc.dd/eee/f.html"),
        Case(name: "a URL wrapped twice, clicked on its middle row (both edges)", hit: hit("aaa/bbbbbbb/cc.dd/ee", 0, 2, 19, 2),
             before: "$ cat urls\nsee https://ex.com/aaaa/bbbbbbb/cc.dd/ee", after: "aaa/bbbbbbb/cc.dd/eee/f.html done\n$",
             expected: "https://ex.com/aaaa/bbbbbbb/cc.dd/eee/f.html"),
        Case(name: "a URL wrapped twice, clicked on its last row (a hit at column 0)", hit: hit("e/f.html", 0, 3, 7, 3),
             before: "$ cat urls\nsee https://ex.com/aaaa/bbbbbbb/cc.dd/eee/f.html", after: "e/f.html done\n$",
             expected: "https://ex.com/aaaa/bbbbbbb/cc.dd/eee/f.html"),
        // at ./src/mod.d/sub/f|
        // ile.rs:12:5: oops
        Case(name: "a path wrapped, its line and column kept, the colon after them not", hit: hit("./src/mod.d/sub/f", 3, 2, 19, 2),
             before: "at ./src/mod.d/sub/f", after: "./src/mod.d/sub/file.rs:12:5: oops",
             expected: "./src/mod.d/sub/file.rs:12:5"),
        // go https://ex.com/aa|   (the program ended its line)
        // aaaaaa/b ok
        Case(name: "at the last column, not wrapped: the next row only looks like a continuation", hit: hit("https://ex.com/aa", 3, 3, 19, 3),
             before: "go https://ex.com/aa", after: "https://ex.com/aa\naaaaaa/b ok",
             expected: "https://ex.com/aa"),
        Case(name: "at the last column, wrapped, the next row starts with a space", hit: hit("https://ex.com/aa", 3, 3, 19, 3),
             before: "go https://ex.com/aa", after: "https://ex.com/aa and more",
             expected: "https://ex.com/aa"),
        Case(name: "at the last column, wrapped, the next row starts with an unbalanced bracket", hit: hit("https://ex.com/aa", 3, 3, 19, 3),
             before: "go https://ex.com/aa", after: "https://ex.com/aa) and more",
             expected: "https://ex.com/aa"),
        // go https://ex.com/aa|   (the program ended its line)
        // aaa/b.c ok
        Case(name: "at column 0, the row above only looks like a continuation", hit: hit("aaa/b.c", 0, 4, 6, 4),
             before: "go https://ex.com/aa\naaa/b.c", after: "aaa/b.c ok",
             expected: "aaa/b.c"),
        Case(name: "a URL followed by a period", hit: hit("https://ex.com/aa", 3, 3, 19, 3),
             before: "go https://ex.com/aa", after: "https://ex.com/aaaaaaaa/b. Next",
             expected: "https://ex.com/aaaaaaaa/b"),
        Case(name: "a URL followed by a comma and a colon", hit: hit("https://ex.com/aa", 3, 3, 19, 3),
             before: "go https://ex.com/aa", after: "https://ex.com/aaaaaaaa/b,: next",
             expected: "https://ex.com/aaaaaaaa/b"),
        // 见：https://ex.com/a|   (two wide characters: four cells)
        // aaaa/b 好
        Case(name: "wide characters before the URL", hit: hit("https://ex.com/a", 4, 0, 19, 0),
             before: "见：https://ex.com/a", after: "https://ex.com/aaaa/b 好",
             expected: "https://ex.com/aaaa/b"),
        // url=https://ex.com/a|
        // aaa/b.c x
        Case(name: "text glued before the scheme is not the URL's", hit: hit("aaa/b.c", 0, 1, 6, 1),
             before: "url=https://ex.com/aaaa/b.c", after: "aaa/b.c x",
             expected: "https://ex.com/aaaa/b.c"),
        // logs/aaaaaaaaaaaaaaa|
        // https://ex.com/a ok
        Case(name: "a hit at column 0 that starts with a scheme takes nothing from the row above", hit: hit("https://ex.com/a", 0, 1, 15, 1),
             before: "logs/aaaaaaaaaaaaaaahttps://ex.com/a", after: "https://ex.com/a ok",
             expected: "https://ex.com/a"),
        // see https://w.org/R_|
        // (x)/y ok
        Case(name: "a bracketed word on the next row belongs to a scheme URL", hit: hit("https://w.org/R_", 4, 0, 19, 0),
             before: "see https://w.org/R_", after: "https://w.org/R_(x)/y ok",
             expected: "https://w.org/R_(x)/y"),
        // a https://w.org/(x)/|
        // bb/c.d end
        Case(name: "a bracketed word on the row above belongs to a scheme URL", hit: hit("bb/c.d", 0, 1, 5, 1),
             before: "a https://w.org/(x)/bb/c.d", after: "bb/c.d end",
             expected: "https://w.org/(x)/bb/c.d"),
        // at ./src/mod.d/subb_|
        // (1).rs x
        Case(name: "a path keeps no bracket", hit: hit("./src/mod.d/subb_", 3, 0, 19, 0),
             before: "at ./src/mod.d/subb_", after: "./src/mod.d/subb_(1).rs x",
             expected: "./src/mod.d/subb_"),
        Case(name: "the line before no longer ends with the hit", hit: hit("https://ex.com/aa", 3, 3, 19, 3),
             before: "go https://ex.com/zz", after: "https://ex.com/aaaaaaaa/b ok",
             expected: "https://ex.com/aa"),
        Case(name: "the line after no longer starts with the hit", hit: hit("https://ex.com/aa", 3, 3, 19, 3),
             before: "go https://ex.com/aa", after: "https://ex.com/zzzzzzzz/b ok",
             expected: "https://ex.com/aa"),
        Case(name: "a hit away from both edges", hit: hit("https://ex.com/a", 2, 0, 17, 0),
             before: "x https://ex.com/a", after: "https://ex.com/a/more",
             expected: "https://ex.com/a"),
    ]

    @Test func joiningTheLinesRead() {
        for c in Self.cases {
            let got = WrappedLink.join(c.hit, cols: 20, asked: Self.frame, shown: Self.frame, before: c.before, after: c.after)
            #expect(got == c.expected, "\(c.name)")
        }
    }

    /// A refused read, or a frame that moved while reading (its `top_row` or `content_revision`
    /// differs from the one the reads were made at, or the surface lost its frame): the hit's text.
    @Test func aFailedReadOrAMovedFrameLeavesTheHitsText() {
        let c = Self.cases[0]
        func join(shown: TerminalFrameFacts?, before: String?, after: String?) -> String {
            WrappedLink.join(c.hit, cols: 20, asked: Self.frame, shown: shown, before: before, after: after)
        }
        #expect(join(shown: Self.frame, before: c.before, after: c.after) == c.expected)
        #expect(join(shown: TerminalFrameFacts(topRow: 101, contentRevision: 7), before: c.before, after: c.after) == c.hit.text)
        #expect(join(shown: TerminalFrameFacts(topRow: 100, contentRevision: 8), before: c.before, after: c.after) == c.hit.text)
        #expect(join(shown: nil, before: c.before, after: c.after) == c.hit.text)
        #expect(join(shown: Self.frame, before: nil, after: c.after) == c.hit.text)
        #expect(join(shown: Self.frame, before: c.before, after: nil) == c.hit.text)
        var osc8 = c.hit
        osc8.osc8 = true
        #expect(WrappedLink.join(osc8, cols: 20, asked: Self.frame, shown: Self.frame, before: c.before, after: c.after) == c.hit.text)
    }

    /// Before: from column 0, 8 rows above (not above the terminal's first row), to the hit's last
    /// cell. After: from the hit's first cell to the last column, 8 rows below (not below the
    /// frame's last row). Both at the frame's revision.
    @Test func theReadsAroundAHit() throws {
        let r = try #require(WrappedLink.reads(Self.hit("https://ex.com/aa", 3, 3, 19, 3), cols: 20, rows: 6, facts: Self.frame))
        #expect(r.before == TerminalSelectionRequest(anchor: Self.cell(95, 0), cursor: Self.cell(103, 19), contentRevision: 7))
        #expect(r.after == TerminalSelectionRequest(anchor: Self.cell(103, 3), cursor: Self.cell(105, 19), contentRevision: 7))

        let tall = try #require(WrappedLink.reads(Self.hit("aaa/b.c", 0, 3, 6, 3), cols: 20, rows: 40, facts: Self.frame))
        #expect(tall.after.cursor == Self.cell(111, 19))
        let top = try #require(WrappedLink.reads(Self.hit("aaa/b.c", 0, 1, 6, 1), cols: 20, rows: 6,
                                                 facts: TerminalFrameFacts(topRow: 2, contentRevision: nil)))
        #expect(top.before == TerminalSelectionRequest(anchor: Self.cell(0, 0), cursor: Self.cell(3, 6), contentRevision: nil))
        #expect(top.after == TerminalSelectionRequest(anchor: Self.cell(3, 0), cursor: Self.cell(7, 19), contentRevision: nil))

        // Nothing to find.
        #expect(WrappedLink.reads(Self.hit("https://ex.com/aa", 3, 3, 19, 3, osc8: true), cols: 20, rows: 6, facts: Self.frame) == nil)
        #expect(WrappedLink.reads(Self.hit("https://ex.com/a", 2, 0, 17, 0), cols: 20, rows: 6, facts: Self.frame) == nil)
        #expect(WrappedLink.reads(Self.hit("aaa/b.c", 0, 1, 6, 1), cols: 20, rows: 6,
                                  facts: TerminalFrameFacts(topRow: nil, contentRevision: 7)) == nil)
        #expect(WrappedLink.reads(Self.hit("https://ex.com/aa", 3, 3, 20, 3), cols: 20, rows: 6, facts: Self.frame) == nil)
        #expect(WrappedLink.reads(Self.hit("aaa/b.c", 0, 6, 6, 6), cols: 20, rows: 6, facts: Self.frame) == nil)
    }

    @Test @MainActor func aDeadlineEndsTheWait() async {
        #expect(await WrappedLink.within(.seconds(5)) { 42 } == 42)
        let started = ContinuousClock.now
        let late: Int? = await WrappedLink.within(.milliseconds(50)) {
            try? await Task.sleep(for: .seconds(5))
            return 1
        }
        #expect(late == nil)
        #expect(ContinuousClock.now - started < .seconds(4))
    }
}

/// A session joins a plain link of a rendered view at a row's edge with the rest of its terminal
/// line: the hit goes in, the two reads go to the view, the joined text comes out of `onOpenLink`.
@Suite("Wrapped links of a session") @MainActor
struct SessionWrappedLinkTests {
    /// A view that reads selections: each read is recorded, and answered by `answer` on the main
    /// actor (where a test may move the surface's frame first).
    final class ReadingView: TerminalViewHandle, @unchecked Sendable {
        let lock = NSLock()
        let description: ViewDescription
        private var reads: [TerminalSelectionRequest] = []
        private var readTerminals: [String] = []
        private var answering: @MainActor @Sendable (TerminalSelectionRequest) async -> String? = { _ in nil }
        private var waiter: CheckedContinuation<[ViewEventValue]?, Never>?
        private var ended = false

        init(mode: ViewMode, readSelection: Bool) {
            description = ViewDescription(viewId: "v1", mode: mode, members: [ViewMemberSize(terminalId: "x1", cols: 40, rows: 6)],
                                          readSelection: readSelection)
        }

        var asked: [TerminalSelectionRequest] { lock.withLock { reads } }
        /// The terminal of each read.
        var askedTerminals: [String] { lock.withLock { readTerminals } }
        func answer(_ a: @escaping @MainActor @Sendable (TerminalSelectionRequest) async -> String?) { lock.withLock { answering = a } }

        func describe() -> ViewDescription { description }
        func nextEvents() async -> [ViewEventValue]? {
            await withCheckedContinuation { c in
                lock.lock()
                if ended { lock.unlock(); c.resume(returning: nil); return }
                waiter = c
                lock.unlock()
            }
        }
        func close() async {
            let w = lock.withLock { () -> CheckedContinuation<[ViewEventValue]?, Never>? in
                ended = true
                defer { waiter = nil }
                return waiter
            }
            w?.resume(returning: nil)
        }
        func enqueueKey(terminalId: String, key: SemanticKey) throws(ViewInputError) -> UInt64 { 0 }
        func enqueueText(terminalId: String, text: String) throws(ViewInputError) -> UInt64 { 0 }
        func enqueuePaste(terminalId: String, text: String) throws(ViewInputError) -> UInt64 { 0 }
        func enqueueBytes(terminalId: String, data: Data) throws(ViewInputError) -> UInt64 { 0 }
        func enqueueAutomatic(terminalId: String, data: Data) throws(ViewInputError) -> UInt64 { 0 }
        func enqueueMouse(terminalId: String, mouse: SemanticMouse) throws(ViewInputError) -> UInt64 { 0 }
        func enqueueFocus(_ focused: Bool, terminalId: String?) throws(ViewInputError) -> UInt64 { 0 }
        func enqueueResize(cols: UInt16, rows: UInt16) throws(ViewInputError) -> UInt64 { 0 }
        func setTheme(_ theme: TerminalThemeValue) async {}
        func readSelection(terminalId: String, _ request: TerminalSelectionRequest) async -> String? {
            let a = lock.withLock { reads.append(request); readTerminals.append(terminalId); return answering }
            return await a(request)
        }
    }

    final class ReadingClient: ClientAPI, @unchecked Sendable {
        let view: ReadingView
        init(_ view: ReadingView) { self.view = view }
        func signals() -> AsyncStream<ClientSignal> { AsyncStream { _ in } }
        func hubs() -> [HubInfo] { [] }
        func machines() -> [MachineInfo] { [] }
        func discoverySettled() -> Bool { true }
        func catalog(machineId: String) -> CatalogSnapshot? { nil }
        func watchCatalog(machineId: String) {}
        func unwatchCatalog(machineId: String) {}
        func sidebar(preferences: SidebarPreferences) -> SidebarTree { SidebarTree() }
        func submit(machineId: String, kind: String, inputJSON: String, runtimeId: String?, timeoutMs: UInt32) async throws -> SubmitOutcome {
            SubmitOutcome(commandId: "c", status: .accepted)
        }
        func worktrees(machineId: String, runtimeId: String, workspaceId: String) async throws -> [WorktreeEntry] { [] }
        func command(machineId: String, commandId: String) async throws -> CommandRecordInfo {
            CommandRecordInfo(id: commandId, kind: "", state: .submitted)
        }
        func openView(machineId: String, tabId: String, cols: UInt16, rows: UInt16) async throws -> any TerminalViewHandle { view }
        func shutdown() {}
    }

    /// A surface that shows a frame (its grid and facts) and keeps its session's link handler.
    @MainActor final class FrameSurface: TerminalSurface, TerminalFrameSource {
        var grid: (cols: Int, rows: Int)?
        var frameFacts: TerminalFrameFacts?
        var handler: TerminalLinkHandler?
        var resolver: TerminalLinkResolver?
        func setLinkHandler(_ handler: TerminalLinkHandler?) { self.handler = handler }
        func setLinkResolver(_ resolver: TerminalLinkResolver?) { self.resolver = resolver }
        func noteFrame(_ facts: TerminalFrameFacts?) { frameFacts = facts }
        func pinGrid(cols: Int, rows: Int) { grid = (cols, rows) }
        func reset() {}
        func feed(_ data: Data) {}
        func close() {}
    }

    @MainActor final class Opened {
        var surface: FrameSurface?
        var links: [(terminalId: String, text: String, intent: LinkIntent)] = []
    }

    private func until(_ cond: () -> Bool, sourceLocation: SourceLocation = #_sourceLocation) async {
        let deadline = ContinuousClock.now + .seconds(20)
        while ContinuousClock.now < deadline {
            if cond() { return }
            await Task.yield()
            try? await Task.sleep(for: .milliseconds(2))
        }
        if !cond() { Issue.record("timed out waiting for the condition", sourceLocation: sourceLocation) }
    }

    /// A session on x1, a 40 × 6 rendered pane whose frame starts at terminal row 100, revision 7.
    private func open(mode: ViewMode = .rendered, readSelection: Bool = true) async throws -> (TabTerminalSession, FrameSurface, ReadingView, Opened) {
        let view = ReadingView(mode: mode, readSelection: readSelection)
        let o = Opened()
        let s = TabTerminalSession(client: ReadingClient(view), machineId: "m1", tabId: "t1") { _, _, _ in
            let f = FrameSurface()
            o.surface = f
            return f
        }
        s.onOpenLink = { t, text, intent in o.links.append((t, text, intent)) }
        s.open(cols: 40, rows: 6)
        await until { s.phase == .open && o.surface != nil }
        let f = try #require(o.surface)
        f.pinGrid(cols: 40, rows: 6)
        f.noteFrame(TerminalFrameFacts(topRow: 100, contentRevision: 7))
        return (s, f, view, o)
    }

    static let url = "https://example.com/" + String(repeating: "a", count: 40) + "/b.html"
    // see https://example.com/aaaaaaaaaaaaaaaa|   (row 1)
    // aaaaaaaaaaaaaaaaaaaaaaaa/b.html end         (row 2)
    static let firstRow = TerminalLinkHit(text: "https://example.com/" + String(repeating: "a", count: 16), osc8: false,
                                          start: ViewportCell(col: 4, row: 1), end: ViewportCell(col: 39, row: 1))
    static let secondRow = TerminalLinkHit(text: String(repeating: "a", count: 24) + "/b.html", osc8: false,
                                           start: ViewportCell(col: 0, row: 2), end: ViewportCell(col: 30, row: 2))
    static func request(_ r0: UInt64, _ c0: UInt16, _ r1: UInt64, _ c1: UInt16) -> TerminalSelectionRequest {
        TerminalSelectionRequest(anchor: TerminalCellPoint(row: r0, col: c0), cursor: TerminalCellPoint(row: r1, col: c1), contentRevision: 7)
    }

    /// The terminal's answers for the two rows of `url`.
    static func terminal(_ r: TerminalSelectionRequest) -> String? {
        switch r {
        case request(93, 0, 101, 39): "$ echo the link\nsee " + firstRow.text
        case request(101, 4, 105, 39): url + " end\n$"
        case request(94, 0, 102, 30): "$ echo the link\nsee " + url
        case request(102, 0, 105, 39): secondRow.text + " end\n$"
        default: nil
        }
    }

    @Test func aURLClickedOnItsFirstRowOpensWhole() async throws {
        let (s, f, view, o) = try await open()
        defer { s.close() }
        view.answer { Self.terminal($0) }
        f.handler?(Self.firstRow, .open)
        await until { o.links.count == 1 }
        #expect(view.asked.count == 2)
        #expect(view.asked.contains(Self.request(93, 0, 101, 39)) && view.asked.contains(Self.request(101, 4, 105, 39)))
        #expect(o.links.first?.terminalId == "x1" && o.links.first?.text == Self.url && o.links.first?.intent == .open)
    }

    @Test func aURLCopiedFromItsSecondRowIsWhole() async throws {
        let (s, f, view, o) = try await open()
        defer { s.close() }
        view.answer { Self.terminal($0) }
        f.handler?(Self.secondRow, .copy)
        await until { o.links.count == 1 }
        #expect(view.asked.count == 2)
        #expect(view.asked.contains(Self.request(94, 0, 102, 30)) && view.asked.contains(Self.request(102, 0, 105, 39)))
        #expect(o.links.first?.text == Self.url && o.links.first?.intent == .copy)
    }

    /// The resolver the session sets on its surface (what the hovered link's pill and the touch link menu show
    /// before opening) is the session's `resolveLink` for that surface's terminal: the same reads, the same whole
    /// link as an open; it opens nothing.
    @Test func theSurfacesResolverIsTheSessionsResolveForItsTerminal() async throws {
        let (s, f, view, o) = try await open()
        defer { s.close() }
        view.answer { Self.terminal($0) }
        let resolve = try #require(f.resolver, "the session set a resolver on its surface")
        #expect(await resolve(Self.secondRow) == Self.url)
        #expect(view.asked.count == 2)
        #expect(view.asked.contains(Self.request(94, 0, 102, 30)) && view.asked.contains(Self.request(102, 0, 105, 39)))
        #expect(view.askedTerminals == ["x1", "x1"])
        var osc8 = Self.firstRow
        osc8.osc8 = true
        let osc8Text = await resolve(osc8)
        #expect(osc8Text == osc8.text && view.asked.count == 2, "nothing to find: the hit's text, no read")
        #expect(o.links.isEmpty, "resolving opens nothing")
    }

    /// A refused read, a read later than the deadline, or a frame that moved meanwhile: the row's text.
    @Test func aRefusedLateOrMovedReadLeavesTheRowsText() async throws {
        let (s, f, view, o) = try await open()
        defer { s.close() }
        view.answer { $0 == Self.request(101, 4, 105, 39) ? nil : Self.terminal($0) }
        f.handler?(Self.firstRow, .open)
        await until { o.links.count == 1 }
        #expect(view.asked.count == 2 && o.links.last?.text == Self.firstRow.text)

        let started = ContinuousClock.now
        view.answer { r in
            try? await Task.sleep(for: .seconds(3))
            return Self.terminal(r)
        }
        f.handler?(Self.firstRow, .open)
        await until { o.links.count == 2 }
        #expect(view.asked.count == 4 && o.links.last?.text == Self.firstRow.text)
        #expect(ContinuousClock.now - started < .seconds(2.5), "the deadline, not the late answer")

        view.answer { r in
            f.noteFrame(TerminalFrameFacts(topRow: 101, contentRevision: 8))
            return Self.terminal(r)
        }
        f.handler?(Self.firstRow, .open)
        await until { o.links.count == 3 }
        #expect(view.asked.count == 6 && o.links.last?.text == Self.firstRow.text)
    }

    /// No reads for an OSC 8 link, a link away from the row's edges, or a view that does not read
    /// selections (a stream view's emulator joined the wraps itself).
    @Test func nothingIsReadWhenThereIsNothingToFind() async throws {
        let (s, f, view, o) = try await open()
        defer { s.close() }
        view.answer { Self.terminal($0) }
        var osc8 = Self.firstRow
        osc8.osc8 = true
        f.handler?(osc8, .open)
        let inside = TerminalLinkHit(text: "https://example.com/a", osc8: false,
                                     start: ViewportCell(col: 4, row: 1), end: ViewportCell(col: 24, row: 1))
        f.handler?(inside, .open)
        await until { o.links.count == 2 }
        #expect(o.links.map { $0.text } == [osc8.text, inside.text] && view.asked.isEmpty)

        for (mode, reads) in [(ViewMode.rendered, false), (.stream, true)] {
            let (s2, f2, view2, o2) = try await open(mode: mode, readSelection: reads)
            view2.answer { Self.terminal($0) }
            f2.handler?(Self.firstRow, .open)
            await until { o2.links.count == 1 }
            #expect(o2.links.first?.text == Self.firstRow.text && view2.asked.isEmpty, "\(mode)")
            s2.close()
        }
    }
}
