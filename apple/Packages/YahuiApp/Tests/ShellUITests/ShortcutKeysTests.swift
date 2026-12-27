#if os(macOS)
import AppKit
import AppState
import Testing
@testable import ShellUI

/// A bound ⌥ chord (⌥/ for Split Down) runs its command from the key monitor before the focused
/// view sees the key. The main window is the shell's window object: SwiftUI names its windows
/// itself and may rename them, so its identifier proves nothing. The command runs from the model,
/// never by looking for a menu bar item that carries the chord.
@Suite("Shortcut keys", .serialized) @MainActor
struct ShortcutKeysTests {
    final class Stub: ClientAPI, @unchecked Sendable {
        let lock = NSLock()
        private var submitted: [(kind: String, input: String)] = []
        private var continuation: AsyncStream<ClientSignal>.Continuation?
        /// The runtime's agents (none: every create opens a shell).
        let launchers: [LauncherInfo]
        let withChat: Bool

        init(launchers: [LauncherInfo] = [], withChat: Bool = false) {
            self.launchers = launchers
            self.withChat = withChat
        }

        var submits: [(kind: String, input: String)] { lock.withLock { submitted } }

        func signals() -> AsyncStream<ClientSignal> { AsyncStream { c in lock.withLock { continuation = c } } }
        func hubs() -> [HubInfo] { [HubInfo(index: 0, gatewayId: "g", connected: true)] }
        func machines() -> [MachineInfo] { [MachineInfo(id: "A", label: "Mac A", reachable: true, link: "online")] }
        func discoverySettled() -> Bool { true }
        func catalog(machineId: String) -> CatalogSnapshot? {
            guard machineId == "A" else { return nil }
            var rt = RuntimeInfo(id: "r1", backend: "herdr", live: true,
                                 capabilities: ["tab.create", "pane.split", "pane.close", "agent.launch", "launch.answer", "launch.send"])
            rt.launchers = launchers
            var first = TerminalInfo(id: "x1", runtimeId: "r1", label: "shell", paneIds: ["p1"])
            if withChat {
                first.chatBinding = .bound(conversationId: "c1", token: "test", agentKind: "codex", agentName: nil)
            }
            return CatalogSnapshot(
                machineId: "A", runtimes: [rt],
                workspaces: [WorkspaceInfo(id: "w1", runtimeId: "r1", label: "one", order: 0, tabIds: ["t1"], activeTabId: "t1"),
                             WorkspaceInfo(id: "w2", runtimeId: "r1", label: "two", order: 1, tabIds: ["t2"], activeTabId: "t2")],
                tabs: [TabInfo(id: "t1", workspaceId: "w1", runtimeId: "r1", label: "1", order: 0, paneIds: ["p1"], layout: .pane("p1")),
                       TabInfo(id: "t2", workspaceId: "w2", runtimeId: "r1", label: "1", order: 0, paneIds: ["p2"], layout: .pane("p2"))],
                panes: [PaneInfo(id: "p1", runtimeId: "r1", workspaceId: "w1", tabId: "t1", content: .terminal("x1")),
                        PaneInfo(id: "p2", runtimeId: "r1", workspaceId: "w2", tabId: "t2", content: .terminal("x2"))],
                terminals: [first,
                            TerminalInfo(id: "x2", runtimeId: "r1", label: "shell", paneIds: ["p2"])])
        }
        func watchCatalog(machineId: String) {}
        func unwatchCatalog(machineId: String) {}
        func sidebar(preferences: SidebarPreferences) -> SidebarTree {
            SidebarTree(machines: [SidebarRow(id: "machine:A", kind: .machine, title: "Mac A", machineId: "A", children: [
                SidebarRow(id: "workspace:w1", kind: .workspace, title: "one", machineId: "A", runtimeId: "r1", workspaceId: "w1"),
                SidebarRow(id: "workspace:w2", kind: .workspace, title: "two", machineId: "A", runtimeId: "r1", workspaceId: "w2")
            ])])
        }
        func submit(machineId: String, kind: String, inputJSON: String, runtimeId: String?, timeoutMs: UInt32) async throws -> SubmitOutcome {
            lock.withLock { submitted.append((kind, inputJSON)) }
            return SubmitOutcome(commandId: "c", status: .accepted)
        }
        func worktrees(machineId: String, runtimeId: String, workspaceId: String) async throws -> [WorktreeEntry] { [] }
        func command(machineId: String, commandId: String) async throws -> CommandRecordInfo {
            CommandRecordInfo(id: commandId, kind: "", state: .accepted)
        }
        func openView(machineId: String, tabId: String, cols: UInt16, rows: UInt16, theme: TerminalThemeValue, terminals: [String: TerminalCells]) async throws -> any TerminalViewHandle {
            throw ViewInputError.closed(code: "unreachable")
        }
        func openTerminalView(machineId: String, terminalId: String, cols: UInt16, rows: UInt16, theme: TerminalThemeValue) async throws -> any TerminalViewHandle {
            throw ViewInputError.closed(code: "unreachable")
        }
        func shutdown() {}
    }

    /// Does nothing when its menu item is performed: SwiftUI's menu item whose action is stale.
    final class Inert: NSObject {
        @objc func noop(_ sender: Any?) {}
    }

    /// Lets the main actor run (the model's flushes are tasks on it) for `seconds`.
    private func pump(_ seconds: Double = 0.05) async {
        try? await Task.sleep(for: .seconds(seconds))
    }

    private static let optionSlash = KeyChord("/", [.option])

    /// The shell of a model with machine A (w1 selected, its pane p1 focused), its window `window`
    /// (`identifier`), its key monitor installed.
    private func shell(windowIdentifier identifier: String, launchers: [LauncherInfo] = [],
                       withChat: Bool = false) async throws -> (Shell, NSWindow, Stub) {
        _ = NSApplication.shared
        let runtime = try #require(ShellWindowSuites.SidebarListTests.runtime, "a Ghostty runtime for the shell")
        let stub = Stub(launchers: launchers, withChat: withChat)
        let model = AppModel(storage: MemoryStorage())
        model.attach(stub)
        for _ in 0..<100 where model.catalog.catalog("A") == nil { await pump() }
        try #require(model.catalog.catalog("A") != nil, "the catalog arrived")
        model.select(rowId: "workspace:w1")
        model.focusArea = .panes
        let shell = Shell(model: model, runtime: runtime)
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 400, height: 300), styleMask: [.titled], backing: .buffered, defer: true)
        window.isReleasedWhenClosed = false
        window.identifier = NSUserInterfaceItemIdentifier(identifier)
        shell.window = window
        shell.aliases.install(shell)
        return (shell, window, stub)
    }

    private func splits(_ stub: Stub) -> [String] { stub.submits.filter { $0.kind == "pane.split" }.map(\.input) }

    @Test func textSizeShortcutsFollowTheFocusedPanesMode() async throws {
        let (shell, window, _) = try await shell(windowIdentifier: Shell.mainWindowIdentifier, withChat: true)
        defer { shell.aliases.uninstall() }
        let model = shell.model
        let plus = KeyChord("=", [.command, .shift])
        let minus = KeyChord("-", [.command])
        let reset = KeyChord("0", [.command])
        try #require(model.paneMode("A", "p1") == .chat)
        #expect(shell.aliases.handle(plus, keyWindow: window, responder: nil))
        #expect(model.preferences.chatZoomPercent == 110)
        #expect(model.terminalSettings.value.fontSize == 13)

        // The same pane and shortcut now use the terminal preference.
        model.showTerminal("A", "p1")
        #expect(shell.aliases.handle(minus, keyWindow: window, responder: nil))
        #expect(model.terminalSettings.value.fontSize == 12)
        #expect(model.preferences.chatZoomPercent == 110)
        #expect(shell.aliases.handle(reset, keyWindow: window, responder: nil))
        #expect(model.terminalSettings.value.fontSize == 13)
        #expect(model.preferences.chatZoomPercent == 110)
    }

    /// SwiftUI names the main window `<scene id>-AppWindow-<n>` and may name it so again after the
    /// app set its own identifier: ⌥/ bound to Split Down still splits the focused pane down.
    @Test func optionSlashSplitsDownInAMainWindowNamedBySwiftUI() async throws {
        let (shell, window, stub) = try await shell(windowIdentifier: "main-AppWindow-1")
        defer { shell.aliases.uninstall() }
        let model = shell.model
        try #require(model.canSplit("A", "p1") == .enabled)
        #expect(model.shortcuts.assign(Self.optionSlash, to: .splitDown) == .assigned)
        #expect(shell.aliases.handle(Self.optionSlash, keyWindow: window, responder: nil), "the key was not taken")
        for _ in 0..<100 where splits(stub).isEmpty { await pump() }
        let split = try #require(splits(stub).first, "no split was submitted")
        #expect(split.contains("\"p1\"") && split.contains("\"down\""), "\(split)")
    }

    /// ⌥/ bound to Split Down, with Settings › Agents choosing an agent: the same choice as the other
    /// ways to split down. The ⌥ held for the shortcut is not the ⌥ that inverts the setting.
    @Test func optionSlashSplitDownOffersTheAgentChoice() async throws {
        let (shell, window, stub) = try await shell(windowIdentifier: "main-AppWindow-1",
                                                    launchers: [LauncherInfo(agent: "claude", name: "Claude Code")])
        defer { shell.aliases.uninstall() }
        let model = shell.model
        model.offersAgentPick = true
        model.launches.settings.chooseAgent = true
        // The keyboard as the key monitor sees it: ⌥ is down, ⌥/ is the key being handled.
        model.optionKeyHeld = { true }
        model.keyPressed = { Self.optionSlash }
        #expect(model.shortcuts.assign(Self.optionSlash, to: .splitDown) == .assigned)
        #expect(shell.aliases.handle(Self.optionSlash, keyWindow: window, responder: nil))
        // Only now is the key gone: the choice was read as the command ran.
        model.keyPressed = { nil }
        for _ in 0..<100 where model.dialogs.agentPick == nil { await pump() }
        #expect(model.dialogs.agentPick?.action == .split(paneId: "p1", direction: .down), "no agent choice")
        #expect(splits(stub).isEmpty, "split before a choice")
    }

    /// The menu bar is not where a bound chord runs from: an enabled menu item carrying the chord
    /// whose action does nothing (a stale SwiftUI closure) does not stand in for the command, and a
    /// command the menu bar does not hold at all still runs.
    @Test func boundCommandsRunFromTheModelNotFromMenuItems() async throws {
        let (shell, window, _) = try await shell(windowIdentifier: Shell.mainWindowIdentifier)
        defer { shell.aliases.uninstall() }
        let model = shell.model
        let inert = Inert()
        let bar = NSMenu(), menu = NSMenu(title: "Window")
        let item = NSMenuItem(title: "Next Workspace", action: #selector(Inert.noop(_:)), keyEquivalent: "/")
        item.keyEquivalentModifierMask = .option
        item.target = inert
        menu.addItem(item)
        let top = NSMenuItem(title: "Window", action: nil, keyEquivalent: "")
        top.submenu = menu
        bar.addItem(top)
        let before = NSApp.mainMenu
        NSApp.mainMenu = bar
        defer { NSApp.mainMenu = before }

        #expect(model.shortcuts.assign(Self.optionSlash, to: .nextWorkspace) == .assigned)
        #expect(shell.aliases.handle(Self.optionSlash, keyWindow: window, responder: nil))
        // A chord with a modifier leaves the switch pending until the modifier is let go.
        #expect(model.workspaceStepping.target?.workspaceId == "w2", "Next Workspace did not run")
        #expect(model.window.selectedWorkspace?.workspaceId == "w1", "switched before the release")
        model.workspaceStepModifiers([])
        #expect(model.window.selectedWorkspace?.workspaceId == "w2", "no switch at the release")

        // ⌥. for Hide Inspector: no menu item carries it.
        let optionDot = KeyChord(".", [.option])
        let shown = model.window.inspectorVisible
        #expect(model.shortcuts.assign(optionDot, to: .toggleInspector) == .assigned)
        #expect(shell.aliases.handle(optionDot, keyWindow: window, responder: nil))
        #expect(model.window.inspectorVisible == !shown, "Toggle Inspector did not run")
    }

    /// Back and Forward (⌃⌘← / ⌃⌘→): the key monitor runs them and takes the key, so it never goes
    /// on to a view after the keyboard moved (macOS played its alert sound). With nothing to go
    /// back to the key is still taken.
    @Test func backAndForwardTakeTheirKey() async throws {
        let (shell, window, _) = try await shell(windowIdentifier: "main-AppWindow-1")
        defer { shell.aliases.uninstall() }
        let model = shell.model
        let back = KeyChord(.leftArrow, [.control, .command]), forward = KeyChord(.rightArrow, [.control, .command])
        #expect(model.shortcuts.chord(.goBack) == back && model.shortcuts.chord(.goForward) == forward)
        model.recordLocation()
        model.select(rowId: "workspace:w2")
        model.recordLocation()
        try #require(model.canGoBack)
        #expect(shell.aliases.handle(back, keyWindow: window, responder: nil), "Back's key went on")
        #expect(model.window.selectedWorkspace?.workspaceId == "w1", "Back did not run")
        #expect(shell.aliases.handle(forward, keyWindow: window, responder: nil), "Forward's key went on")
        #expect(model.window.selectedWorkspace?.workspaceId == "w2", "Forward did not run")
        #expect(!model.canGoForward)
        #expect(shell.aliases.handle(forward, keyWindow: window, responder: nil), "nothing ahead: the key is still taken")
        #expect(model.window.selectedWorkspace?.workspaceId == "w2")
    }

    /// Bound but unavailable now (no pane to split): the key is still taken, so nothing is typed, and
    /// nothing runs.
    @Test func aDisabledCommandTakesTheKeyAndRunsNothing() async throws {
        let (shell, window, stub) = try await shell(windowIdentifier: "main-AppWindow-1")
        defer { shell.aliases.uninstall() }
        let model = shell.model
        model.select(rowId: nil)
        #expect(model.shortcuts.assign(Self.optionSlash, to: .splitDown) == .assigned)
        #expect(shell.aliases.handle(Self.optionSlash, keyWindow: window, responder: nil))
        await pump(0.2)
        #expect(splits(stub).isEmpty)
    }

    /// Records a close instead of closing (a test shows no window).
    final class ClosingWindow: NSWindow {
        var closes = 0
        override func performClose(_ sender: Any?) { closes += 1 }
    }

    /// ⌘W (Close Tab's key) with another window of the app key (Settings) closes that window and is
    /// taken, so no menu item gets it: the menu bar holds Close Tab in File and in Tab, and AppKit gave
    /// the key to the Tab menu's, which closed a terminal tab of the main window behind Settings. In the
    /// main window ⌘W goes on to the menu bar (Close Tab).
    @Test func closeTabsKeyInAnotherWindowClosesThatWindow() async throws {
        let (shell, window, stub) = try await shell(windowIdentifier: "main-AppWindow-1")
        defer { shell.aliases.uninstall() }
        let w = KeyChord("w", [.command])
        try #require(shell.model.shortcuts.chord(.closeTab) == w)
        let settings = ClosingWindow(contentRect: NSRect(x: 0, y: 0, width: 200, height: 100), styleMask: [.titled, .closable],
                                     backing: .buffered, defer: true)
        settings.isReleasedWhenClosed = false
        settings.identifier = NSUserInterfaceItemIdentifier("com_apple_SwiftUI_Settings_window")
        #expect(shell.aliases.handle(w, keyWindow: settings, responder: nil), "⌘W went on to the menu bar")
        #expect(settings.closes == 1, "Settings was not closed")
        #expect(!shell.aliases.handle(w, keyWindow: window, responder: nil), "⌘W in the main window is the menu bar's Close Tab")
        await pump(0.2)
        #expect(stub.submits.isEmpty)
    }

    /// Another window is key (Settings, a sheet): its focused field keeps the ⌥ key. An unbound ⌥
    /// chord is never taken.
    @Test func otherWindowsAndUnboundChordsKeepTheKey() async throws {
        let (shell, window, stub) = try await shell(windowIdentifier: "main-AppWindow-1")
        defer { shell.aliases.uninstall() }
        let model = shell.model
        let settings = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 200, height: 100), styleMask: [.titled], backing: .buffered, defer: true)
        settings.isReleasedWhenClosed = false
        settings.identifier = NSUserInterfaceItemIdentifier("com_apple_SwiftUI_Settings_window")
        #expect(model.shortcuts.assign(Self.optionSlash, to: .splitDown) == .assigned)
        #expect(!shell.aliases.handle(Self.optionSlash, keyWindow: settings, responder: nil))
        #expect(!shell.aliases.handle(KeyChord("k", [.option]), keyWindow: window, responder: nil))
        await pump(0.2)
        #expect(splits(stub).isEmpty)
    }
}
#endif
