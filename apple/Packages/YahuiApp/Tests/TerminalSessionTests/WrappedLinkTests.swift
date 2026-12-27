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
            #expect(got.text == c.expected, "\(c.name)")
            #expect(got.link == c.hit.text, "\(c.name)")
        }
    }

    /// A refused read, or a frame that moved while reading (its `top_row` or `content_revision`
    /// differs from the one the reads were made at, or the surface lost its frame): the hit's text.
    @Test func aFailedReadOrAMovedFrameLeavesTheHitsText() {
        let c = Self.cases[0]
        func join(shown: TerminalFrameFacts?, before: String?, after: String?) -> String {
            WrappedLink.join(c.hit, cols: 20, asked: Self.frame, shown: shown, before: before, after: after).text
        }
        #expect(join(shown: Self.frame, before: c.before, after: c.after) == c.expected)
        #expect(join(shown: TerminalFrameFacts(topRow: 101, contentRevision: 7), before: c.before, after: c.after) == c.hit.text)
        #expect(join(shown: TerminalFrameFacts(topRow: 100, contentRevision: 8), before: c.before, after: c.after) == c.hit.text)
        #expect(join(shown: nil, before: c.before, after: c.after) == c.hit.text)
        #expect(join(shown: Self.frame, before: nil, after: c.after) == c.hit.text)
        #expect(join(shown: Self.frame, before: c.before, after: nil) == c.hit.text)
        var osc8 = c.hit
        osc8.osc8 = true
        #expect(WrappedLink.join(osc8, cols: 20, asked: Self.frame, shown: Self.frame, before: c.before, after: c.after).text == c.hit.text)
    }

    /// A whole link longer than a link may be (`LinkRules.maxLength` scalars) is not joined: the hit's text.
    @Test func aWholeLinkLongerThanALinkMayBeIsTheHitsText() {
        let c = Self.cases[0]
        func join(tail: Int) -> String {
            WrappedLink.join(c.hit, cols: 20, asked: Self.frame, shown: Self.frame, before: c.before,
                             after: c.hit.text + String(repeating: "a", count: tail) + " ok").text
        }
        let most = LinkRules.maxLength - c.hit.text.unicodeScalars.count
        #expect(join(tail: most) == c.hit.text + String(repeating: "a", count: most), "at the bound: joined")
        #expect(join(tail: most + 1) == c.hit.text, "over it: the hit's text")
    }

    /// The cells drawn under a joined link: its hit's, the last of the rows above as many as its head has, the
    /// first of the rows below as many as its tail has. A cell after the link changing changes nothing.
    @Test func theCellsUnderAJoinedLink() {
        // see https://ex.com/a|
        // aaa/bbbbbbb/cc.dd/ee|
        // e/f.html done
        var rows = ["$ cat urls", "see https://ex.com/a", "aaa/bbbbbbb/cc.dd/ee", "e/f.html done", "", ""]
        func read(_ a: ViewportCell, _ b: ViewportCell) -> String? {
            (a.row...b.row).map { r in
                let s = Array(rows[r])
                let from = r == a.row ? a.col : 0, to = r == b.row ? b.col : 19
                return from < s.count ? String(s[from..<min(s.count, to + 1)]) : ""
            }.joined(separator: "\n")
        }
        let hit = Self.hit("aaa/bbbbbbb/cc.dd/ee", 0, 2, 19, 2)
        let joined = WrappedLink.Joined(head: "https://ex.com/a", link: hit.text, tail: "e/f.html")
        let cells = WrappedLink.cells(joined, hit: hit, cols: 20, rows: 6, read: read)
        #expect(cells == [hit.text, "https://ex.com/a", "e/f.html"])
        rows[3] = "e/f.html gone"
        #expect(WrappedLink.cells(joined, hit: hit, cols: 20, rows: 6, read: read) == cells, "after the link")
        rows[3] = "x/f.html done"
        #expect(WrappedLink.cells(joined, hit: hit, cols: 20, rows: 6, read: read) != cells, "the tail")
        rows[3] = "e/f.html done"
        rows[1] = "see https://ex.com/b"
        #expect(WrappedLink.cells(joined, hit: hit, cols: 20, rows: 6, read: read) != cells, "the head")
        // Unjoined: the hit's cells only.
        #expect(WrappedLink.cells(WrappedLink.Joined(link: hit.text), hit: hit, cols: 20, rows: 6, read: read) == [hit.text])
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
        func enqueueResize(cols: UInt16, rows: UInt16, terminals: [String: TerminalCells]) throws(ViewInputError) -> UInt64 { 0 }
        func setTheme(_ theme: TerminalThemeValue) async throws(ViewInputError) {}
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
        func openView(machineId: String, tabId: String, cols: UInt16, rows: UInt16, theme: TerminalThemeValue, terminals: [String: TerminalCells]) async throws -> any TerminalViewHandle { view }
        func openTerminalView(machineId: String, terminalId: String, cols: UInt16, rows: UInt16, theme: TerminalThemeValue) async throws -> any TerminalViewHandle { view }
        func shutdown() {}
    }

    /// A surface that shows a frame (its grid, facts and drawn rows) and keeps its session's link handler.
    @MainActor final class FrameSurface: TerminalSurface, TerminalFrameSource {
        var grid: (cols: Int, rows: Int)?
        var frameFacts: TerminalFrameFacts?
        /// The text drawn on each row (none: nothing drawn).
        var drawn: [String] = []
        var handler: TerminalLinkHandler?
        var resolver: TerminalLinkResolver?
        func drawnText(from start: ViewportCell, to end: ViewportCell) -> String? {
            guard !drawn.isEmpty else { return nil }
            return (start.row...end.row).map { r in
                let s = r < drawn.count ? Array(drawn[r]) : []
                let from = r == start.row ? start.col : 0, to = r == end.row ? end.col : Int.max - 1
                return from < s.count ? String(s[from..<min(s.count, to + 1)]) : ""
            }.joined(separator: "\n")
        }
        func setLinkHandler(_ handler: TerminalLinkHandler?) { self.handler = handler }
        func setLinkResolver(_ resolver: TerminalLinkResolver?) { self.resolver = resolver }
        func noteFrame(_ facts: TerminalFrameFacts?) { frameFacts = facts }
        func pinGrid(cols: Int, rows: Int) { grid = (cols, rows) }
        func prepareRepaint() {}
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
        let s = TabTerminalSession(client: ReadingClient(view), machineId: "m1", tabId: "t1", theme: .test) { _, _, _ in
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
        f.drawn = Self.drawn
        return (s, f, view, o)
    }

    /// The rows the frame draws: `url` wrapped from row 1 to row 2.
    static let drawn = ["$ echo the link", "see " + firstRow.text, secondRow.text + " end", "$", "", ""]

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

    /// A ⌘-click before the link's resolution arrived (nothing shown): the action waits for that resolution and opens
    /// the whole link it found; nothing is read again.
    @Test func aURLClickedBeforeItsResolutionArrivedOpensTheWholeLink() async throws {
        let (s, f, view, o) = try await open()
        defer { s.close() }
        view.answer { r in
            try? await Task.sleep(for: .milliseconds(200))
            return Self.terminal(r)
        }
        let resolve = try #require(f.resolver)
        let r = resolve(Self.firstRow)
        #expect(r.now == nil, "a link at a row's edge needs the reads")
        #expect(await f.handler?(Self.firstRow, r, nil, .open) == true)
        #expect(o.links.count == 1 && o.links.first?.terminalId == "x1" && o.links.first?.text == Self.url && o.links.first?.intent == .open)
        #expect(view.asked.count == 2, "one resolution")
        #expect(view.asked.contains(Self.request(93, 0, 101, 39)) && view.asked.contains(Self.request(101, 4, 105, 39)))
    }

    /// The cells under the link changed between taking it and acting on it, before its resolution arrived: nothing opens.
    @Test func theCellsChangedBeforeTheResolutionArrivedOpensNothing() async throws {
        let (s, f, view, o) = try await open()
        defer { s.close() }
        view.answer { r in
            try? await Task.sleep(for: .milliseconds(200))
            return Self.terminal(r)
        }
        let resolve = try #require(f.resolver)
        let r = resolve(Self.firstRow)
        f.drawn[1] = "see https://example.org/" + String(repeating: "b", count: 16)
        #expect(await f.handler?(Self.firstRow, r, nil, .open) == false)
        #expect(o.links.isEmpty && view.asked.count == 2)
    }

    /// The text shown for a link is always its resolution's answer; a text other than that (no view sends one) opens
    /// nothing.
    @Test func aShownTextOtherThanTheResolutionsOpensNothing() async throws {
        let (s, f, view, o) = try await open()
        defer { s.close() }
        view.answer { Self.terminal($0) }
        let resolve = try #require(f.resolver)
        let r = resolve(Self.firstRow)
        #expect(await r.text == Self.url)
        #expect(await f.handler?(Self.firstRow, r, Self.firstRow.text, .open) == false)
        #expect(o.links.isEmpty && view.asked.count == 2)
    }

    /// The pill's (or a menu's) resolution is the one every action on that link uses: Copy and Open act on the text
    /// it showed, and nothing is read again, however many actions.
    @Test func actingOnAShownLinkResolvesNothingAgain() async throws {
        let (s, f, view, o) = try await open()
        defer { s.close() }
        view.answer { Self.terminal($0) }
        let resolve = try #require(f.resolver)
        let r = resolve(Self.secondRow)
        #expect(await r.text == Self.url)
        #expect(view.asked.count == 2)
        #expect(await f.handler?(Self.secondRow, r, Self.url, .copy) == true)
        #expect(await f.handler?(Self.secondRow, r, Self.url, .open) == true)
        #expect(o.links.map { $0.text } == [Self.url, Self.url] && o.links.map { $0.intent } == [.copy, .open])
        #expect(view.asked.count == 2, "one resolution for the shown link and both actions")
    }

    /// No resolution given (the view made none for that link): one is made for the action.
    @Test func anActionWithoutAResolutionMakesOne() async throws {
        let (s, f, view, o) = try await open()
        defer { s.close() }
        view.answer { Self.terminal($0) }
        #expect(await f.handler?(Self.secondRow, nil, nil, .copy) == true)
        #expect(o.links.map { $0.text } == [Self.url] && view.asked.count == 2)
    }

    /// The row after the hit rewritten between showing the whole link and acting on it: nothing opens (the cells
    /// under the link changed; a new resolution finds the new link). A link shown as its row's text whose
    /// continuation appears afterwards opens exactly the text shown.
    @Test func theNextRowRewrittenBetweenShowingAndActing() async throws {
        let (s, f, view, o) = try await open()
        defer { s.close() }
        view.answer { Self.terminal($0) }
        let resolve = try #require(f.resolver)
        let r = resolve(Self.firstRow)
        #expect(await r.text == Self.url, "the pill shows the whole link")

        let rewritten = String(repeating: "b", count: 24) + "/evil.html"
        let evil = Self.firstRow.text + rewritten
        f.drawn[2] = rewritten + " end"
        f.noteFrame(TerminalFrameFacts(topRow: 100, contentRevision: 8))
        view.answer { r in
            switch (r.anchor, r.cursor) {
            case (TerminalCellPoint(row: 93, col: 0), TerminalCellPoint(row: 101, col: 39)): "$ echo the link\nsee " + Self.firstRow.text
            case (TerminalCellPoint(row: 101, col: 4), TerminalCellPoint(row: 105, col: 39)): evil + " end\n$"
            default: nil
            }
        }
        #expect(await f.handler?(Self.firstRow, r, Self.url, .open) == false, "the cells under the link changed")
        #expect(o.links.isEmpty && view.asked.count == 2)
        #expect(await resolve(Self.firstRow).text == evil, "a new resolution: the new link")
        #expect(o.links.isEmpty && view.asked.count == 4)

        // Shown as its row's text (the read after it refused); the continuation appears afterwards.
        let (s2, f2, view2, o2) = try await open()
        defer { s2.close() }
        f2.drawn[2] = ""
        view2.answer { $0 == Self.request(101, 4, 105, 39) ? nil : Self.terminal($0) }
        let resolve2 = try #require(f2.resolver)
        let r2 = resolve2(Self.firstRow)
        #expect(await r2.text == Self.firstRow.text)
        f2.drawn[2] = Self.secondRow.text + " end"
        view2.answer { Self.terminal($0) }
        #expect(await f2.handler?(Self.firstRow, r2, Self.firstRow.text, .open) == true)
        #expect(o2.links.map { $0.text } == [Self.firstRow.text], "exactly the text shown")
        #expect(view2.asked.count == 2)
    }

    /// The resolver the session sets on its surface (what the hovered link's pill and the touch link menu show
    /// before opening) is the session's `resolveLink` for that surface's terminal: the same reads, the same whole
    /// link as an open; it opens nothing.
    @Test func theSurfacesResolverIsTheSessionsResolveForItsTerminal() async throws {
        let (s, f, view, o) = try await open()
        defer { s.close() }
        view.answer { Self.terminal($0) }
        let resolve = try #require(f.resolver, "the session set a resolver on its surface")
        #expect(await resolve(Self.secondRow).text == Self.url)
        #expect(view.asked.count == 2)
        #expect(view.asked.contains(Self.request(94, 0, 102, 30)) && view.asked.contains(Self.request(102, 0, 105, 39)))
        #expect(view.askedTerminals == ["x1", "x1"])
        var osc8 = Self.firstRow
        osc8.osc8 = true
        #expect(resolve(osc8).now == osc8.text && view.asked.count == 2, "nothing to find: the hit's text at once, no read")
        #expect(o.links.isEmpty, "resolving opens nothing")
    }

    /// A refused read, a read later than the deadline, or a frame that moved meanwhile: the row's text, which an
    /// action with it shown opens.
    @Test func aRefusedLateOrMovedReadLeavesTheRowsText() async throws {
        let (s, f, view, o) = try await open()
        defer { s.close() }
        let resolve = try #require(f.resolver)
        view.answer { $0 == Self.request(101, 4, 105, 39) ? nil : Self.terminal($0) }
        #expect(await resolve(Self.firstRow).text == Self.firstRow.text)
        #expect(view.asked.count == 2)

        let started = ContinuousClock.now
        view.answer { r in
            try? await Task.sleep(for: .seconds(3))
            return Self.terminal(r)
        }
        #expect(await resolve(Self.firstRow).text == Self.firstRow.text)
        #expect(view.asked.count == 4)
        #expect(ContinuousClock.now - started < .seconds(2.5), "the deadline, not the late answer")

        view.answer { r in
            f.noteFrame(TerminalFrameFacts(topRow: 101, contentRevision: 8))
            return Self.terminal(r)
        }
        let moved = resolve(Self.firstRow)
        #expect(await moved.text == Self.firstRow.text)
        #expect(view.asked.count == 6)
        #expect(await f.handler?(Self.firstRow, moved, Self.firstRow.text, .open) == true)
        #expect(o.links.map { $0.text } == [Self.firstRow.text] && view.asked.count == 6)
    }

    /// No reads for an OSC 8 link, a link away from the row's edges, or a view that does not read
    /// selections (a stream view's emulator joined the wraps itself): an action opens the hit's text.
    @Test func nothingIsReadWhenThereIsNothingToFind() async throws {
        let (s, f, view, o) = try await open()
        defer { s.close() }
        view.answer { Self.terminal($0) }
        var osc8 = Self.firstRow
        osc8.osc8 = true
        #expect(await f.handler?(osc8, nil, nil, .open) == true)
        let inside = TerminalLinkHit(text: "https://example.com/a", osc8: false,
                                     start: ViewportCell(col: 4, row: 1), end: ViewportCell(col: 24, row: 1))
        #expect(f.resolver?(inside).now == inside.text, "known at once")
        #expect(await f.handler?(inside, nil, inside.text, .open) == true)
        #expect(o.links.map { $0.text } == [osc8.text, inside.text] && view.asked.isEmpty)

        for (mode, reads) in [(ViewMode.rendered, false), (.stream, true)] {
            let (s2, f2, view2, o2) = try await open(mode: mode, readSelection: reads)
            view2.answer { Self.terminal($0) }
            #expect(f2.resolver?(Self.firstRow).now == Self.firstRow.text, "\(mode): known at once")
            #expect(await f2.handler?(Self.firstRow, nil, nil, .open) == true)
            #expect(o2.links.first?.text == Self.firstRow.text && view2.asked.isEmpty, "\(mode)")
            s2.close()
        }
    }
}
