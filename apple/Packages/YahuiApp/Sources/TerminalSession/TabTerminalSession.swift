import AppState
import Foundation
import Observation

/// What a terminal surface (a `TerminalSurfaceView` in the app, a fake in
/// tests) does for a session. Calls come in output order on the main actor;
/// the surface keeps that order on its own queue.
@MainActor public protocol TerminalSurface: AnyObject {
    /// Before a stream view's paint, at the grid pinned for it: the emulator starts from a clean
    /// state, as a new one does (a full reset: parser, modes, screens and the lines above the screen;
    /// the paint brings the history).
    func prepareRepaint()
    func feed(_ data: Data)
    /// Pins the emulator grid to the size the server reports.
    func pinGrid(cols: Int, rows: Int)
    func close()
    /// The session closed its view while the terminal lives on (another tab
    /// shown): the app may keep the surface and its screen for the next
    /// session of the terminal. Default: `close()`.
    func release()
    /// Rendered views: the program enabled mouse reporting (send semantic
    /// mouse events) or not (select locally). Stream views encode mouse
    /// reports in Ghostty and never get this.
    func setMouseReporting(_ on: Bool)
    /// The session's view was hidden (its tab is not shown; the view stays
    /// connected) or shown again: a hidden surface keeps taking output but
    /// is not drawn.
    func setHidden(_ hidden: Bool)
    /// Rendered views: where the frame fed next stands in its terminal
    /// (called before its `feed`); nil after a reset (the facts of the old
    /// epoch name nothing).
    func noteFrame(_ facts: TerminalFrameFacts?)
    /// How a copy asks the view for a selection's text (rendered views; the
    /// reader answers nil when the view does not read selections).
    func setSelectionReader(_ reader: TerminalSelectionReader?)
    /// Where the view's links go (a ⌘-click, its link menu) with their resolution and the text shown for
    /// them: the session's `link` for this terminal.
    func setLinkHandler(_ handler: TerminalLinkHandler?)
    /// What the view's links stand for before they are opened (its hovered link's pill, its link
    /// menus): the session's `resolveLink` for this terminal.
    func setLinkResolver(_ resolver: TerminalLinkResolver?)
}

extension TerminalSurface {
    public func noteFrame(_ facts: TerminalFrameFacts?) {}
    public func setSelectionReader(_ reader: TerminalSelectionReader?) {}
    public func setLinkHandler(_ handler: TerminalLinkHandler?) {}
    public func setLinkResolver(_ resolver: TerminalLinkResolver?) {}
    public func setMouseReporting(_ on: Bool) {}
    public func release() { close() }
    public func setHidden(_ hidden: Bool) {}
}

/// Input a surface produces, by mode (architecture §11.5).
public enum SurfaceInput: Equatable, Sendable {
    /// Rendered: a semantic key.
    case key(SemanticKey)
    /// Rendered: committed text (IME commits).
    case text(String)
    /// Rendered: a paste (one-shot: a failure is shown).
    case paste(String)
    /// Rendered: a mouse event while the program reports the mouse (a click is one-shot).
    case mouse(SemanticMouse)
    /// Stream: bytes Ghostty encoded from human input.
    case bytes(Data)
    /// Stream: Ghostty's automatic replies.
    case automatic(Data)
}

/// Makes the surface of a member terminal; `send` takes its input on the main actor.
public typealias SurfaceFactory = @MainActor (_ terminalId: String, _ mode: ViewMode,
                                              _ send: @escaping @MainActor (SurfaceInput) -> Void) -> any TerminalSurface

/// One `terminal.view` of a displayed tab, routed to one surface per member
/// terminal. The view opens with the size of the whole tab area in cells and
/// heals itself in the library (a reopen is one `reset` and a repaint here).
/// When the library gives up for the connection (no route in time), or an
/// open finds none, the terminal has not ended: the session keeps the
/// screens and opens again until the connection is back. It ends only when
/// this session closes it or for a final reason, shown with a Retry. Input
/// goes through the view's ordered queue from the main actor; refusals while
/// it recovers are dropped for keystrokes.
@MainActor @Observable public final class TabTerminalSession {
    public enum Phase: Equatable, Sendable {
        case idle
        case opening
        case open
        /// A final end (`target_gone`, `forbidden`, …) or a failed open: show the reason and Retry.
        case ended(code: String, message: String)
    }

    public let machineId: String
    public let tabId: String
    public private(set) var phase: Phase = .idle
    public private(set) var mode: ViewMode?
    public private(set) var members: [ViewMemberSize] = []
    public private(set) var viewId: String?
    public private(set) var recoveries = 0
    public private(set) var connected = true
    /// Member terminals that have a surface (the UI hosts these).
    public private(set) var surfaceIds: [String] = []
    /// The size last asked for (the whole tab area, in cells).
    public private(set) var size: (cols: Int, rows: Int)?
    /// Each terminal's own size as the grid draws it (protocol/terminal-sizes.md), the latest asked for.
    public private(set) var cells: [String: TerminalCells] = [:]

    // Diagnostics (the app's state dump, tests).
    public private(set) var opens = 0
    public private(set) var resets = 0
    public private(set) var outputs: [String: Int] = [:]
    public private(set) var inputsSent = 0
    public private(set) var inputsDropped = 0
    public private(set) var resizesSent: [String] = []
    /// Opens in a row that failed for the connection (reset when a view opens).
    public private(set) var offlineOpens = 0
    /// How long an open that failed for the connection waits, counted from its start, before the next
    /// (`offlineOpens` so far): one that waited for a route in the library goes again at once.
    @ObservationIgnored var reconnectPause: (Int) -> Duration = { n in .seconds(min(8, 1 << min(n - 1, 3))) }

    /// A failed one-shot action (title, message): a small non-blocking notice.
    @ObservationIgnored public var onNotice: (@MainActor (String, String) -> Void)?

    /// The view is hidden (its tab is not shown): still connected and taking
    /// output, but it acts on nothing in the backend (no size, focus or
    /// input) until shown again.
    public private(set) var hidden = false
    /// Hidden views and shows (diagnostics).
    public private(set) var hides = 0
    public private(set) var shows = 0
    /// A hidden session ended by itself (its tab closed, its connection
    /// lost): the pool forgets it.
    @ObservationIgnored public var onEnded: (@MainActor (TabTerminalSession) -> Void)?
    /// Opening was refused for the number of views (an older hub or source
    /// allows 8): true when the pool closed a hidden view to make room.
    @ObservationIgnored public var onLimit: (@MainActor () -> Bool)?
    /// The view opened (the pool hides a warmed session then).
    @ObservationIgnored public var onOpen: (@MainActor (TabTerminalSession) -> Void)?
    /// A member terminal's first output was drawn (latency traces: the pane's first screen).
    @ObservationIgnored public var onPainted: (@MainActor (String) -> Void)?
    /// A member terminal's link to open, copy or show the menu of (terminal, the text its one resolution
    /// found, which is what was shown for it if anything was: `link`; what the user asked).
    @ObservationIgnored public var onOpenLink: (@MainActor (String, String, LinkIntent) -> Void)?
    /// The trace the view's open carries (latency traces: the pane opened or created), read at the open.
    @ObservationIgnored public var trace: (@MainActor () -> String?)?
    /// The view takes `visibility` (from its description).
    @ObservationIgnored private var visibilitySupported = false
    /// The view reads selections from the terminal (from its description).
    public private(set) var readSelectionSupported = false
    /// The view sizes each terminal by `cells` (its open result's `terminal_sizes`).
    public private(set) var terminalSizesSupported = false
    /// Shown again; the view is told with the tab area's size.
    @ObservationIgnored private var showPending = false
    /// Asked to open; the view opens once the layout is at rest.
    @ObservationIgnored private var openPending = false
    /// Where the size waits while the layout moves (`LayoutRest`; nil: sent at once). An open, a
    /// resize and a show each wait for it, and go once with the size then.
    @ObservationIgnored public var rest: LayoutRest?
    /// The item id of the last visibility input (its failure is handled).
    @ObservationIgnored private var visibilityItem: UInt64?

    @ObservationIgnored private let client: any ClientAPI
    @ObservationIgnored private let makeSurface: SurfaceFactory
    @ObservationIgnored private var surfaces: [String: any TerminalSurface] = [:]
    @ObservationIgnored private var view: (any TerminalViewHandle)?
    @ObservationIgnored private var pump: Task<Void, Never>?
    @ObservationIgnored private var generation = 0
    @ObservationIgnored private var sentSize: (cols: Int, rows: Int)?
    /// Each terminal's size the view was given last (the open's, then each resize's).
    @ObservationIgnored private var sentCells: [String: TerminalCells] = [:]
    @ObservationIgnored private var oneShot: [UInt64: String] = [:]
    /// Terminals whose program enabled mouse reporting (rendered views).
    public private(set) var mouseReporting: Set<String> = []
    /// The view's theme: every open carries it, a change goes as the theme input.
    @ObservationIgnored private var theme: TerminalThemeValue
    /// The theme the view was given last (its open's, then each theme input's).
    @ObservationIgnored private var sentTheme: TerminalThemeValue?
    /// A theme input is on its way to the view: the next waits for it, so the view takes them in order.
    @ObservationIgnored private var themeInFlight = false

    /// Where a program's clipboard writes go (Settings › Terminal decides whether they apply).
    @ObservationIgnored private let clipboard: ProgramClipboard

    public init(client: any ClientAPI, machineId: String, tabId: String, theme: TerminalThemeValue, makeSurface: @escaping SurfaceFactory,
                clipboard: ProgramClipboard = .shared) {
        self.client = client
        self.clipboard = clipboard
        self.machineId = machineId
        self.tabId = tabId
        self.theme = theme
        self.makeSurface = makeSurface
        terminalId = nil
    }

    /// The terminal of a view of one terminal (nil: a tab's view). Its one member is that terminal,
    /// at its own size (`open`'s and `resize`'s `cols` × `rows`); no layout changes anywhere.
    public let terminalId: String?

    /// A view of one terminal, placed in a pane or not (the peek over the pane area). Its `tabId` is empty.
    public init(client: any ClientAPI, machineId: String, terminalId: String, theme: TerminalThemeValue,
                makeSurface: @escaping SurfaceFactory, clipboard: ProgramClipboard = .shared) {
        self.client = client
        self.clipboard = clipboard
        self.machineId = machineId
        tabId = ""
        self.terminalId = terminalId
        self.theme = theme
        self.makeSurface = makeSurface
    }

    public func surface(_ terminalId: String) -> (any TerminalSurface)? { surfaces[terminalId] }

    public func member(_ terminalId: String) -> ViewMemberSize? { members.first { $0.terminalId == terminalId } }

    // MARK: - Lifecycle

    /// Opens the view at `cols` × `rows` (the whole tab area) and each terminal at its own size
    /// (`terminals`, for a view that takes them), with the session's theme, unless open or opening, once
    /// the layout is at rest (at the sizes asked for last).
    public func open(cols: Int, rows: Int, terminals: [String: TerminalCells] = [:]) {
        size = Self.clamp(cols, rows)
        cells = terminals.mapValues { Self.clamp($0) }
        switch phase {
        case .open, .opening: return
        case .idle, .ended: break
        }
        openPending = true
        claim()
    }

    private func startOpen() {
        guard let s = size else { return }
        switch phase {
        case .open, .opening: return
        case .idle, .ended: break
        }
        phase = .opening
        generation += 1
        let gen = generation
        let (c, r) = s
        let cells = self.cells
        let theme = self.theme
        opens += 1
        let trace = self.trace?()
        let started = ContinuousClock.now
        pump = Task { [weak self, client, machineId, tabId, terminalId] in
            let view: any TerminalViewHandle
            do {
                view = try await TraceScope.$id.withValue(trace) {
                    if let terminalId {
                        return try await client.openTerminalView(machineId: machineId, terminalId: terminalId, cols: UInt16(c), rows: UInt16(r),
                                                                 theme: theme)
                    }
                    return try await client.openView(machineId: machineId, tabId: tabId, cols: UInt16(c), rows: UInt16(r), theme: theme,
                                                     terminals: cells)
                }
            } catch {
                guard let self, self.generation == gen else { return }
                let code: String? = if case .closed(let x)? = error as? ViewInputError { x } else { nil }
                if code == "resource_limit", self.onLimit?() == true {
                    // A hidden view was closed to make room: open again (the
                    // grid opens an idle session) once its close went out.
                    try? await Task.sleep(for: .milliseconds(300))
                    guard self.generation == gen else { return }
                    self.phase = .idle
                    return
                }
                if let code, Self.connectionLost(code) {
                    // No route to the machine (the library waited for one) or
                    // the connection dropped while opening: not an end. Open
                    // again, paced, until the connection is back.
                    self.offlineOpens += 1
                    let wait = self.reconnectPause(self.offlineOpens) - (ContinuousClock.now - started)
                    if wait > .zero { try? await Task.sleep(for: wait) }
                    guard self.generation == gen, let s = self.size else { return }
                    self.phase = .idle
                    self.open(cols: s.cols, rows: s.rows, terminals: self.cells)
                    return
                }
                self.phase = .ended(code: "open_failed", message: Self.openFailure(error))
                return
            }
            guard let self, self.generation == gen else {
                await view.close()
                return
            }
            self.attach(view, sentSize: (c, r), sentCells: cells, sentTheme: theme)
            while let batch = await view.nextEvents() {
                guard self.generation == gen else { break }
                for e in batch { self.handle(e) }
            }
            if self.generation == gen, self.phase == .open { self.phase = .idle }
        }
    }

    /// Why the view did not open, in words (no code, no error dump). An open
    /// that failed for the connection does not end (`connectionLost`).
    public nonisolated static func openFailure(_ error: any Error) -> String {
        if case .closed(let code)? = error as? ViewInputError {
            switch code {
            case "forbidden", "unauthorized", "unauthenticated": return L10n.t("plate.forbidden")
            case "not_found", "target_gone", "target_stale": return L10n.t("reason.notFound")
            default: break
            }
        }
        return L10n.t("plate.openFailed")
    }

    /// The path to the machine is down or moved, not the terminal: the codes
    /// the library reopens a view after (it ends one with them only when it
    /// found no route in time), and an open without a route (`no_route`) or
    /// whose hub connection dropped (`unreachable`).
    public nonisolated static func connectionLost(_ code: String) -> Bool {
        switch code {
        case "hub_disconnected", "runtime_offline", "machine_offline", "native_disconnected", "route_changed",
             "event_overflow", "resync_required", "no_route", "unreachable": true
        default: false
        }
    }

    /// Opens again after a final end (the placeholder's Retry).
    public func retry() {
        guard case .ended = phase, let s = size else { return }
        phase = .idle
        open(cols: s.cols, rows: s.rows, terminals: cells)
    }

    /// Closes the view (tab changed, window hidden, app in the background).
    public func close() {
        if let v = detach() { Task { await v.close() } }
    }

    /// Closes the view and waits until the library closed it (quitting).
    public func closeAndWait() async {
        if let v = detach() { await v.close() }
    }

    /// Ends the session here and hands over its view for the caller to close
    /// (quitting, where the caller waits outside the main actor).
    public func detachView() -> (any TerminalViewHandle)? { detach() }

    private func detach() -> (any TerminalViewHandle)? {
        let v = view
        generation += 1
        pump?.cancel()
        pump = nil
        view = nil
        // The terminals live on: their surfaces may be kept with their screens.
        for s in surfaces.values { s.release() }
        surfaces = [:]
        surfaceIds = []
        members = []
        mode = nil
        focusSent = nil
        viewId = nil
        sentSize = nil
        sentCells = [:]
        sentTheme = nil
        oneShot = [:]
        mouseReporting = []
        hidden = false
        showPending = false
        openPending = false
        rest?.cancel(self)
        visibilityItem = nil
        visibilitySupported = false
        readSelectionSupported = false
        terminalSizesSupported = false
        if case .ended = phase {} else { phase = .idle }
        return v
    }

    // MARK: - Hidden

    /// The view can stay connected while its tab is not shown.
    public var canHide: Bool { phase == .open && view != nil && visibilitySupported && !hidden }

    /// Hides the view instead of closing it (another tab shown, the window
    /// hidden): it stays connected and its surfaces keep taking output
    /// without being drawn. False when the view cannot be hidden (not open,
    /// or a backend, hub or source without it): the caller closes it.
    public func hide() -> Bool {
        if hidden && showPending {
            // Shown and left again before the view was told: it never left.
            showPending = false
            for s in surfaces.values { s.setHidden(true) }
            return true
        }
        guard canHide, let view else { return false }
        do {
            visibilityItem = try view.enqueueVisibility(false)
        } catch {
            return false
        }
        hidden = true
        showPending = false
        hides += 1
        // The backend told the native terminal the focus was lost.
        focusSent = nil
        for s in surfaces.values { s.setHidden(true) }
        return true
    }

    /// Shown again: the surfaces are drawn at once with what they took
    /// while hidden. The view itself is told on the tab area's next size
    /// report (`resize`), at the latest shortly after, with that size, so a
    /// changed area is one claim, not two; either waits for the layout's rest.
    public func prepareShow() {
        guard hidden, !showPending else { return }
        showPending = true
        for s in surfaces.values { s.setHidden(false) }
        Task { @MainActor [weak self] in
            try? await Task.sleep(for: .milliseconds(150))
            self?.claim()
        }
    }

    private func completeShow() {
        guard hidden, showPending, let view else { return }
        showPending = false
        // While hidden the backend keeps a size and applies it on showing.
        if resizeDue { sendResize() }
        do {
            visibilityItem = try view.enqueueVisibility(true)
        } catch {
            reopenFresh()
            return
        }
        hidden = false
        shows += 1
        sendTheme()
        sendFocusedTerminal()
    }

    /// The view could not be shown: a new one, as opening a tab. The
    /// surfaces are released (kept with their screens) for it.
    private func reopenFresh() {
        let s = size
        if let v = detach() { Task { await v.close() } }
        if let s { open(cols: s.cols, rows: s.rows, terminals: cells) }
    }

    private func attach(_ view: any TerminalViewHandle, sentSize: (cols: Int, rows: Int), sentCells: [String: TerminalCells],
                        sentTheme: TerminalThemeValue) {
        self.view = view
        self.sentSize = sentSize
        self.sentTheme = sentTheme
        themeInFlight = false
        let d = view.describe()
        terminalSizesSupported = d.terminalSizes
        // The open sized only its members (the source skips other terminals).
        self.sentCells = d.terminalSizes ? sentCells.filter { tid, _ in d.members.contains { $0.terminalId == tid } } : [:]
        mode = d.mode
        viewId = d.viewId
        recoveries = d.recoveries
        visibilitySupported = d.visibility
        readSelectionSupported = d.readSelection
        phase = .open
        offlineOpens = 0
        applyMembers(d.members)
        // A size and a theme asked for while opening.
        if resizeDue { claim() }
        sendTheme()
        sendFocusedTerminal()
        onOpen?(self)
    }

    // MARK: - Size, focus, theme

    /// The tab area changed (cells), and each terminal's own size as the grid draws it
    /// (`terminals`: every terminal it shows, folded and hidden ones left out); sent once the
    /// layout is at rest, and only when the tab area or a member's size differs from the one
    /// sent last. The library coalesces resizes.
    public func resize(cols: Int, rows: Int, terminals: [String: TerminalCells] = [:]) {
        size = Self.clamp(cols, rows)
        cells = terminals.mapValues { Self.clamp($0) }
        claim()
    }

    /// The members' own sizes to send (only for a view that takes them): each member terminal
    /// the grid draws, at the size it draws it.
    private var memberCells: [String: TerminalCells] {
        guard terminalSizesSupported else { return [:] }
        return cells.filter { tid, _ in members.contains { $0.terminalId == tid } }
    }

    /// The tab area or a member's own size differs from the one the view was given last.
    private var resizeDue: Bool {
        guard let s = size else { return false }
        return sentSize.map { $0 != s } ?? true || memberCells.contains { sentCells[$0.key] != $0.value }
    }

    /// The size asked for reaches the view (an open, a show, a resize) now, or once the layout
    /// is at rest; the newest claim replaces a waiting one.
    private func claim() {
        guard let rest else { claimNow(); return }
        rest.report(self) { [weak self] in self?.claimNow() }
    }

    private func claimNow() {
        if openPending {
            openPending = false
            startOpen()
            return
        }
        if showPending {
            completeShow()
            return
        }
        // Hidden: the size is sent when shown (the grid reports only the
        // shown tab, so this is rare).
        guard phase == .open, !hidden, resizeDue else { return }
        sendResize()
    }

    private func sendResize() {
        guard let view, let s = size else { return }
        let t = memberCells
        do {
            _ = try view.enqueueResize(cols: UInt16(s.cols), rows: UInt16(s.rows), terminals: t)
            sentSize = s
            sentCells.merge(t) { $1 }
            resizesSent.append((["\(s.cols)x\(s.rows)"] + t.sorted { $0.key < $1.key }.map { "\($0.key)=\($0.value.cols)x\($0.value.rows)" })
                .joined(separator: " "))
        } catch {
            // Recovering: the reopen uses the library's latest size; try again on the next change.
            inputsDropped += 1
        }
    }

    /// A pane of this tab was clicked or the window became key: this client
    /// takes the tab (Herdr's focus rule); false when the window resigns.
    public func setFocused(_ focused: Bool) {
        guard phase == .open, !hidden, let view else { return }
        do {
            // Focus follows the user's clicks and the window by itself: a focus
            // that did not arrive is never reported (the next click focuses again).
            _ = try view.enqueueFocus(focused, terminalId: nil)
            inputsSent += 1
        } catch {
            // Refused while recovering: the reopened view starts focused by the next click.
            inputsDropped += 1
        }
    }

    /// The member terminal that has this window's focus (the focused pane's).
    /// Sent with a focus whenever it changes, on every (re)open and when the
    /// terminal joins the view: Herdr makes its pane the tab's focused pane,
    /// where it draws the tab's one cursor.
    public private(set) var focusedTerminal: String?
    /// The focused terminal last sent in this view's current epoch.
    @ObservationIgnored private var focusSent: String?

    public func focusTerminal(_ terminalId: String?) {
        focusedTerminal = terminalId
        sendFocusedTerminal()
    }

    private func sendFocusedTerminal() {
        guard phase == .open, !hidden, let view, let tid = focusedTerminal, tid != focusSent,
              members.contains(where: { $0.terminalId == tid }) else { return }
        do {
            _ = try view.enqueueFocus(true, terminalId: tid)
            focusSent = tid
            inputsSent += 1
        } catch {
            // Recovering: sent again after the reopen.
            inputsDropped += 1
        }
    }

    /// The view's theme changed (the appearance, Settings › Terminal): every open carries it, and an
    /// open view takes it as its theme input, in either mode (a hidden one when shown again).
    public func setTheme(_ theme: TerminalThemeValue) {
        guard theme != self.theme else { return }
        self.theme = theme
        sendTheme()
    }

    /// One theme input at a time: while one is on its way, a change only updates `theme`, and when it returns the
    /// newest goes if it differs from the one sent.
    private func sendTheme() {
        guard phase == .open, !hidden, !themeInFlight, let view, theme != sentTheme else { return }
        let t = theme
        sentTheme = t
        themeInFlight = true
        let gen = generation
        Task { [weak self] in
            var refused = false
            do {
                try await view.setTheme(t)
            } catch {
                refused = true
            }
            guard let self else { return }
            // Refused (the view closed or did not take it), as a resize is: the library keeps the newest
            // theme for a reopen; the next change goes again.
            if refused { self.inputsDropped += 1 }
            // A view opened since has its own theme and nothing on its way.
            guard self.generation == gen else { return }
            self.themeInFlight = false
            self.sendTheme()
        }
    }

    // MARK: - Events

    func handle(_ e: ViewEventValue) {
        switch e {
        case let .output(tid, full, cols, rows, data, topRow, contentRevision):
            let s = surfaces[tid] ?? addSurface(tid)
            let first = outputs[tid] == nil
            outputs[tid, default: 0] += 1
            defer { if first { onPainted?(tid) } }
            if mode == .rendered {
                // Every rendered frame is a complete, synchronized repaint at the
                // frame's own size (Herdr's full redraw: it clears the screen and
                // draws every cell inside one synchronized update). No reset
                // before it: a reset is applied on its own and Ghostty drew the
                // blank screen in between, a flash on every keystroke.
                if let cols, let rows { s.pinGrid(cols: cols, rows: rows) }
                if topRow != nil || contentRevision != nil {
                    s.noteFrame(TerminalFrameFacts(topRow: topRow, contentRevision: contentRevision))
                }
            } else if full {
                // The frame starts the backend's paint of an attach (the terminal's history, then its
                // screen) at the terminal's size, in order with the bytes: the grid changes here, never
                // from the membership, and the emulator starts afresh for the paint of
                // every attach (protocol/terminal-sizes.md).
                if let cols, let rows { s.pinGrid(cols: cols, rows: rows) }
                s.prepareRepaint()
            } else if let cols, let rows {
                // A size change in the stream (the backend resized the terminal in place): the grid
                // changes here, between the bytes before and after it; the emulator reflows its
                // lines, nothing is cleared. The grid never changes when the client sends a size.
                s.pinGrid(cols: cols, rows: rows)
            }
            if full || !data.isEmpty { s.feed(data) }
        case let .members(_, ms):
            applyMembers(ms)
            sendFocusedTerminal()
            // A terminal the grid has a size for joined: it gets that size (once at rest).
            if phase == .open, !hidden, resizeDue { claim() }
        case let .reset(reopened):
            resets += 1
            // A reopened view is told the members' sizes again with its membership.
            if reopened { sentCells = [:] }
            // The surfaces keep their screens until the reopened view's first
            // frames repaint them (rendered: a full redraw; stream: a `full`
            // output resets first). Clearing them here left the plates blank
            // while the view recovered.
            focusSent = nil
            // Input modes come again with the new baseline.
            for id in mouseReporting { surfaces[id]?.setMouseReporting(false) }
            mouseReporting = []
            // Rows of the old epoch name nothing in the new one.
            for s in surfaces.values { s.noteFrame(nil) }
            if let view {
                let d = view.describe()
                viewId = d.viewId
                recoveries = d.recoveries
                readSelectionSupported = d.readSelection
                terminalSizesSupported = d.terminalSizes
            }
            sendFocusedTerminal()
        case let .inputFailed(item, _, _) where item == visibilityItem:
            // Hiding or showing did not apply: a hidden view is closed (as
            // without hidden views), a shown one is opened again.
            visibilityItem = nil
            if hidden {
                if let v = detach() { Task { await v.close() } }
                onEnded?(self)
            } else {
                reopenFresh()
            }
        case let .inputFailed(item, reason, message):
            if let title = oneShot.removeValue(forKey: item) {
                onNotice?(title, Self.describe(reason, message))
            }
        case let .connection(c):
            connected = c
        case let .inputMode(tid, mouse, _, _):
            guard let mouse else { break }
            let ids = tid.map { [$0] } ?? Array(surfaces.keys)
            for id in ids {
                if mouse { mouseReporting.insert(id) } else { mouseReporting.remove(id) }
                surfaces[id]?.setMouseReporting(mouse)
            }
        case let .closed(code, message):
            guard code != "closed" else { return }
            if hidden || code.hasPrefix("hidden_view_") {
                // A hidden view ended by itself: its tab closed (the surfaces
                // go), its connection was lost or Herdr moved it (the screens
                // are kept, and showing the tab opens a new view).
                let wasHidden = hidden
                if code == "target_gone" {
                    for s in surfaces.values { s.close() }
                    surfaces = [:]
                }
                _ = detach()
                if wasHidden { onEnded?(self) }
                return
            }
            if Self.connectionLost(code) {
                // Shown, and the library found no route in time: the terminal
                // lives on. The screens are kept and a new view opens, which
                // waits for the connection.
                let s = size
                _ = detach()
                if let s { open(cols: s.cols, rows: s.rows, terminals: cells) }
                return
            }
            for s in surfaces.values { s.close() }
            surfaces = [:]
            surfaceIds = []
            view = nil
            phase = .ended(code: code, message: message)
        case let .clipboard(text):
            clipboard.programWrote(text)
        case .other:
            break
        }
    }

    private func applyMembers(_ ms: [ViewMemberSize]) {
        members = ms
        for m in ms where surfaces[m.terminalId] == nil { addSurface(m.terminalId) }
        for (id, s) in surfaces where !ms.contains(where: { $0.terminalId == id }) {
            s.close()
            surfaces[id] = nil
        }
        surfaceIds = ms.map(\.terminalId).filter { surfaces[$0] != nil }
    }

    @discardableResult
    private func addSurface(_ tid: String) -> any TerminalSurface {
        let s = makeSurface(tid, mode ?? .stream) { [weak self] input in self?.send(tid, input) }
        surfaces[tid] = s
        s.setSelectionReader { [weak self] request in await self?.readSelection(tid, request) }
        s.setLinkHandler { [weak self] hit, resolution, shown, intent in
            guard let self else { return false }
            return await self.link(tid, hit, resolution, shown: shown, intent)
        }
        s.setLinkResolver { [weak self] hit in
            self?.resolveLink(terminalId: tid, hit) ?? TerminalLinkResolution(hit: hit, text: hit.text)
        }
        if mouseReporting.contains(tid) { s.setMouseReporting(true) }
        if hidden && !showPending { s.setHidden(true) }
        if !surfaceIds.contains(tid) { surfaceIds.append(tid) }
        return s
    }

    // MARK: - Copy

    /// The text of a selection as the terminal holds it (wrapped lines
    /// joined), when the view reads selections; nil: copy the drawn text.
    public func readSelection(_ terminalId: String, _ request: TerminalSelectionRequest) async -> String? {
        guard phase == .open, readSelectionSupported, mode == .rendered, let view else { return nil }
        return await view.readSelection(terminalId: terminalId, request)
    }

    // MARK: - Links

    /// A link of a member terminal's view acted on: its one resolution (`resolution`: the one whose text was shown
    /// for it, or that the action waited for; nil, or one of another hit: one made now), never resolved again, and
    /// the text shown for it (`shown`; nil: nothing was shown, the user acted on the terminal's drawn text, which
    /// the resolution read). The text that resolution found goes to `onOpenLink` while the cells under it are still
    /// those it was read from (since the hit was taken), and when a text was shown, only if it is exactly that text
    /// (the view never shows another: it shows only its resolution's answer). → Whether it went. Links are not input:
    /// they go out whatever the view's state.
    public func link(_ terminalId: String, _ hit: TerminalLinkHit, _ resolution: TerminalLinkResolution?, shown: String?,
                     _ intent: LinkIntent) async -> Bool {
        let r = resolution.flatMap { $0.hit == hit ? $0 : nil } ?? resolveLink(terminalId: terminalId, hit)
        let found = await r.value
        guard drawnCells(terminalId, hit, found.joined) == found.cells, shown == nil || shown == found.joined.text else { return false }
        onOpenLink?(terminalId, found.joined.text, intent)
        return true
    }

    /// A link's one resolution (`TerminalLinkResolution`): the hit's text, or for a plain link a rendered view
    /// found at a row's edge, the whole link the terminal wrapped across the rows around (`WrappedLink`: two reads
    /// of the terminal's own lines at the frame the surface shows; the hit's text when a read is refused or late,
    /// or the frame moved meanwhile). Known at once when there is nothing to read. A new resolution each time.
    public func resolveLink(terminalId: String, _ hit: TerminalLinkHit) -> TerminalLinkResolution {
        let alone = WrappedLink.Joined(link: hit.text)
        let atHit = drawnCells(terminalId, hit, alone)
        guard phase == .open, mode == .rendered, readSelectionSupported, let view,
              let frame = surfaces[terminalId] as? any TerminalFrameSource, let grid = frame.grid,
              let facts = frame.frameFacts,
              let reads = WrappedLink.reads(hit, cols: grid.cols, rows: grid.rows, facts: facts)
        else { return TerminalLinkResolution(hit: hit, found: .now(LinkFound(joined: alone, cells: atHit))) }
        return TerminalLinkResolution(hit: hit, found: .later(Task { @MainActor [weak self] in
            let answers = await WrappedLink.within(WrappedLink.deadline) {
                async let before = view.readSelection(terminalId: terminalId, reads.before)
                async let after = view.readSelection(terminalId: terminalId, reads.after)
                return await (before, after)
            }
            let joined = WrappedLink.join(hit, cols: grid.cols, asked: facts, shown: frame.frameFacts,
                                          before: answers?.0, after: answers?.1)
            // The hit's cells as they were when it was taken; the rows around as the reads found them (joined only
            // while the frame is the one asked about).
            let around = self.map { Array($0.drawnCells(terminalId, hit, joined).dropFirst()) } ?? []
            return LinkFound(joined: joined, cells: atHit + around)
        }))
    }

    /// The cells drawn under `joined` on the terminal's surface now (`WrappedLink.cells`); none for a surface
    /// that does not tell what it draws.
    private func drawnCells(_ terminalId: String, _ hit: TerminalLinkHit, _ joined: WrappedLink.Joined) -> [String?] {
        guard let frame = surfaces[terminalId] as? any TerminalFrameSource else { return [] }
        let grid = frame.grid ?? (cols: hit.end.col + 1, rows: hit.end.row + 1)
        return WrappedLink.cells(joined, hit: hit, cols: grid.cols, rows: grid.rows) { frame.drawnText(from: $0, to: $1) }
    }

    // MARK: - Input

    /// One input from a surface, in order, through the view's queue.
    public func send(_ terminalId: String, _ input: SurfaceInput) {
        let title = Self.oneShotTitle(input)
        // Typed right after the tab was shown: the view is told first (in
        // input order), so the input is not refused as hidden.
        if showPending { completeShow() }
        guard phase == .open, !hidden, let view, let mode else {
            inputsDropped += 1
            if let title { onNotice?(title, L10n.t("input.notReady")) }
            return
        }
        do throws(ViewInputError) {
            let item: UInt64
            switch (mode, input) {
            case (.rendered, .key(let k)): item = try view.enqueueKey(terminalId: terminalId, key: k)
            case (.rendered, .text(let t)): item = try view.enqueueText(terminalId: terminalId, text: t)
            case (.rendered, .paste(let t)): item = try view.enqueuePaste(terminalId: terminalId, text: t)
            case (.rendered, .mouse(let m)):
                // The wheel always (Herdr scrolls its history, or reports it, or
                // sends arrows on an alternate screen); buttons, drags and moves
                // only while the program reports the mouse (otherwise the surface
                // selects locally).
                guard m.action.isWheel || mouseReporting.contains(terminalId) else { inputsDropped += 1; return }
                item = try view.enqueueMouse(terminalId: terminalId, mouse: m)
            case (.stream, .bytes(let d)): item = try view.enqueueBytes(terminalId: terminalId, data: d)
            case (.stream, .automatic(let d)): item = try view.enqueueAutomatic(terminalId: terminalId, data: d)
            default:
                // Not this mode's input (Ghostty's writes in rendered mode, semantic keys in stream mode).
                inputsDropped += 1
                return
            }
            if let title { oneShot[item] = title }
            inputsSent += 1
        } catch {
            inputsDropped += 1
            // Keystrokes and clicks refused while the view recovers are dropped
            // silently; one-shot actions (a paste, committed text) are reported.
            if let title { onNotice?(title, Self.describe(error)) }
        }
    }

    /// The title of a one-shot action whose failure is shown (text the user would
    /// otherwise lose: a paste, committed text); nil for keystrokes, clicks and
    /// other streamed input, which are dropped silently while the view recovers
    /// (a click during a reconnect is simply clicked again; reporting each one
    /// stacked a notice per click).
    static func oneShotTitle(_ input: SurfaceInput) -> String? {
        switch input {
        case .paste: return L10n.t("input.paste")
        case .text: return L10n.t("input.text")
        case .key, .mouse, .bytes, .automatic: return nil
        }
    }

    // MARK: - Helpers

    static func clamp(_ cols: Int, _ rows: Int) -> (cols: Int, rows: Int) {
        (min(500, max(2, cols)), min(300, max(2, rows)))
    }

    nonisolated static func clamp(_ c: TerminalCells) -> TerminalCells {
        TerminalCells(cols: min(500, max(2, c.cols)), rows: min(300, max(2, c.rows)))
    }

    /// Words for people: never a code.
    static func describe(_ e: ViewInputError) -> String {
        switch e {
        case .notReady: L10n.t("input.notReady")
        case .closed: L10n.t("input.viewClosed")
        case .invalid, .other: L10n.t("input.notDelivered")
        }
    }

    static func describe(_ r: InputFailureReason, _ message: String) -> String {
        switch r {
        case .notReady: L10n.t("input.notReady")
        case .outcomeUnknown: L10n.t("input.unknown")
        case .refused: L10n.t("input.refused")
        case .viewClosed: L10n.t("input.viewClosed")
        case .invalid, .other: L10n.t("input.notDelivered")
        }
    }

    /// The client this session's view belongs to.
    public var clientId: ObjectIdentifier { ObjectIdentifier(client as AnyObject) }
}

/// The sessions of one window: the displayed tab's (`current`) and the
/// hidden ones of tabs shown recently.
/// Changing the tab, or hiding the window or the app, hides the
/// displayed tab's view when the view can stay connected (it keeps taking
/// output and acts on nothing), and closes it otherwise. Showing a tab
/// whose view is hidden shows that view. At most `maxHidden` hidden views,
/// the least recently shown closes first; a hidden view that ends by itself
/// (its tab closed) is forgotten; `closeAll` closes every view.
@MainActor @Observable public final class TerminalSessionPool {
    public private(set) var current: TabTerminalSession?
    /// Hidden sessions, least recently shown first.
    public private(set) var hidden: [TabTerminalSession] = []
    /// How many views stay connected while hidden.
    @ObservationIgnored public var maxHidden = 16
    /// Views closed by the pool (diagnostics).
    public private(set) var closedSessions = 0
    /// Hidden views closed to stay within `maxHidden` or the view limit (diagnostics).
    public private(set) var evicted = 0
    @ObservationIgnored private let makeSurface: SurfaceFactory
    @ObservationIgnored public var onNotice: (@MainActor (String, String) -> Void)?
    /// Latency traces: the trace a tab's view opens for (machine, tab), and a terminal's first
    /// screen drawn (machine, terminal). `follow(_:)` sets both.
    @ObservationIgnored public var traceFor: (@MainActor (String, String) -> String?)?
    @ObservationIgnored public var onPainted: (@MainActor (String, String) -> Void)?
    /// A terminal's link to open, copy or show the menu of, from any session here: machine,
    /// terminal, the link's text as its one resolution found it (`TabTerminalSession.link`), what the user asked.
    @ObservationIgnored public var onOpenLink: (@MainActor (String, String, String, LinkIntent) -> Void)?
    /// The gate every session's size passes (`TabTerminalSession.rest`), set before the first one is made.
    @ObservationIgnored public var rest: LayoutRest?

    public init(makeSurface: @escaping SurfaceFactory) { self.makeSurface = makeSurface }

    /// The model's traces: the views carry the trace of the pane they open for and say when a
    /// terminal's first screen was drawn.
    public func follow(_ traces: TraceBook) {
        traceFor = { [weak traces] m, t in traces?.viewTrace(machineId: m, tabId: t) }
        onPainted = { [weak traces] m, t in traces?.terminalPainted(machineId: m, terminalId: t) }
    }

    /// A tab's terminal has its screen drawn in a session kept here (shown or hidden): showing it waits for nothing.
    public func drawn(machineId: String, tabId: String, terminalId: String) -> Bool {
        ([current].compactMap { $0 } + hidden).contains {
            $0.machineId == machineId && $0.tabId == tabId && $0.phase == .open && ($0.outputs[terminalId] ?? 0) > 0
        }
    }

    /// The tab to show now (nil: none, or the window is hidden), with the screen's terminal theme
    /// (a new view opens with it; a kept one takes it).
    @discardableResult
    public func display(client: (any ClientAPI)?, machineId: String?, tabId: String?, theme: TerminalThemeValue) -> TabTerminalSession? {
        guard let client, let machineId, let tabId else {
            parkCurrent()
            return nil
        }
        if let c = current, c.machineId == machineId, c.tabId == tabId {
            c.setTheme(theme)
            return c
        }
        parkCurrent()
        let cid = ObjectIdentifier(client as AnyObject)
        if let i = hidden.firstIndex(where: { $0.machineId == machineId && $0.tabId == tabId && $0.clientId == cid }) {
            let s = hidden.remove(at: i)
            current = s
            s.setTheme(theme)
            s.prepareShow()
            return s
        }
        if let i = warming.firstIndex(where: { $0.machineId == machineId && $0.tabId == tabId && $0.clientId == cid }) {
            // Still opening in the background: it is the shown one now.
            let s = warming.remove(at: i)
            s.onOpen = nil
            current = s
            s.setTheme(theme)
            return s
        }
        let s = make(client: client, machineId: machineId, tabId: tabId, theme: theme)
        current = s
        return s
    }

    /// Sessions opening for a tab next to the shown one (the iPhone's tab
    /// pager draws the neighbour's real terminal while the capsule is
    /// dragged): hidden as soon as they are open, then like any hidden view.
    public private(set) var warming: [TabTerminalSession] = []
    /// How many sessions may be warming at once (the two neighbours).
    @ObservationIgnored public var maxWarming = 2

    /// Opens a tab's view in the background at `cols` × `rows` (the tab area
    /// it would have when shown) and hides it once open, unless the tab is
    /// shown, hidden or warming already. Needs views that can be hidden:
    /// one that cannot is closed once open (the neighbour then shows the
    /// terminal's kept screen, if any).
    public func warm(client: (any ClientAPI)?, machineId: String, tabId: String, cols: Int, rows: Int, theme: TerminalThemeValue,
                     terminals: [String: TerminalCells] = [:]) {
        guard let client else { return }
        let cid = ObjectIdentifier(client as AnyObject)
        func same(_ s: TabTerminalSession) -> Bool { s.machineId == machineId && s.tabId == tabId && s.clientId == cid }
        if let c = current, same(c) { return }
        if hidden.contains(where: same) { return }
        warming.removeAll { s in
            if case .ended = s.phase { s.onOpen = nil; return true }
            return false
        }
        if warming.contains(where: same) { return }
        while warming.count >= maxWarming {
            let s = warming.removeFirst()
            s.onOpen = nil
            s.close()
            closedSessions += 1
        }
        let s = make(client: client, machineId: machineId, tabId: tabId, theme: theme)
        s.onOpen = { [weak self] s in self?.warmed(s) }
        warming.append(s)
        s.open(cols: cols, rows: rows, terminals: terminals)
    }

    /// The tab is no longer a neighbour (the pager moved on): a view of it
    /// still opening stops (closed, also when it opens late); one already
    /// open stays hidden like any.
    public func cancelWarm(machineId: String, tabId: String) {
        let gone = warming.filter { $0.machineId == machineId && $0.tabId == tabId }
        guard !gone.isEmpty else { return }
        warming.removeAll { s in gone.contains { $0 === s } }
        for s in gone {
            s.onOpen = nil
            s.close()
            closedSessions += 1
        }
    }

    /// A warming session opened: hidden (kept connected), or closed.
    private func warmed(_ s: TabTerminalSession) {
        guard let i = warming.firstIndex(where: { $0 === s }) else { return }
        warming.remove(at: i)
        s.onOpen = nil
        if s.hide() {
            hidden.append(s)
            while hidden.count > maxHidden { _ = evictOldest() }
        } else {
            s.close()
            closedSessions += 1
        }
    }

    private func make(client: any ClientAPI, machineId: String, tabId: String, theme: TerminalThemeValue) -> TabTerminalSession {
        let s = TabTerminalSession(client: client, machineId: machineId, tabId: tabId, theme: theme, makeSurface: makeSurface)
        s.rest = rest
        s.onNotice = { [weak self] t, m in self?.onNotice?(t, m) }
        s.trace = { [weak self] in self?.traceFor?(machineId, tabId) }
        s.onPainted = { [weak self] tid in self?.onPainted?(machineId, tid) }
        s.onOpenLink = { [weak self] tid, text, intent in self?.onOpenLink?(machineId, tid, text, intent) }
        s.onEnded = { [weak self] s in self?.forget(s) }
        s.onLimit = { [weak self] in self?.evictOldest() ?? false }
        return s
    }

    /// The displayed session leaves the screen (no screen shows the pool's view): hidden when its
    /// view can stay connected, else closed.
    public func parkCurrent() {
        guard let c = current else { return }
        current = nil
        if c.hide() {
            hidden.append(c)
            while hidden.count > maxHidden { _ = evictOldest() }
        } else {
            c.close()
            closedSessions += 1
        }
    }

    /// Closes the least recently shown hidden view; false when there is none.
    private func evictOldest() -> Bool {
        guard !hidden.isEmpty else { return false }
        let s = hidden.removeFirst()
        s.close()
        closedSessions += 1
        evicted += 1
        return true
    }

    /// A hidden session ended by itself.
    private func forget(_ s: TabTerminalSession) {
        hidden.removeAll { $0 === s }
        warming.removeAll { $0 === s }
    }

    public func closeCurrent() {
        guard let c = current else { return }
        c.close()
        current = nil
        closedSessions += 1
    }

    /// Closes every view of a tab, shown, hidden or still opening, with any size it waits to claim
    /// (the window draws none of the tab's terminals). Closed, not hidden: a hidden view keeps the
    /// tab's size in the runtime; a closed one leaves it to the clients still viewing the tab.
    public func closeTab(machineId: String, tabId: String) {
        func same(_ s: TabTerminalSession) -> Bool { s.machineId == machineId && s.tabId == tabId }
        if let c = current, same(c) { closeCurrent() }
        let gone = hidden.filter(same) + warming.filter(same)
        guard !gone.isEmpty else { return }
        hidden.removeAll(where: same)
        warming.removeAll(where: same)
        for s in gone {
            s.onOpen = nil
            s.close()
            closedSessions += 1
        }
    }

    /// Closes every view, shown and hidden (the client changed or went away).
    public func closeAll() {
        closeCurrent()
        closeWarming()
        let h = hidden
        hidden = []
        for s in h {
            s.close()
            closedSessions += 1
        }
    }

    /// Closes the views still opening in the background.
    public func closeWarming() {
        let w = warming
        warming = []
        for s in w {
            s.onOpen = nil
            s.close()
            closedSessions += 1
        }
    }

    /// Ends the current session and hands over its view to close (quitting).
    public func detachCurrent() -> (any TerminalViewHandle)? {
        guard let c = current else { return nil }
        current = nil
        closedSessions += 1
        return c.detachView()
    }

    /// Ends every session, shown and hidden, and hands over their views to
    /// close (quitting).
    public func detachAll() -> [any TerminalViewHandle] {
        var out: [any TerminalViewHandle] = []
        if let v = detachCurrent() { out.append(v) }
        let h = hidden + warming
        warming = []
        hidden = []
        for s in h {
            closedSessions += 1
            if let v = s.detachView() { out.append(v) }
        }
        return out
    }

    /// Closes the current view and waits for it.
    public func closeCurrentAndWait() async {
        guard let c = current else { return }
        current = nil
        closedSessions += 1
        await c.closeAndWait()
    }
}
