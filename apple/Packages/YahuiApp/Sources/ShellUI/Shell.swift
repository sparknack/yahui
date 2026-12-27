#if os(macOS)
import AppKit
#else
import UIKit
#endif
import AppState
import ChatHost
import DesignSystem
import Observation
import PaneLayout
import SwiftUI
import TerminalKit
import TerminalSession

/// What one main window needs beyond the stores: the Ghostty runtime and
/// the surfaces it draws, the displayed tab's terminal session, the gap
/// drag, and whether the window can be seen. The displayed tab's view is
/// shown only while the window is visible and the app is not hidden;
/// otherwise it is hidden (kept connected) or closed. A tab the window draws
/// no terminal of has no view at all (`AppModel.drawsTerminal`).
///
/// The Mac's window has surfaces and a session pool of its own. On iOS the
/// iPad's window shares the app's one runtime, surfaces and pool with the
/// iPhone's screens (`init(model:surfaces:sessions:)`): one shell for the
/// app's life, shown or not as the size class changes (`shown`).
@MainActor @Observable public final class Shell {
    public let model: AppModel
    public let runtime: GhosttyRuntime
    public let surfaces: SurfaceRegistry
    public let pool: TerminalSessionPool
    /// The pool as the screens that show it take turns (on the Mac this window is the only one).
    public let sessions: SharedSessionPool
    public let ratioDrag: RatioDrag
    /// Its window's identifier: `yahui-main` for the app's window; the Test Run window's shell has its own.
    public let windowIdentifier: String
    public static let mainWindowIdentifier = "yahui-main"
    /// The app's main window: its shell owns the app-wide state (the terminal runtime's config, programs'
    /// clipboard writes, the Dock badge) and the menu bar acts on it. Another shell (Test Run) draws its
    /// own model and leaves those alone.
    public var ownsAppState: Bool { windowIdentifier == Self.mainWindowIdentifier }
    /// The app is hidden (⌘H) or the window minimized or fully covered. The model's window follows
    /// (`WindowState.windowVisible`: what is on screen, OnScreen.swift).
    public var appHidden = false { didSet { tellWindowVisible() } }
    public var windowOccluded = false { didSet { tellWindowVisible() } }
    public var windowMiniaturized = false { didSet { tellWindowVisible() } }
    /// The Mac's window is key (WindowChrome follows it). The model's window follows (`WindowState.windowActive`:
    /// a `done` on screen is looked at only then, SeenMarks.swift). The iPhone and iPad set that from the scene's phase.
    public var windowKey = false {
        didSet { if model.window.windowActive != windowKey { model.window.windowActive = windowKey } }
    }
    /// The window is the app's screen. iOS: false while the iPhone's screens show in its place (a
    /// compact width: the Duo folded, a narrow window); its view is then hidden, unless they show
    /// the shared pool's view by then. The model's `windowVisible` is not this window's to say
    /// then. Always true on the Mac.
    public var shown: Bool {
        didSet {
            guard shown != oldValue else { return }
            // The grid's size is unknown until it reports again.
            if !shown { paneArea = nil }
            syncDisplay()
        }
    }
    /// The main window is in full screen: no traffic lights to clear, no toolbar (a toolbar drew a black band
    /// over the top when the menu bar slid down).
    public var windowFullScreen = false
    /// In full screen, how far the revealed menu bar reaches over the window: the content moves down by it
    /// (animated), so it starts right under the menu bar (`FullScreenReveal`).
    public var fullScreenTopInset: CGFloat = 0
    /// In full screen, the traffic lights while they are revealed over the content's top row (window content
    /// coordinates, top-left origin); the rows under them keep their place free (`TopRow`).
    public var fullScreenLights: CGRect?
    /// The sidebar's search text (this window's; not saved): it narrows the list under any filter.
    public var sidebarSearch = ""
    /// Search's palette shows (⇧⌘F; `SearchPaletteOverlay`).
    public var searchOpen = false
    /// The palette's list for an empty field (Tab switches), kept while the app runs.
    public var searchList: SearchList = .recent
    /// Bumped by the Search command where the window has no palette (iPad): the keyboard goes into the search field
    /// of the home in its sidebar.
    public internal(set) var searchRequest = 0
    /// Where the keyboard was when the palette opened (it goes back there when the palette closes unused).
    @ObservationIgnored var searchReturnArea: FocusArea?
    /// What the sidebar's list does next with the keyboard: its field's ↓ and Return, a row shown from Search.
    var sidebarListRequest: SidebarListRequest?
    /// The terminal theme the window's views open with and take (`applyTheme`); nil until the window gave it.
    public private(set) var terminalTheme: TerminalThemeValue?
    #if os(macOS)
    @ObservationIgnored let aliases = ShortcutAliases()
    /// The toast stack's child panel (above sheets).
    @ObservationIgnored let toastPanel = ToastPanel()
    /// The toast panel (the state dump converts toast frames with it).
    public var toastWindow: NSWindow? { toastPanel.panel }
    @ObservationIgnored public weak var window: NSWindow?
    @ObservationIgnored weak var searchReturn: NSResponder?
    /// The window's Open Window and Open Settings (from its environment): commands the menu bar
    /// and the key monitor run (`Shell.entry`).
    @ObservationIgnored var openWindowAction: OpenWindowAction?
    @ObservationIgnored var openSettingsAction: OpenSettingsAction?
    #endif
    @ObservationIgnored private var appliedConfig: String?
    /// The window's content size on first appearance (`--window-size`).
    @ObservationIgnored public var initialContentSize: CGSize?
    /// The pane grid's size in points, as the grid last reported it (while the sidebar slides, its end size).
    @ObservationIgnored public var paneArea: CGSize?
    /// Opens an invite file (the empty state's button); set by the app.
    @ObservationIgnored public var openInvite: (() -> Void)?
    /// The first-launch flow was finished or dismissed; set by the app.
    @ObservationIgnored public var setupEnded: (() -> Void)?
    /// The file viewer of this window (made when first shown).
    @ObservationIgnored public internal(set) var viewerStorage: ViewerController?
    /// The ZeroKit file & diff viewer of this window (made when first shown).
    @ObservationIgnored public internal(set) var zeroKitViewerStorage: ZeroKitViewerController?
    /// The file tree of the selected workspace (made when the Files tab shows).
    public internal(set) var fileTree: FileTreeModel?
    /// The selected workspace's Changes (while the right sidebar shows: its tab's count, its list).
    public internal(set) var changes: ChangesModel?

    /// A window with surfaces and a session pool of its own on `runtime` (the Mac's windows).
    public convenience init(model: AppModel, runtime: GhosttyRuntime, windowIdentifier: String = Shell.mainWindowIdentifier) {
        let t = Shell.terminals(model: model, runtime: runtime)
        self.init(model: model, surfaces: t.surfaces, sessions: t.sessions, windowIdentifier: windowIdentifier)
    }

    /// A window on surfaces and a session pool made by `Shell.terminals` (iOS: the app's one,
    /// shared with the iPhone's screens, which may be the ones shown: `shown`).
    public init(model: AppModel, surfaces: SurfaceRegistry, sessions: SharedSessionPool, shown: Bool = true,
                windowIdentifier: String = Shell.mainWindowIdentifier) {
        self.model = model
        self.shown = shown
        self.runtime = surfaces.runtime
        self.windowIdentifier = windowIdentifier
        self.surfaces = surfaces
        self.sessions = sessions
        pool = sessions.pool
        ratioDrag = RatioDrag(rest: .shared) { [weak model] p in
            await model?.setRatio(tabId: p.tabId, path: p.path, ratio: p.ratio)
        }
        // A layout change Herdr accepted (a zoom, a ratio): the tab's size goes right after it.
        ratioDrag.catalogRatio = { [weak model] tabId, path in model?.displayedCatalog?.tab(tabId)?.layout?.split(at: path)?.ratio }
        ratioDrag.sizeTab = { [weak self] tabId in self?.sizeShown(tabId) }
        model.zoomChanges.sizeTab = { [weak self] tabId in self?.sizeShown(tabId) }
        model.zoomChanges.platesMove = { PaneGrid.holdForChange() }
        model.commands.toasts.copy = { text in Platform.copy(text) }
        #if os(macOS)
        // The Mac draws the agent choice (AgentPickSheet); ⌥ held inverts Settings › Agents for one create.
        model.offersAgentPick = true
        model.optionKeyHeld = { Platform.optionKeyHeld }
        // The key press being handled: ⌥ in a bound shortcut (⌥/ for Split Down) is no inversion.
        model.keyPressed = { NSApp.currentEvent.flatMap { $0.type == .keyDown ? KeyChord(event: $0) : nil } }
        #endif
        #if os(macOS)
        TerminalSurfaceView.reservesKey = { KeyChord(event: $0)?.isTerminalReserved ?? false }
        #endif
    }

    /// Surfaces on `runtime` and a session pool over them for `model`'s screens, wired once: the
    /// pool's notices and latency traces, the terminals' focus to the screen that shows them,
    /// the kept surfaces dropped with a new client. The Mac's window makes its own; on iOS the
    /// iPhone's screens and the iPad's window share the app's one.
    public static func terminals(model: AppModel, runtime: GhosttyRuntime) -> (surfaces: SurfaceRegistry, sessions: SharedSessionPool) {
        let surfaces = SurfaceRegistry(runtime: runtime)
        if let k = ProcessInfo.processInfo.environment["YAHUI_EXP_KEEP"].flatMap(Int.init) { surfaces.keep = k }
        let pool = TerminalSessionPool(makeSurface: surfaces.factory)
        // A terminal's size reaches the runtime only while the layout is at rest.
        pool.rest = .shared
        pool.onNotice = { [weak model] title, message in model?.commands.notice(title, message) }
        // A terminal's link (a ⌘-click, its menu) by the link rules, for the terminal's machine.
        pool.onOpenLink = { [weak model] machineId, terminalId, text, intent in
            guard let model else { return }
            Shell.terminalLink(text, intent, machineId: machineId, terminalId: terminalId, model: model)
        }
        // Latency traces: the views carry the trace of the pane they open for and say when it is drawn.
        pool.follow(model.traces)
        let sessions = SharedSessionPool(pool: pool)
        sessions.onNewClient = { [weak surfaces] in surfaces?.dropKept() }
        surfaces.onFocus = { [weak sessions] tid in sessions?.terminalFocused(tid) }
        model.traces.isDrawn = { [weak model, weak pool] m, p in
            guard let model, let pool else { return false }
            return Shell.paneDrawn(m, p, model: model, pool: pool)
        }
        return (surfaces, sessions)
    }

    public var windowVisible: Bool { !appHidden && !windowOccluded && !windowMiniaturized }

    private func tellWindowVisible() {
        if model.window.windowVisible != windowVisible { model.window.windowVisible = windowVisible }
    }

    /// Latency traces (`pane.open` ends `cached`): the pane's content is on screen without waiting, its
    /// chat page showed the conversation, or a session kept in the pool holds its terminal's screen.
    static func paneDrawn(_ machineId: String, _ paneId: String, model: AppModel, pool: TerminalSessionPool) -> Bool {
        if model.paneMode(machineId, paneId) == .chat {
            return ChatViewRegistry.shared.existing(machineId: machineId, paneId: paneId, model: model)?.firstContentMs != nil
        }
        guard let pane = model.catalog.catalog(machineId)?.pane(paneId), let tid = pane.terminalId else { return false }
        return pool.drawn(machineId: machineId, tabId: pane.tabId, terminalId: tid)
    }

    /// A terminal's link, the text the user was shown for it, which its session's one resolution
    /// confirmed (`TerminalSessionPool.onOpenLink`): opened by the link rules (`AppModel.openLink`) on the terminal's machine, for the workspace of
    /// the pane that shows it and the terminal (a relative path is the terminal's), or its address
    /// copied (a relative path joined with the terminal's folder). The link menu is the view's own:
    /// its items come back as `.open` and `.copy`.
    static func terminalLink(_ text: String, _ intent: LinkIntent, machineId: String, terminalId: String, model: AppModel) {
        let catalog = model.catalog.catalog(machineId)
        switch intent {
        case .open:
            let workspaceId = catalog?.panes.first(where: { $0.terminalId == terminalId })?.workspaceId
                ?? catalog?.terminal(terminalId)?.workspaceId
            let source = LinkSource(machineId: machineId, workspaceId: workspaceId, terminalId: terminalId)
            Task { await model.openLink(text, from: source) }
        case .copy:
            let target = LinkRules.classify(text) { model.forwards.plan($0, machineId: machineId) != nil }
            Platform.copy(LinkRules.address(text, target: target, cwd: catalog?.terminal(terminalId)?.cwd))
        case .menu:
            break
        }
    }

    /// The displayed tab, whether its view should be open, and whether the window draws a terminal of it.
    struct DisplayKey: Equatable {
        var client: ObjectIdentifier?
        var machineId: String?
        var tabId: String?
        var visible: Bool
        /// A pane the window shows in the tab shows its terminal (`AppModel.drawsTerminal`).
        var terminal: Bool
    }

    var displayKey: DisplayKey {
        let tab = model.displayedTab
        return DisplayKey(client: model.client.map { ObjectIdentifier($0) }, machineId: model.window.selectedWorkspace?.machineId,
                          // A read-only device opens no view (the hub refuses it): the plates say so. A
                          // tab being created here (pending) has no view until the catalog lists it.
                          tabId: model.selectedMachine?.readOnly == true ? nil
                              : tab.flatMap { model.displayedCatalog?.tab($0.id) }?.id,
                          visible: windowVisible && shown,
                          terminal: tab.map { model.drawsTerminal(in: $0) } ?? false)
    }

    /// Opens the displayed tab's session (closing any other) or closes it.
    func syncDisplay() {
        let k = displayKey
        let before = sessions.current(for: self)
        // Kept surfaces and hidden views belong to the client that made them:
        // a new client (or none, disconnected) closes them all.
        sessions.follow(model.client)
        // A tab the window draws no terminal of (each pane it shows shows its chat) has no view:
        // none opens, and every one of it closes, shown, hidden or opening. Opening or showing a view
        // takes the tab's size and focus in the runtime and a hidden one keeps the size; only a close
        // leaves them to the clients still viewing the tab. Not while the iPhone's screens show in the
        // window's place: they have their own rule.
        if shown, !k.terminal, let m = k.machineId, let t = k.tabId { sessions.release(machineId: m, tabId: t) }
        // A view opens with the window's terminal theme: none before the window gave it (`applyTheme` displays then).
        guard k.visible, let theme = terminalTheme else {
            // Hidden (kept connected) or closed; not when another screen shows the shared pool's view by now.
            sessions.leave(self)
            return
        }
        let s = sessions.display(for: self, client: model.client, machineId: k.machineId, tabId: k.terminal ? k.tabId : nil, theme: theme)
        // A session made or shown here opens (or is sized) at once. The grid
        // does the same when its session changes, but SwiftUI skips an
        // onChange action that fires twice in one frame ("tried to update
        // multiple times per frame"). After ⌘T the displayed tab can change
        // twice in one update (Herdr's active tab while the catalog lacks the
        // new one, then the new one); the grid's report was skipped and the
        // new tab's view never opened (no terminal, typed keys went nowhere).
        if let s, s !== before, let area = paneArea, let tab = model.displayedTab {
            PaneGrid.size(s, tab: tab, model: model, ratioDrag: ratioDrag, area: area, cell: runtime.cellSize)
        }
        syncFocusedTerminal()
    }

    /// Reports the size of tab `tabId` now if this window shows it (`ZoomChanges.sizeTab`,
    /// `RatioDrag.sizeTab`): it goes when the layout is at rest.
    func sizeShown(_ tabId: String) {
        guard shown, let s = sessions.current(for: self), s.tabId == tabId, let area = paneArea,
              let tab = model.displayedTab, tab.id == tabId else { return }
        PaneGrid.size(s, tab: tab, model: model, ratioDrag: ratioDrag, area: area, cell: runtime.cellSize)
    }

    /// The displayed session and the terminal of the window's focused pane.
    struct FocusKey: Equatable {
        var session: ObjectIdentifier?
        var terminal: String?
    }

    var focusKey: FocusKey {
        // In a tab zoomed in Herdr, the zoomed pane: focusing another there
        // would move Herdr's zoom for every client.
        let pane = model.displayedTab.flatMap { model.terminalFocusPane(in: $0) }
        return FocusKey(session: sessions.current(for: self).map { ObjectIdentifier($0) },
                        terminal: pane.flatMap { model.displayedCatalog?.pane($0)?.terminalId })
    }

    /// The focused pane, whatever made it so (a click, ⌥⌘arrow, a split, a
    /// closed neighbour, a restored window), is the view's focused terminal:
    /// Herdr focuses its pane and draws the tab's cursor there.
    func syncFocusedTerminal() {
        sessions.current(for: self)?.focusTerminal(focusKey.terminal)
        // A chat pane the focus moved to takes the keyboard if it was in use (a terminal's view claims it
        // itself: `TerminalPaneContent`); not when a click or tap in that pane's content moved the focus: the view
        // under it took the keyboard or put it away (`WindowState.FocusMove`). Each move counts once.
        let move = model.window.lastFocusMove
        let byTap = move.inPane && move.number != followedMove
        followedMove = move.number
        if !byTap { keyboardFollowsFocus(explicit: false, chatOnly: true) }
        #if os(iOS)
        // A passing panel (the tab overview) let a pane's keyboard go: the focused pane's view takes it.
        if keyboardPassedOn == nil {
            keyboardPassedOn = NotificationCenter.default.addObserver(forName: KeyboardHandoff.passedOn, object: nil, queue: .main) { [weak self] _ in
                MainActor.assumeIsolated { self?.keyboardFollowsFocus(explicit: false) }
            }
        }
        #endif
    }

    #if os(iOS)
    @ObservationIgnored private var keyboardPassedOn: NSObjectProtocol?
    #endif
    /// The number of the focus move last synced (`WindowState.FocusMove`).
    @ObservationIgnored private var followedMove = 0

    /// Gives the keyboard to the displayed tab's focused pane (a workspace switched to with a click on its row; the
    /// list kept the keyboard otherwise).
    func focusDisplayedPane() {
        keyboardFollowsFocus(explicit: true)
    }

    /// The displayed tab's focused pane takes the keyboard when the focus moved there without a click or tap in it
    /// (⌥⌘arrows, Back / Forward, a closed neighbour, a workspace row), by one rule for its terminal, its chat page
    /// and its native chat (`PaneKeyboard`): from another pane's view always; from nothing on the Mac, and on the
    /// iPad only with a hardware keyboard (the software keyboard is never raised by it); from a text field, the
    /// sidebar or the search panel only when the user moved the focus on purpose (`explicit`: Back / Forward). A
    /// terminal takes it into its view, a chat page into its composer, a native chat into its message box unless
    /// something of that pane holds it. A view not in the window yet claims it as it enters
    /// (`TerminalPaneContent`, `ChatPaneContent.claim`); a chat page still loading gives it to its composer once
    /// ready. `chatOnly`: a terminal's view claims it itself.
    func keyboardFollowsFocus(explicit: Bool, chatOnly: Bool = false) {
        guard shown, model.focusArea == .panes, let tab = model.displayedTab, let paneId = model.window.focusedPane(in: tab),
              let m = model.window.selectedWorkspace?.machineId else { return }
        if model.paneMode(m, paneId) == .chat, model.chatRenderer(m, paneId) == .zerokit {
            guard let zk = ZeroKitChatRegistry.shared.existing(machineId: m, paneId: paneId, model: model) else { return }
            #if os(macOS)
            guard PaneKeyboard.takes(zeroKit: zk, explicit: explicit) else { return }
            #else
            // Its native box says when it holds the keyboard, as a chat page does (`KeyboardHandoff.chatFocus`).
            guard PaneKeyboard.takes(own: nil, paneKey: "\(m)/\(paneId)", explicit: explicit) else { return }
            #endif
            zk.focusComposer()
        } else if model.paneMode(m, paneId) == .chat {
            guard let c = ChatViewRegistry.shared.existing(machineId: m, paneId: paneId, model: model) else { return }
            #if os(macOS)
            guard PaneKeyboard.takes(own: c.webView, explicit: explicit) else { return }
            c.webView.window?.makeFirstResponder(c.webView)
            #else
            guard PaneKeyboard.takes(own: c.webView, paneKey: "\(m)/\(paneId)", explicit: explicit) else { return }
            #endif
            c.focusComposer()
        } else if !chatOnly, let tid = model.displayedCatalog?.pane(paneId)?.terminalId, let s = surfaces.surface(tid),
                  s.view.window != nil, PaneKeyboard.takes(own: s.view, explicit: explicit) {
            #if os(macOS)
            s.view.window?.makeFirstResponder(s.view)
            #else
            s.view.becomeFirstResponder()
            #endif
        }
    }

    /// Back / Forward: the keyboard goes with the pane shown, wherever it was in the main window (the
    /// sidebar included). The pane's view takes it now if it is in the window, else when it enters it
    /// (its claim takes the keyboard from nothing: `KeyboardHandoff.focusedPaneTakes`).
    func keyboardToFocusedPane() {
        model.focusArea = .panes
        #if os(macOS)
        if let w = window, w.isKeyWindow, !(w.firstResponder is PaneKeyboardView) { w.makeFirstResponder(nil) }
        #endif
        focusDisplayedPane()
    }

    /// A terminal became the first responder: its pane is the focused one,
    /// and this client takes the tab (Herdr's focus rule).
    public func terminalFocused(_ terminalId: String) {
        guard let tab = model.displayedTab, let c = model.displayedCatalog,
              let pane = tab.paneIds.first(where: { c.pane($0)?.terminalId == terminalId }) else { return }
        model.window.focusPane(pane, in: tab.id)
        if model.focusArea != .panes { DebugFrames.shared.event("focus panes (terminal \(terminalId))") }
        model.focusArea = .panes
        // The view learns the focused terminal through `syncFocusedTerminal`.
    }

    /// The app theme or Settings › Terminal changed: Ghostty's config and
    /// the views' theme follow.
    func applyTheme(_ theme: Theme, force: Bool = false) {
        let prefs = model.terminalSettings.value
        // Another window's shell (Test Run) uses the main shell's runtime: only its own views take the theme.
        guard ownsAppState else {
            setTerminalTheme(TerminalTheme.value(for: theme, prefs: prefs))
            return
        }
        // OSC 52 through rendered views (Herdr forwards its panes' writes).
        ProgramClipboard.shared.allowed = prefs.allowClipboardWrite
        if ProgramClipboard.shared.write == nil {
            ProgramClipboard.shared.write = { text in
                #if os(macOS)
                NSPasteboard.yahui.clearContents()
                NSPasteboard.yahui.setString(text, forType: .string)
                #else
                UIPasteboard.general.string = text
                #endif
            }
        }
        let v = TerminalTheme.value(for: theme, prefs: prefs)
        let text = TerminalTheme.configText(for: theme, prefs: prefs)
        guard v != terminalTheme || text != appliedConfig else { return }
        appliedConfig = text
        runtime.updateConfig(text)
        // A new font size changes the cell: the shown tab's size in cells follows it.
        if let tab = model.displayedTab { sizeShown(tab.id) }
        setTerminalTheme(v)
    }

    /// The window's terminal theme: the first one displays the tab (no view opened before it); a change goes to
    /// the shown view as its theme input.
    private func setTerminalTheme(_ v: TerminalThemeValue) {
        guard v != terminalTheme else { return }
        let first = terminalTheme == nil
        terminalTheme = v
        if first { syncDisplay() } else { sessions.current(for: self)?.setTheme(v) }
    }


    /// The focused pane of the displayed tab (the target of the pane shortcuts).
    public var focusedPaneId: String? { model.displayedTab.flatMap { model.window.focusedPane(in: $0) } }

    /// Quit: no views stay open on the source. Closes the displayed view and
    /// the hidden ones and waits for the library (at most `timeout` seconds
    /// in all), then stops the client. Synchronous: AppKit's terminate-later
    /// loop does not service the main queue, so the wait happens here, with
    /// the closes running on the library's own runtime.
    public func shutdown(timeout: Double = 4) {
        let views = pool.detachAll()
        if !views.isEmpty {
            let done = DispatchSemaphore(value: 0)
            Task.detached {
                await withTaskGroup(of: Void.self) { g in
                    for v in views { g.addTask { await v.close() } }
                }
                done.signal()
            }
            _ = done.wait(timeout: .now() + timeout)
        }
        model.stop()
        #if os(macOS)
        aliases.uninstall()
        #endif
    }
}

/// The window is one of the screens that show the terminal views of its pool (`SharedSessionPool`).
extension Shell: SessionScreen {}
