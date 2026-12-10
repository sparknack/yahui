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
/// otherwise it is hidden (kept connected) or closed.
@MainActor @Observable public final class Shell {
    public let model: AppModel
    public let runtime: GhosttyRuntime
    public let surfaces: SurfaceRegistry
    public let pool: TerminalSessionPool
    public let ratioDrag: RatioDrag
    /// Its window's identifier: `yahui-main` for the app's window; the Test Run window's shell has its own.
    public let windowIdentifier: String
    public static let mainWindowIdentifier = "yahui-main"
    /// The app's main window: its shell owns the app-wide state (the terminal runtime's config, programs'
    /// clipboard writes, the Dock badge) and the menu bar acts on it. Another shell (Test Run) draws its
    /// own model and leaves those alone.
    public var ownsAppState: Bool { windowIdentifier == Self.mainWindowIdentifier }
    /// The app is hidden (⌘H) or the window minimized or fully covered.
    public var appHidden = false
    public var windowOccluded = false
    public var windowMiniaturized = false
    /// The main window is in full screen: no traffic lights to clear, no toolbar (a toolbar drew a black band
    /// over the top when the menu bar slid down).
    public var windowFullScreen = false
    /// In full screen, how far the menu bar and the window's titlebar reach over the window while the pointer
    /// revealed them: the content moves down by it (animated), so nothing of ours is under them and every
    /// control of the top strip takes clicks.
    public var fullScreenTopInset: CGFloat = 0
    /// The sidebar's search text (this window's; not saved): it narrows the list under any filter.
    public var sidebarSearch = ""
    public private(set) var terminalTheme: TerminalThemeValue?
    #if os(macOS)
    @ObservationIgnored let aliases = ShortcutAliases()
    /// The toast stack's child panel (above sheets).
    @ObservationIgnored let toastPanel = ToastPanel()
    /// The toast panel (the state dump converts toast frames with it).
    public var toastWindow: NSWindow? { toastPanel.panel }
    @ObservationIgnored public weak var window: NSWindow?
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
    /// The file tree of the selected workspace (made when the Files tab shows).
    public internal(set) var fileTree: FileTreeModel?
    /// The selected workspace's Changes (while the right sidebar shows: its tab's count, its list).
    public internal(set) var changes: ChangesModel?

    public init(model: AppModel, runtime: GhosttyRuntime, windowIdentifier: String = Shell.mainWindowIdentifier) {
        self.model = model
        self.runtime = runtime
        self.windowIdentifier = windowIdentifier
        let surfaces = SurfaceRegistry(runtime: runtime)
        if let k = ProcessInfo.processInfo.environment["YAHUI_EXP_KEEP"].flatMap(Int.init) { surfaces.keep = k }
        self.surfaces = surfaces
        pool = TerminalSessionPool(makeSurface: surfaces.factory)
        ratioDrag = RatioDrag { [weak model] p in
            await model?.setRatio(tabId: p.tabId, path: p.path, ratio: p.ratio)
        }
        pool.onNotice = { [weak model] title, message in model?.commands.notice(title, message) }
        // Latency traces: the views carry the trace of the pane they open for and say when it is drawn.
        pool.follow(model.traces)
        model.commands.toasts.copy = { text in Platform.copy(text) }
        #if os(macOS)
        // The Mac draws the agent choice (AgentPickSheet); ⌥ held inverts Settings › Agents for one create.
        model.offersAgentPick = true
        model.optionKeyHeld = { Platform.optionKeyHeld }
        // The key press being handled: ⌥ in a bound shortcut (⌥/ for Split Down) is no inversion.
        model.keyPressed = { NSApp.currentEvent.flatMap { $0.type == .keyDown ? KeyChord(event: $0) : nil } }
        #endif
        surfaces.onFocus = { [weak self] tid in self?.terminalFocused(tid) }
        model.traces.isDrawn = { [weak self] m, p in self?.paneDrawn(m, p) ?? false }
        #if os(macOS)
        TerminalSurfaceView.reservesKey = { KeyChord(event: $0)?.isTerminalReserved ?? false }
        #endif
    }

    public var windowVisible: Bool { !appHidden && !windowOccluded && !windowMiniaturized }

    /// Latency traces (`pane.open` ends `cached`): the pane's content is on screen without waiting, its
    /// chat page showed the conversation, or a session kept here holds its terminal's screen.
    func paneDrawn(_ machineId: String, _ paneId: String) -> Bool {
        if model.paneMode(machineId, paneId) == .chat {
            return ChatViewRegistry.shared.existing(machineId: machineId, paneId: paneId, model: model)?.firstContentMs != nil
        }
        guard let pane = model.catalog.catalog(machineId)?.pane(paneId), let tid = pane.terminalId else { return false }
        return pool.drawn(machineId: machineId, tabId: pane.tabId, terminalId: tid)
    }

    /// The displayed tab and whether its view should be open.
    struct DisplayKey: Equatable {
        var client: ObjectIdentifier?
        var machineId: String?
        var tabId: String?
        var visible: Bool
    }

    var displayKey: DisplayKey {
        DisplayKey(client: model.client.map { ObjectIdentifier($0) }, machineId: model.window.selectedWorkspace?.machineId,
                   // A read-only device opens no view (the hub refuses it): the plates say so. A
                   // tab being created here (pending) has no view until the catalog lists it.
                   tabId: model.selectedMachine?.readOnly == true ? nil
                       : model.displayedTab.flatMap { model.displayedCatalog?.tab($0.id) }?.id,
                   visible: windowVisible)
    }

    /// Opens the displayed tab's session (closing any other) or closes it.
    func syncDisplay() {
        let k = displayKey
        let before = pool.current
        // Kept surfaces and hidden views belong to the client that made them:
        // a new client (or none, disconnected) closes them all.
        if k.client != keptFor {
            pool.closeAll()
            surfaces.dropKept()
            keptFor = k.client
        }
        let s = pool.display(client: k.visible ? model.client : nil, machineId: k.machineId, tabId: k.tabId)
        if let s, s !== before, let terminalTheme { s.setTheme(terminalTheme) }
        // A session made or shown here opens (or is sized) at once. The grid
        // does the same when its session changes, but SwiftUI skips an
        // onChange action that fires twice in one frame ("tried to update
        // multiple times per frame"). After ⌘T the displayed tab can change
        // twice in one update (Herdr's active tab while the catalog lacks the
        // new one, then the new one); the grid's report was skipped and the
        // new tab's view never opened (no terminal, typed keys went nowhere).
        if let s, s !== before, let area = paneArea, let tab = model.displayedTab {
            PaneGrid.size(s, tab: tab, area: area, cell: runtime.cellSize)
        }
        syncFocusedTerminal()
    }
    @ObservationIgnored private var keptFor: ObjectIdentifier?

    /// The displayed session and the terminal of the window's focused pane.
    struct FocusKey: Equatable {
        var session: ObjectIdentifier?
        var terminal: String?
    }

    var focusKey: FocusKey {
        // In a tab zoomed in Herdr, the zoomed pane: focusing another there
        // would move Herdr's zoom for every client.
        let pane = model.displayedTab.flatMap { model.terminalFocusPane(in: $0) }
        return FocusKey(session: pool.current.map { ObjectIdentifier($0) },
                        terminal: pane.flatMap { model.displayedCatalog?.pane($0)?.terminalId })
    }

    /// The focused pane, whatever made it so (a click, ⌥⌘arrow, a split, a
    /// closed neighbour, a restored window), is the view's focused terminal:
    /// Herdr focuses its pane and draws the tab's cursor there.
    func syncFocusedTerminal() {
        pool.current?.focusTerminal(focusKey.terminal)
    }

    /// Gives the keyboard to the displayed tab's focused pane: its chat page
    /// or its terminal (a workspace switched to with a click on its row; the
    /// list kept the keyboard otherwise).
    func focusDisplayedPane() {
        #if os(macOS)
        guard model.focusArea == .panes, let tab = model.displayedTab, let paneId = model.window.focusedPane(in: tab),
              let m = model.window.selectedWorkspace?.machineId else { return }
        if model.paneMode(m, paneId) == .chat, let c = ChatViewRegistry.shared.existing(machineId: m, paneId: paneId, model: model),
           let w = c.webView.window {
            if w.firstResponder !== c.webView { w.makeFirstResponder(c.webView) }
        } else if let tid = model.displayedCatalog?.pane(paneId)?.terminalId, let s = surfaces.surface(tid), let w = s.view.window {
            if w.firstResponder !== s.view { w.makeFirstResponder(s.view) }
        }
        #endif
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
    func terminalFocused(_ terminalId: String) {
        guard let tab = model.displayedTab, let c = model.displayedCatalog,
              let pane = tab.paneIds.first(where: { c.pane($0)?.terminalId == terminalId }) else { return }
        model.window.focusPane(pane, in: tab.id)
        if model.focusArea != .panes { DebugFrames.shared.event("focus panes (terminal \(terminalId))") }
        model.focusArea = .panes
        // The view learns the focused terminal through `syncFocusedTerminal`.
    }

    /// The app theme or Settings › Terminal changed: Ghostty's config and
    /// the rendered views' theme follow.
    func applyTheme(_ theme: Theme, force: Bool = false) {
        let prefs = model.terminalSettings.value
        // Another window's shell (Test Run) uses the main shell's runtime: only its own views take the theme.
        guard ownsAppState else {
            let v = TerminalTheme.value(for: theme, prefs: prefs)
            guard v != terminalTheme else { return }
            terminalTheme = v
            pool.current?.setTheme(v)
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
        terminalTheme = v
        appliedConfig = text
        runtime.updateConfig(text)
        if let session = pool.current, let tab = model.displayedTab, let area = paneArea {
            PaneGrid.size(session, tab: tab, area: area, cell: runtime.cellSize)
        }
        pool.current?.setTheme(v)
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
