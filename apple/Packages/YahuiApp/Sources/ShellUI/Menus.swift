#if os(macOS)
import AppKit
#endif
import AppState
import ChatHost
import PaneLayout
import SwiftUI
import TerminalKit

/// The tab menu: the capsule's context menu, the overview card's and the menu bar's Tab menu.
struct TabMenu: View {
    let model: AppModel
    let machineId: String
    let tab: TabInfo

    var body: some View {
        let t = MenuTarget(machineId: machineId, workspaceId: tab.workspaceId, tabId: tab.id)
        CommandItem(.newTab, model, on: t)
        Divider()
        CommandItem(.renameTab, model, on: t, title: L10n.t("menu.rename"))
        CommandItem(.moveTabLeft, model, on: t)
        CommandItem(.moveTabRight, model, on: t)
        // Mute Tab, or Unmute Tab while the tab is muted (`AppModel.currentTitle`).
        CommandItem(.toggleMuteTab, model, on: t)
        // `machine:workspace:tab` (`Local:w1:t2`); hidden off Herdr.
        if let address = model.herdrAddress(machineId, tab: tab.id) {
            Divider()
            ActionItem(L10n.t("menu.copyHerdrAddress"), model.canCopyHerdrAddress(machineId, tab: tab.id), symbol: MenuSymbol.copyHerdrAddress) {
                Platform.copy(address)
            }
        }
        Divider()
        CommandItem(.closeTab, model, on: t, role: .destructive)
        CommandItem(.closeOtherTabs, model, on: t, role: .destructive)
    }
}

/// The menu bar (the Mac's, and the iPad's with a hardware keyboard: holding ⌘ lists it): the same
/// registry, titles, shortcuts and availability as the context menus and Settings › Shortcuts. ⌘W is
/// Close Tab; on the Mac the window closes with ⌃⌥⌘W, and ⌘W in another window of the app (Settings)
/// closes that window before any menu item sees the key (`ShortcutAliases.handle`). Every registry item
/// runs `Shell.perform`, the dispatch the Mac's key monitor's ⌥ shortcuts run too. The key monitors are
/// the Mac's only.
public struct ShellCommands: Commands {
    let shell: Shell
    /// iPad: opens Settings (a sheet of the window); the Mac's Settings is its own scene.
    let openSettings: (@MainActor () -> Void)?

    public init(shell: Shell, openSettings: (@MainActor () -> Void)? = nil) {
        self.shell = shell
        self.openSettings = openSettings
    }

    /// Where Next Tab, the numbered tabs and workspaces go: the Window menu, before the windows list
    /// on the Mac, with the window arrangement items on the iPad.
    private static var windowItems: CommandGroupPlacement {
        #if os(macOS)
        .windowList
        #else
        .windowArrangement
        #endif
    }

    #if os(macOS)
    /// Whether ⌘W closes `window` instead of a tab: another window of the app (Settings), never the
    /// shell's own. While the shell does not know its window yet (a weak reference, set after the
    /// window's first update), no window is closed.
    static func closesWindow(_ window: NSWindow, _ shell: Shell) -> Bool {
        guard let main = shell.window else { return false }
        return window !== main && window.identifier?.rawValue != shell.windowIdentifier && window.styleMask.contains(.closable)
    }
    #endif

    private var model: AppModel { shell.model }
    private var machineId: String { model.window.selectedWorkspace?.machineId ?? "" }

    /// A registry command of the menu bar: its availability from `Shell.entry`, and the same entry,
    /// read again, when it runs. The iPad leaves `ShortcutCommand.systemOnPad` to the system's items.
    @ViewBuilder private func item(_ command: ShortcutCommand, title: String? = nil) -> some View {
        if Platform.isMac || !ShortcutCommand.systemOnPad.contains(command) {
            MenuBarItem(shell: shell, command: command, title: title)
        }
    }

    public var body: some Commands {
        let _ = PerfProbe.count("ShellCommands")
        // The app is single-window: New Window is replaced by the product's new items.
        CommandGroup(replacing: .newItem) {
            item(.newWorkspace)
            item(.newTab)
            item(.newWorktree)
            item(.openWorktree)
        }
        CommandGroup(replacing: .saveItem) {
            item(.closeTab)
            item(.closePane)
            item(.closeWindow)
        }
        CommandMenu(L10n.t("menu.workspace")) {
            if let ref = model.menuWorkspace {
                WorkspaceMenu(model: model, ref: ref)
            } else {
                Button(L10n.t("availability.noSelection")) {}.disabled(true)
            }
        }
        CommandMenu(L10n.t("menu.tab")) {
            if let tab = model.displayedTab {
                TabMenu(model: model, machineId: machineId, tab: tab)
            } else {
                Button(L10n.t("availability.noSelection")) {}.disabled(true)
            }
        }
        CommandMenu(L10n.t("menu.pane")) {
            if let tab = model.displayedTab, let p = model.focusedPaneId {
                PaneMenu(model: model, machineId: machineId, tab: tab, paneId: p,
                         maximized: model.shownAlone(in: tab) == p)
                Divider()
                ForEach([ShortcutCommand.focusLeft, .focusRight, .focusUp, .focusDown, .swapLeft, .swapRight, .swapUp, .swapDown],
                        id: \.self) { item($0) }
            } else {
                Button(L10n.t("availability.noPane")) {}.disabled(true)
            }
        }
        CommandGroup(after: .sidebar) {
            item(.search)
            item(.toggleSidebar, title: L10n.t(model.window.sidebarVisible ? "menu.hideSidebar" : "menu.showSidebar"))
            item(.toggleInspector, title: L10n.t(model.window.inspectorVisible ? "menu.hideInspector" : "menu.showInspector"))
            // The file viewer over the pane area and back (its own button does the same).
            Button(L10n.t(model.filePanel.showsOver ? "menu.restoreViewer" : "menu.maximizeViewer")) {
                shell.toggleViewerMaximize()
            }
            .keyboardShortcut("m", modifiers: [.command, .shift])
            .disabled(!model.filePanel.mode.showsViewer)
            Divider()
            // Back / Forward over focused panes (NavigationHistory).
            item(.goBack)
            item(.goForward)
            Divider()
            item(.increasePaneTextSize)
            item(.decreasePaneTextSize)
            item(.resetPaneTextSize)
        }
        CommandGroup(before: Self.windowItems) {
            item(.nextTab)
            item(.previousTab)
            Menu(L10n.t("menu.tab")) {
                ForEach(1...9, id: \.self) { n in
                    if let c = ShortcutCommand.tab(n) { item(c) }
                }
            }
            item(.nextWorkspace)
            item(.previousWorkspace)
            Menu(L10n.t("menu.workspace")) {
                ForEach(1...9, id: \.self) { n in
                    if let c = ShortcutCommand.workspace(n) { item(c) }
                }
            }
            Divider()
            item(.networkDebug)
            Divider()
        }
        #if os(iOS)
        CommandGroup(replacing: .appSettings) {
            if let openSettings {
                ActionItem(.settings, model.shortcuts, .enabled) { openSettings() }
            }
        }
        #endif
    }
}

/// iPad: the window (scene) whose menu bar commands run, published by its root view
/// (`focusedSceneValue`); none on iPhone, so the iPhone's screens get no menu bar commands.
public struct ShellMenuTarget {
    public let shell: Shell
    public let openSettings: @MainActor () -> Void

    public init(shell: Shell, openSettings: @escaping @MainActor () -> Void) {
        self.shell = shell
        self.openSettings = openSettings
    }
}

extension FocusedValues {
    @Entry public var shellMenuTarget: ShellMenuTarget?
}

private struct MenuBarItem: View {
    let shell: Shell
    let command: ShortcutCommand
    let title: String?

    var body: some View {
        ActionItem(command, shell.model.shortcuts, shell.entry(command).availability, title: title) {
            shell.perform(command)
        }
    }
}

extension Shell {
    /// Every registry command as the menu bar and the key monitor run it, on the window's current
    /// objects (`AppModel.currentMenuTarget`), read when asked. The window's own commands are here;
    /// the rest are the model's (`AppModel.entry`, the context menus' too).
    func entry(_ command: ShortcutCommand) -> CommandEntry {
        switch command {
        #if os(macOS)
        case .closeWindow:
            return CommandEntry(.enabled) { [weak self] in self?.window?.performClose(nil) }
        #endif
        case .goBack, .goForward:
            // The keyboard goes with the pane shown.
            let e = model.entry(command, on: model.currentMenuTarget)
            return CommandEntry(e.availability) { [weak self] in
                e.run()
                self?.keyboardToFocusedPane()
            }
        case .networkDebug:
            #if os(macOS)
            // Hidden, its shortcut too, until Settings' version number was clicked five times (DebugSwitches).
            guard model.debug.unlocked, let open = openWindowAction else { return CommandEntry(.hidden) }
            return CommandEntry(.enabled) { open(id: NetworkDebugView.windowId) }
            #else
            // iPad: Settings › Debug opens it.
            return CommandEntry(.hidden)
            #endif
        case .search:
            #if os(macOS)
            // Over the window: not under one of its sheets.
            if window?.attachedSheet != nil { return CommandEntry(.disabled(L10n.t("availability.noSelection"))) }
            return CommandEntry(.enabled) { [weak self] in self?.toggleSearch() }
            #else
            // iPad: the keyboard into the search field of the home in the sidebar, the sidebar shown if hidden.
            return CommandEntry(.enabled) { [weak self] in
                guard let self else { return }
                model.window.sidebarVisible = true
                searchRequest += 1
            }
            #endif
        case .settings:
            #if os(macOS)
            guard let open = openSettingsAction else { return CommandEntry(.hidden) }
            return CommandEntry(.enabled) { open() }
            #else
            // iPad: the menu bar's own Settings item (`ShellCommands.openSettings`).
            return CommandEntry(.hidden)
            #endif
        #if os(macOS)
        case .increasePaneTextSize, .decreasePaneTextSize, .resetPaneTextSize:
            // Not under a sheet of the window; otherwise the model's (`AppModel.changePaneTextSize`), the iPad's too.
            if window?.attachedSheet != nil { return CommandEntry(.disabled(L10n.t("availability.noPane"))) }
        #endif
        default:
            break
        }
        return model.entry(command, on: model.currentMenuTarget)
    }

    /// Runs `command` when it is offered now; false when it is not (nothing runs).
    @discardableResult
    func perform(_ command: ShortcutCommand) -> Bool {
        let e = entry(command)
        guard e.availability.isEnabled else { return false }
        e.run()
        return true
    }
}

#if os(macOS)
/// The shell's key and click monitors: the ⌃⇥ / ⌃⇧⇥ tab aliases (the menu bar cannot carry
/// them), Return on a sidebar row, a user's ⌥ shortcuts, ⌘W in another window of the app, Next / Previous
/// Workspace held on their modifiers (`WorkspaceStepping`), the shortcut hints while modifiers are held
/// (`ShortcutHintActivation`), and where a click puts the keyboard focus.
/// One key monitor takes the key presses and the modifiers' changes for all of them.
/// Installed once per shell; each shell's act on its own window. The menu bar is the main shell's.
///
/// A shell's window is the window object it holds (`Shell.window`), never told by its identifier:
/// SwiftUI names its windows itself (`<scene id>-AppWindow-<n>`) and can name the main window so
/// again after the app set `yahui-main`; then no ⌥ shortcut ran.
@MainActor final class ShortcutAliases {
    private var monitor: Any?
    private var mouseMonitor: Any?
    private var observers: [NSObjectProtocol] = []
    /// When the shortcut hints show; the model draws them (`AppModel.shortcutHintsHeld`).
    private var hints = ShortcutHintActivation()
    private weak var shell: Shell?
    /// Every installed shell's monitors (their windows are the shells' own).
    private static let installed = NSHashTable<ShortcutAliases>.weakObjects()

    /// `window` is this shell's window.
    private func owns(_ window: NSWindow?) -> Bool {
        guard let window, let own = shell?.window else { return false }
        return window === own
    }

    /// A shell's aliases take keys pressed in the key window `keyWindow`: their shell's window
    /// (`own`); for the main shell also the app's other windows (Settings) and none, never another
    /// shell's.
    static func takes(keyWindow: NSWindow?, own: NSWindow?, isMain: Bool, shellWindows: [NSWindow]) -> Bool {
        if let keyWindow, keyWindow === own { return true }
        guard isMain else { return false }
        guard let keyWindow else { return true }
        return !shellWindows.contains { $0 === keyWindow }
    }

    func uninstall() {
        if let monitor { NSEvent.removeMonitor(monitor) }
        if let mouseMonitor { NSEvent.removeMonitor(mouseMonitor) }
        for o in observers { NotificationCenter.default.removeObserver(o) }
        observers = []
        monitor = nil
        mouseMonitor = nil
        Self.installed.remove(self)
    }

    func install(_ shell: Shell) {
        guard monitor == nil else { return }
        self.shell = shell
        Self.installed.add(self)
        // Where a click lands decides where the keyboard focus is: a
        // pane's terminal or chat. A click in a terminal must move the focus
        // area even when SwiftUI sees no gesture. The sidebar's rows
        // set it themselves (their own tap).
        mouseMonitor = NSEvent.addLocalMonitorForEvents(matching: [.leftMouseDown, .rightMouseDown, .otherMouseDown]) { [weak self] event in
            MainActor.assumeIsolated {
                // Any button: a pending workspace switch is dropped (the press goes on), the hints' wait spoiled.
                self?.pointerPressed()
                guard event.type == .leftMouseDown else { return }
                guard let self, let model = self.shell?.model, let w = event.window, self.owns(w),
                      let frame = w.contentView?.superview else { return }
                // The window's own hit test (from its frame view, in the frame's
                // coordinates): the content view is flipped, and a point in its
                // coordinates hit-tested mirrored (a click in the tab strip
                // "landed" at the bottom of the pane area).
                var v = frame.hitTest(frame.convert(event.locationInWindow, from: nil))
                while let view = v {
                    if view is TerminalSurfaceView || view is SurfaceContainerView {
                        if model.focusArea != .panes { DebugFrames.shared.event("focus panes (click)") }
                        model.focusArea = .panes
                        return
                    }
                    // A click in a chat pane (its web view takes the click; the plate's
                    // tap gesture does not see it): the panes have the focus and that
                    // pane is the focused one, so the pane commands (Split Right, a
                    // user's ⌥ shortcut) act on it (also after a sidebar click).
                    if view is ChatWKWebView {
                        if model.focusArea != .panes { DebugFrames.shared.event("focus panes (chat click)") }
                        model.focusArea = .panes
                        if let c = ChatViewRegistry.shared.all.first(where: { $0.webView === view }), let tab = model.displayedTab,
                           tab.paneIds.contains(c.paneId) {
                            model.window.focusPane(c.paneId, in: tab.id)
                        }
                        return
                    }
                    v = view.superview
                }
            }
            return event
        }
        monitor = NSEvent.addLocalMonitorForEvents(matching: [.keyDown, .flagsChanged]) { [weak self] event in
            if event.type == .flagsChanged {
                let held = Self.modifiers(event.modifierFlags)
                MainActor.assumeIsolated { self?.modifiersChanged(held) }
                return event
            }
            let chord = KeyChord(event: event)
            let handled = MainActor.assumeIsolated { () -> Bool in
                self?.hint(.keyDown)
                guard let chord else { return false }
                let key = NSApp.keyWindow
                return self?.handle(chord, keyWindow: key, responder: key?.firstResponder) ?? false
            }
            return handled ? nil : event
        }
        // The app or the shell's window no longer the user's: a pending switch dropped, the hints gone. Back: the
        // modifiers held then (the hints wait for them all to be released first).
        let center = NotificationCenter.default
        observers = [
            center.addObserver(forName: NSApplication.didResignActiveNotification, object: nil, queue: .main) { [weak self] _ in
                MainActor.assumeIsolated { self?.inactive() }
            },
            center.addObserver(forName: NSWindow.didResignKeyNotification, object: nil, queue: .main) { [weak self] note in
                let window = (note.object as AnyObject?).map(ObjectIdentifier.init)
                MainActor.assumeIsolated {
                    guard let self, let own = self.shell?.window, window == ObjectIdentifier(own) else { return }
                    self.inactive()
                }
            },
            center.addObserver(forName: NSApplication.didBecomeActiveNotification, object: nil, queue: .main) { [weak self] _ in
                MainActor.assumeIsolated { self?.hint(.modifiers(Self.modifiers(NSEvent.modifierFlags))) }
            },
        ]
    }

    nonisolated static func modifiers(_ f: NSEvent.ModifierFlags) -> KeyChord.Modifiers {
        var m: KeyChord.Modifiers = []
        if f.contains(.control) { m.insert(.control) }
        if f.contains(.option) { m.insert(.option) }
        if f.contains(.shift) { m.insert(.shift) }
        if f.contains(.command) { m.insert(.command) }
        return m
    }

    private func modifiersChanged(_ held: KeyChord.Modifiers) {
        shell?.model.workspaceStepModifiers(held)
        hint(.modifiers(held))
    }

    private func pointerPressed() {
        shell?.model.cancelWorkspaceStep()
        hint(.mouseDown)
    }

    private func inactive() {
        shell?.model.cancelWorkspaceStep()
        hint(.inactive)
    }

    /// The hints' state and its timer (the main shell's): drawn in the shell's window while it is key and no
    /// Settings › Shortcuts field records.
    private func hint(_ event: ShortcutHintActivation.Event) {
        guard let shell, shell.ownsAppState else { return }
        if case .start(let t) = hints.send(event) {
            Task { @MainActor [weak self] in
                try? await Task.sleep(for: ShortcutHintActivation.delay)
                self?.hint(.elapsed(timer: t))
            }
        }
        let held = owns(NSApp.keyWindow) && !ShortcutRecording.shared.isRecording ? hints.shownFor : nil
        if shell.model.shortcutHintsHeld != held { shell.model.shortcutHintsHeld = held }
    }

    /// What the key monitor does with `chord` pressed while `key` is the key window and `responder`
    /// its first responder: true when the key was taken (the focused view never sees it).
    func handle(_ chord: KeyChord, keyWindow key: NSWindow?, responder: NSResponder?) -> Bool {
        // A Settings › Shortcuts field records: the key is its own.
        guard let shell, !ShortcutRecording.shared.isRecording else { return false }
        let model = shell.model
        // Next / Previous Workspace with their chord's modifiers held: a pending switch (`WorkspaceStepping`), made as
        // they are let go. While one is pending Escape cancels it (and goes no further), and any other key makes it
        // first, then goes on to whatever it runs. Without modifiers the menu item switches at once.
        if shell.ownsAppState, owns(key) {
            let step = [ShortcutCommand.nextWorkspace, .previousWorkspace].first { model.shortcuts.chord($0) == chord }
            if model.workspaceStepping.pending != nil, step == nil {
                if chord.special == .escape {
                    model.cancelWorkspaceStep()
                    return true
                }
                model.commitWorkspaceStep()
            }
            if let step, !chord.modifiers.isEmpty {
                if shell.entry(step).availability.isEnabled {
                    model.stepWorkspace(step == .nextWorkspace ? 1 : -1, modifiers: chord.modifiers)
                }
                return true
            }
        }
        // Close Tab's key (⌘W) in another window of the app (Settings) closes that window, as everywhere
        // on macOS, and goes no further. The menu bar holds Close Tab in File and in Tab, AppKit gives the
        // key to either, and the Tab menu's closed a terminal tab of the main window behind Settings.
        // Never the main window itself: closing it quits the app.
        if shell.ownsAppState, let key, chord == model.shortcuts.chord(.closeTab), ShellCommands.closesWindow(key, shell) {
            key.performClose(nil)
            return true
        }
        let responderName = responder.map { String(describing: type(of: $0)) } ?? "nil"
        // Return on a selected sidebar row renames it inline. The sidebar has the focus: the
        // shell's window is key, its first responder is neither a text field nor a terminal.
        let inList = owns(key) && model.focusArea == .sidebar && !(responder is NSText) && !(responder is TerminalSurfaceView)
        if chord == KeyChord(.return) {
            DebugFrames.shared.event("return inList=\(inList) area=\(model.focusArea.rawValue) responder=\(responderName)")
        }
        // Return on a live unplaced terminal's line the arrow keys reached: the terminal shown.
        if chord == KeyChord(.return), inList, model.dialogs.rename == nil, model.showPeekAtCursor() { return true }
        if chord == KeyChord(.return), inList, model.dialogs.rename == nil, let row = model.selectedRow, row.kind == .workspace,
           let m = row.machineId, let w = row.workspaceId,
           model.canRenameWorkspace(WorkspaceRef(machineId: m, workspaceId: w)).isEnabled {
            model.beginRename(.workspace, machineId: m, id: w)
            return true
        }
        let shellWindows = Self.installed.allObjects.compactMap { $0.shell?.window }
        for c in [ShortcutCommand.nextTab, .previousTab] where c.aliases.contains(chord)
            && Self.takes(keyWindow: key, own: shell.window, isMain: shell.ownsAppState, shellWindows: shellWindows) {
            model.selectTab(offset: c == .nextTab ? 1 : -1)
            return true
        }
        // A user's ⌥ shortcut (⌥/ for Split Down): run it before the focused view sees the key,
        // so the composer or a terminal gets no ⌥ character and no Meta key. Matched by the key's
        // base character on the current layout (KeyChord(event:)), not by the ⌥ character it
        // would type. A focused terminal keeps the keys it reserves (⌥←/→). The command runs
        // from the model (`Shell.perform`), the menu bar's own dispatch: never by looking for a
        // menu item carrying the chord, whose SwiftUI action or enabled state can be stale.
        // Back and Forward run here whatever their chord (`runFromKeyMonitor`): the key is taken,
        // so no view hears it after the command moved the keyboard, and no alert sound plays.
        if shell.ownsAppState, owns(key),
           let command = ShortcutCommand.allCases.first(where: { $0.isRun(by: chord, shortcut: model.shortcuts.chord($0)) }),
           chord.runsBeforeViews || ShortcutCommand.runFromKeyMonitor.contains(command),
           !(responder is TerminalSurfaceView && chord.isTerminalReserved) {
            let ran = shell.perform(command)
            DebugFrames.shared.event("shortcut \(chord.display) \(command.rawValue) \(ran ? "ran" : "disabled") responder=\(responderName)")
            // Bound but disabled now: still nothing is typed.
            return true
        }
        // ⌥ with the shortcut of New Workspace, New Tab or Split: that create with Settings › Agents
        // inverted (the action reads ⌥ held). Only where no command has the ⌥ chord itself (⌥⌘N stays New Worktree).
        if chord.modifiers.contains(.option), shell.ownsAppState, owns(key),
           !ShortcutCommand.allCases.contains(where: { model.shortcuts.chord($0) == chord }),
           let command = ShortcutCommand.invertsAgentChoice.first(where: {
               model.shortcuts.chord($0) == KeyChord(chord.key, chord.modifiers.subtracting(.option))
           }) {
            let ran = shell.perform(command)
            DebugFrames.shared.event("shortcut \(chord.display) \(command.rawValue) inverted \(ran ? "ran" : "disabled")")
            return true
        }
        return false
    }
}
#endif
