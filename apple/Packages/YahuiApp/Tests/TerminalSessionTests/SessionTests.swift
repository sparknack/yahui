import AppState
import Foundation
import Testing
@testable import TerminalSession

/// A scripted view: events the test pushes, inputs it records.
final class FakeView: TerminalViewHandle, @unchecked Sendable {
    let lock = NSLock()
    var description: ViewDescription
    private var queue: [ViewEventValue] = []
    private var waiter: CheckedContinuation<[ViewEventValue]?, Never>?
    private var ended = false
    var inputs: [String] = []
    var closes = 0
    var themes: [TerminalThemeValue] = []
    var refuse: ViewInputError?
    var nextItem: UInt64 = 1
    /// `readSelection` answers this, and records each request.
    var selectionAnswer: String?
    var selectionReads: [(String, TerminalSelectionRequest)] = []

    init(mode: ViewMode, members: [ViewMemberSize], visibility: Bool = false) {
        description = ViewDescription(viewId: "v1", mode: mode, members: members, visibility: visibility)
    }

    func push(_ events: ViewEventValue...) {
        lock.lock()
        queue += events
        if let w = waiter {
            waiter = nil
            let batch = queue; queue = []
            lock.unlock()
            w.resume(returning: batch)
        } else { lock.unlock() }
    }

    func describe() -> ViewDescription { lock.withLock { description } }

    func nextEvents() async -> [ViewEventValue]? {
        await withCheckedContinuation { c in
            lock.lock()
            if !queue.isEmpty { let b = queue; queue = []; lock.unlock(); c.resume(returning: b); return }
            if ended { lock.unlock(); c.resume(returning: nil); return }
            waiter = c
            lock.unlock()
        }
    }

    private func endNow() -> CheckedContinuation<[ViewEventValue]?, Never>? {
        lock.lock(); defer { lock.unlock() }
        closes += 1
        ended = true
        let w = waiter; waiter = nil
        return w
    }

    func close() async {
        endNow()?.resume(returning: [.closed(code: "closed", message: "closed by the client")])
    }

    private func record(_ s: String) throws(ViewInputError) -> UInt64 {
        lock.lock(); defer { lock.unlock() }
        if let r = refuse { throw r }
        inputs.append(s)
        nextItem += 1
        return nextItem - 1
    }

    func enqueueKey(terminalId: String, key: SemanticKey) throws(ViewInputError) -> UInt64 { try record("key \(terminalId) \(key.key)") }
    func enqueueText(terminalId: String, text: String) throws(ViewInputError) -> UInt64 { try record("text \(terminalId) \(text)") }
    func enqueuePaste(terminalId: String, text: String) throws(ViewInputError) -> UInt64 { try record("paste \(terminalId) \(text)") }
    func enqueueBytes(terminalId: String, data: Data) throws(ViewInputError) -> UInt64 { try record("bytes \(terminalId) \(String(decoding: data, as: UTF8.self))") }
    func enqueueAutomatic(terminalId: String, data: Data) throws(ViewInputError) -> UInt64 { try record("auto \(terminalId) \(String(decoding: data, as: UTF8.self))") }
    func enqueueMouse(terminalId: String, mouse: SemanticMouse) throws(ViewInputError) -> UInt64 {
        try record("mouse \(terminalId) \(mouse.action.rawValue) \(mouse.column),\(mouse.row)")
    }
    func enqueueFocus(_ focused: Bool, terminalId: String?) throws(ViewInputError) -> UInt64 {
        try record("focus \(focused)" + (terminalId.map { " \($0)" } ?? ""))
    }
    func enqueueResize(cols: UInt16, rows: UInt16) throws(ViewInputError) -> UInt64 { try record("resize \(cols)x\(rows)") }
    func enqueueVisibility(_ visible: Bool) throws(ViewInputError) -> UInt64 {
        guard describe().visibility else { throw .invalid("no visibility") }
        return try record("visibility \(visible)")
    }
    var closed: Bool { lock.withLock { closes > 0 } }
    func setTheme(_ theme: TerminalThemeValue) async { lock.withLock { themes.append(theme) } }
    func readSelection(terminalId: String, _ request: TerminalSelectionRequest) async -> String? {
        lock.withLock {
            selectionReads.append((terminalId, request))
            return selectionAnswer
        }
    }
}

final class FakeViewClient: ClientAPI, @unchecked Sendable {
    let lock = NSLock()
    var views: [FakeView] = []
    var opened: [(tab: String, cols: UInt16, rows: UInt16)] = []
    var mode: ViewMode = .stream
    var members: [ViewMemberSize] = [ViewMemberSize(terminalId: "x1", cols: 80, rows: 24)]
    var failOpen: ViewInputError?
    /// Views opened from now on can be hidden.
    var visibility = false
    /// Opens refused with `resource_limit` while more than this many views are open.
    var maxOpen: Int?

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
    func openView(machineId: String, tabId: String, cols: UInt16, rows: UInt16) async throws -> any TerminalViewHandle {
        if let failOpen { throw failOpen }
        if let maxOpen, lock.withLock({ views.filter { !$0.closed }.count }) >= maxOpen {
            throw ViewInputError.closed(code: "resource_limit")
        }
        return lock.withLock {
            let v = FakeView(mode: mode, members: members, visibility: visibility)
            views.append(v)
            opened.append((tabId, cols, rows))
            return v
        }
    }
    func shutdown() {}
}

@MainActor final class FakeSurface: TerminalSurface {
    let id: String
    let mode: ViewMode
    let send: @MainActor (SurfaceInput) -> Void
    var log: [String] = []
    var closed = false
    var released = false
    var facts: TerminalFrameFacts?
    var reader: TerminalSelectionReader?
    init(id: String, mode: ViewMode, send: @escaping @MainActor (SurfaceInput) -> Void) { self.id = id; self.mode = mode; self.send = send }
    func noteFrame(_ facts: TerminalFrameFacts?) { self.facts = facts; log.append("facts \(facts.map { "\($0.topRow ?? 0)@\($0.contentRevision ?? 0)" } ?? "none")") }
    func setSelectionReader(_ reader: TerminalSelectionReader?) { self.reader = reader }
    func reset() { log.append("reset") }
    func feed(_ data: Data) { log.append("feed \(String(decoding: data, as: UTF8.self))") }
    func pinGrid(cols: Int, rows: Int) { log.append("pin \(cols)x\(rows)") }
    func close() { closed = true }
    func release() { released = true }
    func setMouseReporting(_ on: Bool) { log.append("mouse \(on)") }
    func setHidden(_ hidden: Bool) { log.append("hidden \(hidden)") }
}

@MainActor final class Surfaces {
    var made: [String: FakeSurface] = [:]
    var factory: SurfaceFactory {
        { [unowned self] id, mode, send in
            let s = FakeSurface(id: id, mode: mode, send: send)
            self.made[id] = s
            return s
        }
    }
}

/// Waits until `cond` holds. Bounded by wall-clock time, not by a count of polls: in a full parallel run
/// the main actor is shared by every suite, and 300 short polls could end before the session's event task
/// ran once.
@MainActor
private func until(_ cond: () -> Bool, sourceLocation: SourceLocation = #_sourceLocation) async {
    let deadline = ContinuousClock.now + .seconds(20)
    while ContinuousClock.now < deadline {
        if cond() { return }
        await Task.yield()
        try? await Task.sleep(for: .milliseconds(2))
    }
    if !cond() { Issue.record("timed out waiting for the condition", sourceLocation: sourceLocation) }
}

@Suite("Tab terminal session") @MainActor
struct SessionTests {
    /// A rendered frame's facts reach its surface before its bytes, a reset
    /// clears them, and the surface's reader asks the view only when the
    /// view reads selections.
    @Test func renderedFramesCarryTheirFactsAndCopiesAskTheView() async {
        let c = FakeViewClient()
        c.mode = .rendered
        let surf = Surfaces()
        let s = TabTerminalSession(client: c, machineId: "m", tabId: "t1", makeSurface: surf.factory)
        s.open(cols: 80, rows: 24)
        await until { s.phase == .open }
        let v = c.views[0]
        v.push(.output(terminalId: "x1", full: true, cols: 20, rows: 4, data: Data("F".utf8), topRow: 118, contentRevision: 42))
        await until { s.outputs["x1"] == 1 }
        let x1 = surf.made["x1"]!
        #expect(x1.log.suffix(2) == ["facts 118@42", "feed F"])
        #expect(x1.facts == TerminalFrameFacts(topRow: 118, contentRevision: 42))
        let req = TerminalSelectionRequest(anchor: TerminalCellPoint(row: 120, col: 4),
                                           cursor: TerminalCellPoint(row: 121, col: 3), contentRevision: 42)
        v.selectionAnswer = "joined line"
        // The open view does not read selections: nil, nothing asked.
        #expect(await x1.reader?(req) == nil)
        #expect(v.selectionReads.isEmpty)
        v.lock.withLock { v.description.readSelection = true }
        v.push(.reset(reopened: false))
        await until { s.resets == 1 }
        #expect(x1.facts == nil, "a reset clears the facts of the old epoch")
        #expect(s.readSelectionSupported)
        #expect(await x1.reader?(req) == "joined line")
        #expect(v.selectionReads.count == 1 && v.selectionReads[0].0 == "x1" && v.selectionReads[0].1 == req)
    }

    /// Ghostty's offsets over the viewport (`row × cols + col`, the end the
    /// last selected cell) become buffer cells at the frame's `topRow`; a
    /// selection off screen, clamped, or a rectangle copies the drawn text.
    @Test func aSelectionBecomesTheFramesCells() {
        // 20 columns: (4,1) .. (3,2) is offsets 24 .. 43.
        let cells = TerminalCopyPlan.cells(offsetStart: 24, offsetLen: 19, cols: 20, rows: 4)
        #expect(cells?.start == ViewportCell(col: 4, row: 1))
        #expect(cells?.end == ViewportCell(col: 3, row: 2))
        #expect(TerminalCopyPlan.cells(offsetStart: 70, offsetLen: 10, cols: 20, rows: 4) == nil, "past the grid")
        #expect(TerminalCopyPlan.cells(offsetStart: 0, offsetLen: 0, cols: 0, rows: 4) == nil)

        let drawn = "aaaaaaaaaaaaaaaa\nbbbb"
        let snap = TerminalSelectionSnapshot(text: drawn, inViewport: true, offsetStart: 24, offsetLen: 19)
        let facts = TerminalFrameFacts(topRow: 118, contentRevision: 42)
        var asked: [(ViewportCell, ViewportCell)] = []
        let plan = TerminalCopyPlan.plan(snap, cols: 20, rows: 4, facts: facts, readable: true) { a, b in
            asked.append((a, b)); return drawn
        }
        #expect(plan == .ask(TerminalSelectionRequest(anchor: TerminalCellPoint(row: 119, col: 4),
                                                      cursor: TerminalCellPoint(row: 120, col: 3), contentRevision: 42),
                             fallback: drawn))
        #expect(asked.count == 1 && asked[0].0 == ViewportCell(col: 4, row: 1) && asked[0].1 == ViewportCell(col: 3, row: 2))

        // The run's text differs (clamped past the viewport, or a rectangle): the drawn text.
        #expect(TerminalCopyPlan.plan(snap, cols: 20, rows: 4, facts: facts, readable: true) { _, _ in "other" } == .drawn(drawn))
        // Not in the viewport at all.
        var off = snap; off.inViewport = false
        #expect(TerminalCopyPlan.plan(off, cols: 20, rows: 4, facts: facts, readable: true) { _, _ in drawn } == .drawn(drawn))
        // No frame facts, or a view that does not read selections.
        #expect(TerminalCopyPlan.plan(snap, cols: 20, rows: 4, facts: nil, readable: true) { _, _ in drawn } == .drawn(drawn))
        #expect(TerminalCopyPlan.plan(snap, cols: 20, rows: 4, facts: facts, readable: false) { _, _ in drawn } == .drawn(drawn))
        // Without a content revision the rows are read as they are now.
        let plain = TerminalCopyPlan.plan(snap, cols: 20, rows: 4, facts: TerminalFrameFacts(topRow: 0, contentRevision: nil),
                                          readable: true) { _, _ in drawn }
        if case let .ask(r, _) = plain { #expect(r.contentRevision == nil && r.anchor.row == 1) } else { Issue.record("\(plain)") }
    }

    @Test func streamViewRoutesOutputByTerminal() async {
        let c = FakeViewClient()
        c.members = [ViewMemberSize(terminalId: "x1", cols: 50, rows: 30), ViewMemberSize(terminalId: "x2", cols: 49, rows: 30)]
        let surf = Surfaces()
        let s = TabTerminalSession(client: c, machineId: "m", tabId: "t1", makeSurface: surf.factory)
        s.open(cols: 100, rows: 30)
        await until { s.phase == .open }
        #expect(c.opened.first?.cols == 100 && c.opened.first?.rows == 30)
        #expect(s.mode == .stream)
        #expect(s.surfaceIds == ["x1", "x2"])
        #expect(surf.made["x1"]?.log == ["pin 50x30"])
        let v = c.views[0]
        v.push(.output(terminalId: "x1", full: true, cols: nil, rows: nil, data: Data("A".utf8)),
               .output(terminalId: "x2", full: true, cols: nil, rows: nil, data: Data("B".utf8)),
               .output(terminalId: "x1", full: false, cols: nil, rows: nil, data: Data("C".utf8)))
        await until { s.outputs["x1"] == 2 }
        #expect(surf.made["x1"]?.log == ["pin 50x30", "reset", "feed A", "feed C"], "full: reset + feed; append: feed only")
        #expect(surf.made["x2"]?.log == ["pin 49x30", "reset", "feed B"])
        v.push(.members(tabId: "t1", members: [ViewMemberSize(terminalId: "x1", cols: 60, rows: 30)]))
        await until { s.surfaceIds == ["x1"] }
        #expect(surf.made["x2"]?.closed == true, "a member that left loses its surface")
        #expect(surf.made["x1"]?.log.last == "pin 60x30", "stream grids follow the member size")
    }

    /// Herdr's frames are complete synchronized repaints: a reset before each
    /// was applied on its own and Ghostty drew the blank screen in between (a
    /// flash per keystroke). No reset, ever, in rendered mode.
    /// OSC 52 forwarded by the backend (a program's copy, e.g. Codex in Herdr
    /// over ssh) reaches the system clipboard, unless Settings › Terminal says no.
    @Test func programClipboardWritesFollowTheSetting() async {
        let c = FakeViewClient()
        c.mode = .rendered
        let surf = Surfaces()
        // Its own clipboard: the app's shared one is set by any shell another test hosts (Settings › Terminal).
        let clipboard = ProgramClipboard()
        let s = TabTerminalSession(client: c, machineId: "m", tabId: "t1", makeSurface: surf.factory, clipboard: clipboard)
        var written: [String] = []
        clipboard.write = { written.append($0) }
        s.open(cols: 80, rows: 24)
        await until { s.phase == .open }
        let v = c.views[0]
        clipboard.allowed = true
        v.push(.clipboard(text: "copied in codex"))
        await until { !written.isEmpty }
        #expect(written == ["copied in codex"])
        clipboard.allowed = false
        v.push(.clipboard(text: "refused"))
        await until { clipboard.lastWrite?.text == "refused" }
        #expect(written == ["copied in codex"] && clipboard.lastWrite?.applied == false)
    }

    @Test func renderedFramesRepaintWithoutReset() async {
        let c = FakeViewClient()
        c.mode = .rendered
        let surf = Surfaces()
        let s = TabTerminalSession(client: c, machineId: "m", tabId: "t1", makeSurface: surf.factory)
        s.setTheme(TerminalThemeValue(appearance: "dark", foreground: "#ffffff", background: "#000000", palette: []))
        s.open(cols: 80, rows: 24)
        await until { s.phase == .open }
        let v = c.views[0]
        v.push(.output(terminalId: "x1", full: true, cols: 78, rows: 22, data: Data("F1".utf8)),
               .output(terminalId: "x1", full: false, cols: 78, rows: 21, data: Data("F2".utf8)))
        await until { s.outputs["x1"] == 2 }
        #expect(surf.made["x1"]?.log == ["pin 78x22", "feed F1", "pin 78x21", "feed F2"],
                "every rendered frame is a whole screen at its own size (letterboxed, never rescaled), fed without a reset")
        v.push(.reset(reopened: true), .output(terminalId: "x1", full: true, cols: 78, rows: 21, data: Data("F3".utf8)))
        await until { s.outputs["x1"] == 3 }
        #expect(surf.made["x1"]?.log.contains("reset") == false, "a reopen keeps the screen until the next frame repaints it")
        await until { !v.themes.isEmpty }
        #expect(v.themes.first?.appearance == "dark", "rendered views get the theme on open")
    }

    @Test func inputByModeAndSilentDrops() async {
        let c = FakeViewClient()
        let surf = Surfaces()
        var notices: [String] = []
        let s = TabTerminalSession(client: c, machineId: "m", tabId: "t1", makeSurface: surf.factory)
        s.onNotice = { t, m in notices.append("\(t): \(m)") }
        s.open(cols: 80, rows: 24)
        await until { s.phase == .open }
        let v = c.views[0]
        surf.made["x1"]!.send(.bytes(Data("ls\r".utf8)))
        surf.made["x1"]!.send(.automatic(Data("\u{1b}[?1;2c".utf8)))
        surf.made["x1"]!.send(.key(SemanticKey(key: "a")))
        #expect(v.inputs == ["bytes x1 ls\r", "auto x1 \u{1b}[?1;2c"], "a stream view takes encoded bytes; semantic keys are not its input")
        v.refuse = .notReady("recovering")
        surf.made["x1"]!.send(.bytes(Data("x".utf8)))
        #expect(notices.isEmpty, "keystrokes refused while recovering are dropped silently")
        #expect(s.inputsDropped == 2)
        v.refuse = nil
        s.setFocused(true)
        #expect(v.inputs.last == "focus true")
    }

    @Test func renderedPasteFailureIsANotice() async {
        let c = FakeViewClient()
        c.mode = .rendered
        let surf = Surfaces()
        var notices: [String] = []
        let s = TabTerminalSession(client: c, machineId: "m", tabId: "t1", makeSurface: surf.factory)
        s.onNotice = { t, m in notices.append("\(t): \(m)") }
        s.open(cols: 80, rows: 24)
        await until { s.phase == .open }
        let v = c.views[0]
        surf.made["x1"]!.send(.key(SemanticKey(key: "Enter")))
        surf.made["x1"]!.send(.bytes(Data("dropped".utf8)))
        surf.made["x1"]!.send(.paste("hello"))
        #expect(v.inputs == ["key x1 Enter", "paste x1 hello"], "Ghostty's own writes are dropped in rendered mode")
        v.push(.inputFailed(item: 1, reason: .outcomeUnknown, message: "?"))
        v.push(.inputFailed(item: 2, reason: .outcomeUnknown, message: "?"))
        await until { !notices.isEmpty }
        try? await Task.sleep(for: .milliseconds(20))
        #expect(notices == ["Paste: may not have arrived"], "only the failed one-shot action is shown, not the keystroke")
        v.refuse = .notReady("backlog")
        surf.made["x1"]!.send(.paste("again"))
        #expect(notices.count == 2)
    }

    @Test func renderedMouseFollowsReportingAndEveryOneShotFailureIsANotice() async {
        let c = FakeViewClient()
        c.mode = .rendered
        let surf = Surfaces()
        var notices: [String] = []
        let s = TabTerminalSession(client: c, machineId: "m", tabId: "t1", makeSurface: surf.factory)
        s.onNotice = { t, m in notices.append("\(t): \(m)") }
        s.open(cols: 80, rows: 24)
        await until { s.phase == .open }
        let v = c.views[0]
        let x1 = surf.made["x1"]!
        x1.send(.mouse(SemanticMouse(action: .down, button: 0, column: 3, row: 4)))
        #expect(v.inputs.isEmpty, "without mouse reporting the surface selects locally; nothing is sent")
        v.push(.inputMode(terminalId: "x1", mouse: true, reportAll: nil, sgrPixels: nil))
        await until { s.mouseReporting.contains("x1") }
        #expect(x1.log.last == "mouse true")
        x1.send(.mouse(SemanticMouse(action: .down, button: 0, column: 3, row: 4)))
        x1.send(.mouse(SemanticMouse(action: .move, column: 5, row: 5)))
        x1.send(.text("你"))
        #expect(v.inputs == ["mouse x1 down 3,4", "mouse x1 move 5,5", "text x1 你"])
        v.push(.inputFailed(item: 2, reason: .outcomeUnknown, message: ""),
               .inputFailed(item: 1, reason: .outcomeUnknown, message: ""),
               .inputFailed(item: 3, reason: .refused(code: "write_gate"), message: "raw"))
        await until { notices.count == 2 }
        #expect(notices == ["Click: may not have arrived", "Text input: refused by the terminal"],
                "clicks and committed text are one-shot; moves are not; no codes")
        v.refuse = .closed(code: "route_changed")
        x1.send(.paste("p"))
        #expect(notices.last == "Paste: not delivered: the terminal view ended")
        v.refuse = nil
        v.push(.reset(reopened: true))
        await until { s.mouseReporting.isEmpty }
        #expect(x1.log.suffix(2) == ["mouse false", "facts none"],
                "a reset clears the input modes until they come again, and the old epoch's frame facts")
        x1.send(.mouse(SemanticMouse(action: .wheelUp, column: 3, row: 4, lines: 3)))
        #expect(v.inputs.last == "mouse x1 wheelUp 3,4", "the wheel goes to Herdr without mouse reporting too (it scrolls its own history)")
    }

    /// The window's focused pane is the view's focused terminal (Herdr then
    /// focuses its pane and draws the tab's cursor there): sent once open, on
    /// every change, after a reopen and when the terminal joins the view;
    /// never twice in a row.
    @Test func focusedTerminalIsSentOnOpenChangeReopenAndJoin() async {
        let c = FakeViewClient()
        c.mode = .rendered
        c.members = [ViewMemberSize(terminalId: "x1", cols: 40, rows: 20), ViewMemberSize(terminalId: "x2", cols: 39, rows: 20)]
        let surf = Surfaces()
        let s = TabTerminalSession(client: c, machineId: "m", tabId: "t1", makeSurface: surf.factory)
        s.focusTerminal("x2")
        s.open(cols: 80, rows: 20)
        await until { s.phase == .open }
        let v = c.views[0]
        #expect(v.inputs == ["focus true x2"], "on open")
        s.focusTerminal("x2")
        s.focusTerminal("x1")
        #expect(v.inputs == ["focus true x2", "focus true x1"], "on change, not again for the same terminal")
        v.push(.reset(reopened: true))
        await until { s.resets == 1 }
        #expect(v.inputs.last == "focus true x1" && v.inputs.count == 3, "again after a reopen")
        s.focusTerminal("x3")
        #expect(v.inputs.count == 3, "a terminal not in the view yet is not sent")
        v.push(.members(tabId: "t1", members: c.members + [ViewMemberSize(terminalId: "x3", cols: 20, rows: 20)]))
        await until { v.inputs.count == 4 }
        #expect(v.inputs.last == "focus true x3", "sent when it joins (a split's new pane)")
        #expect(surf.made.count == 3)
    }

    @Test func resizeOnlyWhenChangedAndAfterOpen() async {
        let c = FakeViewClient()
        let surf = Surfaces()
        let s = TabTerminalSession(client: c, machineId: "m", tabId: "t1", makeSurface: surf.factory)
        s.open(cols: 80, rows: 24)
        s.resize(cols: 90, rows: 24)
        await until { s.phase == .open }
        let v = c.views[0]
        #expect(v.inputs == ["resize 90x24"], "a size change while opening is sent once open")
        s.resize(cols: 90, rows: 24)
        s.resize(cols: 1000, rows: 1)
        #expect(v.inputs == ["resize 90x24", "resize 500x2"])
        #expect(s.resizesSent == ["90x24", "500x2"])
    }

    /// The sidebar sliding out and back in: the grid laid out at the column's width every frame,
    /// its size reports going through `SlideReport` with `PaneAreaHold`'s change (as `PaneGrid`
    /// does), send one resize per slide, the end size, on its first frame.
    @Test func sidebarSlideSendsOneResize() async {
        let c = FakeViewClient()
        let surf = Surfaces()
        let s = TabTerminalSession(client: c, machineId: "m", tabId: "t1", makeSurface: surf.factory)
        let tree: LayoutTree = .split(.horizontal, ratio: 0.5, first: .pane("a"), second: .pane("b"))
        func cells(_ width: Double) -> (cols: Int, rows: Int) {
            PaneGeometry.viewSize(tree, areaWidth: width, areaHeight: 700, gap: 8, header: 40, inset: 6, cellWidth: 7.5, cellHeight: 16)
        }
        var hold = PaneAreaHold(sidebarVisible: true)
        hold.measured(area: 800, sidebar: 260, visible: true)
        let start = cells(800)
        s.open(cols: start.cols, rows: start.rows)
        await until { s.phase == .open }
        var report = SlideReport()
        /// The resizes sent by the end of the first frame, and by the end of the slide.
        func slide(visible: Bool, from: Double, to: Double, held: Bool) -> (first: Int, end: Int) {
            var first = 0
            for i in 0...20 {
                let available = from + (to - from) * Double(i) / 20
                hold.measured(area: available, visible: visible)
                let w = held ? report.width(measured: available, change: hold.change(visible: visible)) : available
                let size = cells(w)
                s.resize(cols: size.cols, rows: size.rows)
                if i == 0 { first = s.resizesSent.count }
            }
            hold.settle(visible: visible, area: to)
            let size = cells(report.width(measured: to, change: hold.change(visible: visible)))
            s.resize(cols: size.cols, rows: size.rows)
            return (first, s.resizesSent.count)
        }
        let collapse = slide(visible: false, from: 800, to: 1060, held: true)
        #expect(collapse.first == 1 && collapse.end == 1, "collapse: one resize, at the start")
        #expect(s.resizesSent.last == "\(cells(1060).cols)x\(cells(1060).rows)")
        let expand = slide(visible: true, from: 1060, to: 800, held: true)
        #expect(expand.first == 2 && expand.end == 2, "expand: one resize, at the start")
        #expect(s.resizesSent.last == "\(cells(800).cols)x\(cells(800).rows)")
        // Without the report every frame that crosses a cell was sent (the jank).
        _ = slide(visible: false, from: 800, to: 1060, held: false)
        #expect(s.resizesSent.count > 6)
    }

    @Test func resetAndRecovery() async {
        let c = FakeViewClient()
        let surf = Surfaces()
        let s = TabTerminalSession(client: c, machineId: "m", tabId: "t1", makeSurface: surf.factory)
        s.open(cols: 80, rows: 24)
        await until { s.phase == .open }
        let v = c.views[0]
        v.lock.withLock { v.description.viewId = "v2"; v.description.recoveries = 1 }
        v.push(.reset(reopened: true), .output(terminalId: "x1", full: true, cols: nil, rows: nil, data: Data("again".utf8)))
        await until { s.resets == 1 && s.outputs["x1"] == 1 }
        #expect(s.phase == .open, "a reopen is a repaint, not an end")
        #expect(s.viewId == "v2" && s.recoveries == 1)
        #expect(surf.made["x1"]?.log == ["pin 80x24", "facts none", "reset", "feed again"],
                "the reset event keeps the screen (no blank plate while recovering) and forgets the old epoch's frame facts; the new full output resets it")
    }

    @Test func finalCloseShowsReasonAndRetryReopens() async {
        let c = FakeViewClient()
        let surf = Surfaces()
        let s = TabTerminalSession(client: c, machineId: "m", tabId: "t1", makeSurface: surf.factory)
        s.open(cols: 80, rows: 24)
        await until { s.phase == .open }
        c.views[0].push(.closed(code: "target_gone", message: "the tab is gone"))
        await until { s.phase != .open }
        #expect(s.phase == .ended(code: "target_gone", message: "the tab is gone"))
        #expect(s.surfaceIds.isEmpty)
        s.retry()
        await until { s.phase == .open }
        #expect(c.opened.count == 2)
    }

    @Test func failedOpenEnds() async {
        let c = FakeViewClient()
        c.failOpen = .other("no route")
        let s = TabTerminalSession(client: c, machineId: "m", tabId: "t1", makeSurface: Surfaces().factory)
        s.open(cols: 80, rows: 24)
        await until { s.phase != .opening }
        if case .ended(let code, let message) = s.phase {
            #expect(code == "open_failed")
            #expect(message == "Yahui couldn’t open the terminal view.", "words, not the error's dump")
        } else { Issue.record("\(s.phase)") }
    }

    @Test func refusedOpenSaysWhyInWords() async {
        let c = FakeViewClient()
        c.failOpen = .closed(code: "forbidden")
        let s = TabTerminalSession(client: c, machineId: "m", tabId: "t1", makeSurface: Surfaces().factory)
        s.open(cols: 80, rows: 24)
        await until { s.phase != .opening }
        #expect(s.phase == .ended(code: "open_failed", message: "This device isn’t allowed to open terminals on this machine."))
        #expect(TabTerminalSession.openFailure(ViewInputError.closed(code: "no_route")) == "The machine is offline.")
    }

    @Test func poolClosesTheOldViewWhenTheTabChanges() async {
        let c = FakeViewClient()
        let surf = Surfaces()
        let pool = TerminalSessionPool(makeSurface: surf.factory)
        let a = pool.display(client: c, machineId: "m", tabId: "t1")!
        a.open(cols: 80, rows: 24)
        await until { a.phase == .open }
        #expect(pool.display(client: c, machineId: "m", tabId: "t1") === a, "the same tab keeps its view")
        let b = pool.display(client: c, machineId: "m", tabId: "t2")!
        await until { c.views[0].closes == 1 }
        #expect(c.views[0].closes == 1)
        #expect(a.phase == .idle)
        #expect(surf.made["x1"]?.released == true && surf.made["x1"]?.closed == false,
                "the terminal lives on: its surface is released (the app may keep its screen), not freed")
        b.open(cols: 80, rows: 24)
        await until { b.phase == .open }
        #expect(c.opened.map(\.tab) == ["t1", "t2"])
        pool.display(client: c, machineId: nil, tabId: nil)
        await until { c.views[1].closes == 1 }
        #expect(pool.current == nil)
        #expect(pool.closedSessions == 2)
    }

    /// A view that can be hidden stays connected while its tab is not shown:
    /// its surfaces keep taking output (hidden, not drawn), it sends nothing
    /// but the hide; shown again it is the same view, told once with the
    /// tab area's size, and the focused terminal follows.
    @Test func hiddenViewStaysConnectedAndIsShownAgain() async {
        let c = FakeViewClient()
        c.mode = .rendered
        c.visibility = true
        let surf = Surfaces()
        let pool = TerminalSessionPool(makeSurface: surf.factory)
        let a = pool.display(client: c, machineId: "m", tabId: "t1")!
        a.open(cols: 80, rows: 24)
        await until { a.phase == .open }
        a.focusTerminal("x1")
        let va = c.views[0]
        #expect(va.inputs == ["focus true x1"])
        let b = pool.display(client: c, machineId: "m", tabId: "t2")!
        #expect(a.hidden && pool.hidden.map(\.tabId) == ["t1"])
        #expect(va.closes == 0, "the hidden view stays connected")
        #expect(va.inputs == ["focus true x1", "visibility false"])
        #expect(surf.made["x1"]?.log.last == "hidden true")
        #expect(surf.made["x1"]?.released == false && surf.made["x1"]?.closed == false)
        // Output while hidden reaches the surface.
        va.push(.output(terminalId: "x1", full: true, cols: 79, rows: 24, data: Data("WHILE-HIDDEN".utf8)))
        await until { a.outputs["x1"] == 1 }
        #expect(surf.made["x1"]?.log.last == "feed WHILE-HIDDEN")
        // Hidden: no input, focus or resize goes out.
        a.send("x1", .text("NEVER"))
        a.setFocused(true)
        a.resize(cols: 80, rows: 24)
        #expect(va.inputs == ["focus true x1", "visibility false"])
        c.members = [ViewMemberSize(terminalId: "x2", cols: 80, rows: 24)]
        b.open(cols: 80, rows: 24)
        await until { b.phase == .open }

        // Shown again: the same session and view, drawn at once.
        #expect(pool.display(client: c, machineId: "m", tabId: "t1") === a)
        #expect(pool.current === a && pool.hidden.map(\.tabId) == ["t2"])
        #expect(surf.made["x1"]?.log.last == "hidden false")
        #expect(c.opened.map(\.tab) == ["t1", "t2"], "no new view")
        // The grid reports the tab area: same size, so no resize.
        a.resize(cols: 80, rows: 24)
        #expect(va.inputs == ["focus true x1", "visibility false", "visibility true", "focus true x1"])
        #expect(!a.hidden && a.shows == 1)
        a.send("x1", .text("typed"))
        #expect(va.inputs.last == "text x1 typed")
        // Hidden and shown with a changed area: the size goes out first.
        _ = pool.display(client: c, machineId: "m", tabId: "t2")
        _ = pool.display(client: c, machineId: "m", tabId: "t1")
        a.resize(cols: 90, rows: 30)
        #expect(Array(va.inputs.suffix(4)) == ["visibility false", "resize 90x30", "visibility true", "focus true x1"])
        // Without a size report the view is shown shortly after.
        _ = pool.display(client: c, machineId: "m", tabId: "t2")
        _ = pool.display(client: c, machineId: "m", tabId: "t1")
        await until { va.inputs.last == "focus true x1" && !a.hidden }
        #expect(Array(va.inputs.suffix(3)) == ["visibility false", "visibility true", "focus true x1"])
    }

    /// At most `maxHidden` hidden views: the least recently shown closes.
    /// A hidden view that ends by itself is forgotten (its tab closed: its
    /// surfaces go). Closing all closes the hidden views too.
    @Test func hiddenViewsAreBoundedAndForgottenWhenTheyEnd() async {
        let c = FakeViewClient()
        c.mode = .rendered
        c.visibility = true
        let surf = Surfaces()
        let pool = TerminalSessionPool(makeSurface: surf.factory)
        pool.maxHidden = 2
        for (i, t) in ["t1", "t2", "t3", "t4"].enumerated() {
            let s = pool.display(client: c, machineId: "m", tabId: t)!
            s.open(cols: 80, rows: 24)
            await until { s.phase == .open && c.views.count == i + 1 }
        }
        _ = pool.display(client: c, machineId: "m", tabId: "t5")
        #expect(pool.hidden.map(\.tabId) == ["t3", "t4"])
        await until { c.views[1].closes == 1 }
        #expect(c.views.map(\.closes) == [1, 1, 0, 0], "the two least recently shown closed")
        #expect(pool.evicted == 2)
        // Showing t3 makes it the most recent; t4's tab closes while hidden.
        _ = pool.display(client: c, machineId: "m", tabId: "t3")
        _ = pool.display(client: c, machineId: "m", tabId: "t5")
        #expect(pool.hidden.map(\.tabId) == ["t4", "t3"])
        c.views[3].push(.closed(code: "target_gone", message: "gone"))
        await until { pool.hidden.count == 1 }
        #expect(pool.hidden.map(\.tabId) == ["t3"])
        pool.closeAll()
        await until { c.views[2].closes == 1 }
        #expect(pool.hidden.isEmpty && pool.current == nil)
    }

    /// An older hub or source allows fewer views: an open refused with
    /// `resource_limit` closes the least recently shown hidden view and
    /// opens again. A view that cannot be hidden is closed as before.
    @Test func theViewLimitClosesAHiddenViewAndAViewWithoutVisibilityCloses() async {
        let c = FakeViewClient()
        c.mode = .rendered
        c.visibility = true
        c.maxOpen = 2
        let surf = Surfaces()
        let pool = TerminalSessionPool(makeSurface: surf.factory)
        for t in ["t1", "t2"] {
            let s = pool.display(client: c, machineId: "m", tabId: t)!
            s.open(cols: 80, rows: 24)
            await until { s.phase == .open }
        }
        let s3 = pool.display(client: c, machineId: "m", tabId: "t3")!
        s3.open(cols: 80, rows: 24)
        await until { s3.phase == .idle }
        #expect(pool.evicted == 1 && pool.hidden.map(\.tabId) == ["t2"])
        s3.open(cols: 80, rows: 24)
        await until { s3.phase == .open }
        #expect(c.opened.map(\.tab) == ["t1", "t2", "t3"])

        c.visibility = false
        c.maxOpen = nil
        let s4 = pool.display(client: c, machineId: "m", tabId: "t4")!
        s4.open(cols: 80, rows: 24)
        await until { s4.phase == .open }
        _ = pool.display(client: c, machineId: "m", tabId: "t1")
        await until { c.views.last?.closes == 1 }
        #expect(!pool.hidden.contains { $0.tabId == "t4" }, "a view without visibility is closed")
        #expect(surf.made["x1"]?.released == true)
    }

    @Test func closeWhileOpeningClosesTheLateView() async {
        let c = FakeViewClient()
        let s = TabTerminalSession(client: c, machineId: "m", tabId: "t1", makeSurface: Surfaces().factory)
        s.open(cols: 80, rows: 24)
        s.close()
        await until { c.views.first?.closes == 1 }
        #expect(c.views.first?.closes == 1)
        #expect(s.phase == .idle)
    }

    /// The iPhone's tab pager warms the neighbours' views: opened at the
    /// tab area's size, hidden once open (visibility false, nothing else
    /// sent), then shown like any hidden view; a tab shown while it still
    /// opens takes that session; at most two warm at once; closeAll closes them.
    @Test func neighboursWarmHiddenAndAreShownWithoutANewView() async {
        let c = FakeViewClient()
        c.visibility = true
        let surf = Surfaces()
        let pool = TerminalSessionPool(makeSurface: surf.factory)
        let a = pool.display(client: c, machineId: "m", tabId: "t1")!
        a.open(cols: 80, rows: 24)
        await until { a.phase == .open }
        pool.warm(client: c, machineId: "m", tabId: "t1", cols: 80, rows: 24)
        #expect(pool.warming.isEmpty, "the shown tab is not warmed")
        pool.warm(client: c, machineId: "m", tabId: "t2", cols: 70, rows: 20)
        pool.warm(client: c, machineId: "m", tabId: "t2", cols: 70, rows: 20)
        await until { pool.hidden.count == 1 }
        #expect(c.opened.map(\.tab) == ["t1", "t2"], "one view for the neighbour")
        #expect(c.opened.last?.cols == 70 && c.opened.last?.rows == 20)
        #expect(pool.warming.isEmpty && pool.hidden.map(\.tabId) == ["t2"])
        #expect(c.views[1].inputs == ["visibility false"], "hidden at once, nothing else sent")
        #expect(surf.made["x1"]?.log.contains("hidden true") == true)
        // Swiping to it shows the same view.
        let b = pool.display(client: c, machineId: "m", tabId: "t2")!
        #expect(b.phase == .open && c.opened.count == 2)
        #expect(pool.hidden.map(\.tabId) == ["t1"])
        // Warming again a hidden or shown tab does nothing.
        pool.warm(client: c, machineId: "m", tabId: "t1", cols: 80, rows: 24)
        #expect(pool.warming.isEmpty && c.opened.count == 2)
        // A tab shown while it still opens takes that session, and stays shown.
        c.visibility = false
        pool.warm(client: c, machineId: "m", tabId: "t3", cols: 80, rows: 24)
        let w = pool.warming.first
        #expect(w != nil)
        let s3 = pool.display(client: c, machineId: "m", tabId: "t3")
        #expect(s3 === w && pool.warming.isEmpty)
        await until { s3?.phase == .open }
        #expect(pool.current === s3 && !(s3?.hidden ?? true))
        // At most two at once: the oldest closes.
        pool.warm(client: c, machineId: "m", tabId: "t4", cols: 80, rows: 24)
        pool.warm(client: c, machineId: "m", tabId: "t5", cols: 80, rows: 24)
        pool.warm(client: c, machineId: "m", tabId: "t6", cols: 80, rows: 24)
        #expect(pool.warming.map(\.tabId) == ["t5", "t6"])
        pool.closeAll()
        #expect(pool.warming.isEmpty && pool.hidden.isEmpty && pool.current == nil)
        await until { c.views.allSatisfy { $0.closed } }
        let allClosed = c.views.allSatisfy { $0.closed }
        #expect(allClosed, "every view closed")
    }

    /// Quick swipes move past a neighbour whose view still opens: it stops (its view closed when it
    /// comes, never hidden); the other neighbour's goes on; a warmed view of a tab is kept.
    @Test func aNeighbourLeftBehindStopsOpening() async {
        let c = FakeViewClient()
        c.visibility = true
        let surf = Surfaces()
        let pool = TerminalSessionPool(makeSurface: surf.factory)
        let a = pool.display(client: c, machineId: "m", tabId: "t1")!
        a.open(cols: 80, rows: 24)
        await until { a.phase == .open }
        pool.warm(client: c, machineId: "m", tabId: "t2", cols: 80, rows: 24)
        pool.warm(client: c, machineId: "m", tabId: "t3", cols: 80, rows: 24)
        pool.cancelWarm(machineId: "m", tabId: "t2")
        #expect(pool.warming.map(\.tabId) == ["t3"])
        await until { pool.hidden.count == 1 && c.views.count == 3 && c.views.contains { $0.closed } }
        #expect(pool.hidden.map(\.tabId) == ["t3"], "only the neighbour still in the pager is kept")
        #expect(c.views.filter(\.closed).count == 1, "the left-behind view closed once it came")
        // Already warmed: cancelling leaves it hidden (a later swipe there shows it at once).
        pool.cancelWarm(machineId: "m", tabId: "t3")
        #expect(pool.hidden.map(\.tabId) == ["t3"])
        withExtendedLifetime(surf) {}
    }
}

@MainActor @Suite struct OneShotNoticeTests {
    @Test func clicksKeysAndFocusAreNeverReportedOnlyLostText() {
        #expect(TabTerminalSession.oneShotTitle(.mouse(SemanticMouse(action: .down, button: 0, column: 1, row: 1))) == nil)
        #expect(TabTerminalSession.oneShotTitle(.mouse(SemanticMouse(action: .up, button: 0, column: 1, row: 1))) == nil)
        #expect(TabTerminalSession.oneShotTitle(.paste("x")) != nil)
        #expect(TabTerminalSession.oneShotTitle(.text("x")) != nil)
    }
}
