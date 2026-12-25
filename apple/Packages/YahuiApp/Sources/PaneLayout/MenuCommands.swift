import AppState
import SwiftUI

/// The objects a registry command acts on: a context menu's (the row, tab or pane it was opened
/// on), or the window's current ones for the menu bar and the keyboard (`AppModel.currentMenuTarget`).
public struct MenuTarget: Equatable, Sendable {
    public var machineId: String?
    public var workspaceId: String?
    public var tabId: String?
    public var paneId: String?
    /// A machine's row of one of its runtimes (the Mac sidebar): New Workspace goes to that runtime.
    public var runtimeId: String?

    public init(machineId: String? = nil, workspaceId: String? = nil, tabId: String? = nil, paneId: String? = nil,
                runtimeId: String? = nil) {
        self.machineId = machineId; self.workspaceId = workspaceId; self.tabId = tabId; self.paneId = paneId
        self.runtimeId = runtimeId
    }

    public init(_ ws: WorkspaceRef) { self.init(machineId: ws.machineId, workspaceId: ws.workspaceId) }

    public var workspace: WorkspaceRef? {
        guard let machineId, let workspaceId else { return nil }
        return WorkspaceRef(machineId: machineId, workspaceId: workspaceId)
    }
}

/// One registry command on one target: whether it is offered now, and what it does.
public struct CommandEntry {
    public let availability: Availability
    public let run: @MainActor () -> Void

    public init(_ availability: Availability, run: @escaping @MainActor () -> Void = {}) {
        self.availability = availability; self.run = run
    }
}

extension AppModel {
    /// What the menu bar and the keyboard act on: the menu bar's workspace (`menuWorkspace`), the
    /// displayed tab and its focused pane.
    public var currentMenuTarget: MenuTarget {
        let ws = menuWorkspace
        return MenuTarget(machineId: ws?.machineId, workspaceId: ws?.workspaceId, tabId: displayedTab?.id, paneId: focusedPaneId)
    }

    /// Runs `command` on `target` when it is offered now; false when it is not (nothing runs).
    @discardableResult
    public func perform(_ command: ShortcutCommand, on target: MenuTarget) -> Bool {
        let e = entry(command, on: target)
        guard e.availability.isEnabled else { return false }
        e.run()
        return true
    }

    /// Every registry command, the one place its availability and its action are read from: the
    /// context menus, the menu bar and the key monitor all go through here. The window's own commands
    /// (Close Window, Network Debug, Settings) are the shell's: hidden here.
    public func entry(_ command: ShortcutCommand, on t: MenuTarget) -> CommandEntry {
        if peekCovers(t.tabId) {
            // The peek over the tab's panes: Close Pane and Close Tab close it and nothing else; what
            // would change the panes under it (their layout, a pane's name or its alerts) is off.
            switch command {
            case .closePane, .closeTab:
                return CommandEntry(.enabled) { self.closePeek() }
            case .splitRight, .splitDown, .toggleMaximize, .swapLeft, .swapRight, .swapUp, .swapDown, .renamePane, .toggleMutePane:
                return CommandEntry(.disabled(L10n.t("availability.peekShown")))
            default:
                break
            }
        }
        let noSelection = Availability.disabled(L10n.t("availability.noSelection"))
        let noPane = Availability.disabled(L10n.t("availability.noPane"))
        let ws = t.workspace
        switch command {
        // File and Workspace
        case .newWorkspace:
            // A machine's row: that machine's (a runtime's row: that runtime's), disabled while it is offline.
            let on = ws == nil ? t.machineId.map { canNewWorkspace(on: $0, runtimeId: t.runtimeId) } : nil
            return CommandEntry(on ?? canNewWorkspace) { self.openNewWorkspace(machineId: t.machineId, runtimeId: t.runtimeId, from: ws) }
        case .newTab:
            guard let ws else { return CommandEntry(noSelection) }
            // ⌥ read as the command runs: the key that ran it is gone once the task starts.
            return CommandEntry(canNewTab(ws)) { let inv = self.agentChoiceInverted(); Task { await self.newTab(in: ws, inverted: inv) } }
        case .newWorktree:
            guard let ws else { return CommandEntry(noSelection) }
            return CommandEntry(canNewWorktree(ws)) { self.openNewWorktree(ws) }
        case .openWorktree:
            guard let ws else { return CommandEntry(noSelection) }
            return CommandEntry(canOpenWorktree(ws)) { self.openOpenWorktree(ws) }
        case .renameWorkspace:
            guard let ws else { return CommandEntry(noSelection) }
            return CommandEntry(canRenameWorkspace(ws)) { self.beginRename(.workspace, machineId: ws.machineId, id: ws.workspaceId) }
        case .moveWorkspaceUp, .moveWorkspaceDown:
            guard let ws else { return CommandEntry(noSelection) }
            let up = command == .moveWorkspaceUp
            return CommandEntry(canMoveWorkspace(ws, up: up)) { Task { await self.moveWorkspace(ws, up: up) } }
        case .copyPath:
            guard let ws, let path = workspacePath(ws) else { return CommandEntry(.hidden) }
            return CommandEntry(.enabled) { Platform.copy(path) }
        case .revealInFinder:
            return CommandEntry(.hidden)
        case .removeWorktree:
            guard let ws else { return CommandEntry(noSelection) }
            return CommandEntry(canRemoveWorktree(ws)) { self.openRemoveWorktree(ws) }
        case .closeWorkspace:
            guard let ws else { return CommandEntry(noSelection) }
            return CommandEntry(canCloseWorkspace(ws)) { self.requestCloseWorkspace(ws) }
        // Tab
        case .closeTab, .renameTab, .moveTabLeft, .moveTabRight, .toggleMuteTab, .closeOtherTabs:
            guard let m = t.machineId, let tab = t.tabId else { return CommandEntry(noSelection) }
            switch command {
            case .closeTab: return CommandEntry(canCloseTab(m, tab)) { Task { await self.requestCloseTab(m, tab) } }
            case .renameTab: return CommandEntry(canRenameTab(m, tab)) { self.beginRename(.tab, machineId: m, id: tab) }
            case .closeOtherTabs: return CommandEntry(canCloseOtherTabs(m, tab)) { Task { await self.requestCloseOtherTabs(m, tab) } }
            case .toggleMuteTab:
                // The tab's flag as it is when the command runs.
                return CommandEntry(canMuteTab(m, tab)) { let muted = !self.isTabMuted(m, tab); Task { await self.setTabMuted(m, tab, muted) } }
            default:
                let left = command == .moveTabLeft
                return CommandEntry(canMoveTab(m, tab, left: left)) { Task { await self.moveTab(m, tab, left: left) } }
            }
        // Pane
        case .closePane, .splitRight, .splitDown, .renamePane, .toggleMaximize,
             .toggleChatTerminal, .toggleComposer, .toggleMutePane, .copyHerdrAddress, .copyWorkingDirectory, .swapLeft, .swapRight, .swapUp, .swapDown:
            guard let m = t.machineId, let p = t.paneId else { return CommandEntry(noPane) }
            switch command {
            case .closePane: return CommandEntry(canClosePane(m, p)) { Task { await self.requestClosePane(m, p) } }
            case .splitRight, .splitDown:
                let direction: SplitDirection = command == .splitRight ? .right : .down
                return CommandEntry(canSplit(m, p)) { let inv = self.agentChoiceInverted(); Task { await self.split(m, p, direction, inverted: inv) } }
            case .renamePane: return CommandEntry(canRenamePane(m, p)) { self.beginRename(.pane, machineId: m, id: p) }
            case .toggleMaximize: return CommandEntry(canMaximize(m, p)) { self.toggleMaximize(m, p) }
            case .toggleChatTerminal: return CommandEntry(canToggleChat(m, p)) { self.togglePaneMode(m, p) }
            case .toggleComposer:
                // The pane's chat shown: its composer hidden or shown again (per pane, kept in the chat store for
                // whichever renderer draws it). Hidden where Show Chat is (no chat to show), disabled while the pane
                // shows its terminal.
                if canToggleChat(m, p).isHidden { return CommandEntry(.hidden) }
                guard paneMode(m, p) == .chat else { return CommandEntry(.disabled(L10n.t("menu.noChat"))) }
                return CommandEntry(.enabled) { self.toggleChatComposer(m, p) }
            case .toggleMutePane:
                // The terminal's own flag as it is when the command runs; a pane muted only by its tab gets its own.
                return CommandEntry(canMutePane(m, p)) { let muted = !self.isPaneMuted(m, p); Task { await self.setPaneMuted(m, p, muted) } }
            case .copyHerdrAddress:
                guard herdrAddress(m, p) != nil else { return CommandEntry(.disabled(L10n.t("menu.noHerdrAddress"))) }
                return CommandEntry(.enabled) { self.copyHerdrAddress(m, p) }
            case .copyWorkingDirectory:
                guard let cwd = paneWorkingDirectory(m, p) else { return CommandEntry(.hidden) }
                return CommandEntry(.enabled) { Platform.copy(cwd) }
            default:
                let d = Self.direction(command)
                return CommandEntry(canSwapPane(m, p)) { Task { await self.swapPane(d) } }
            }
        case .focusLeft, .focusRight, .focusUp, .focusDown:
            guard let m = t.machineId, let tabId = t.tabId, t.paneId != nil, let tab = catalog.catalog(m)?.tab(tabId) else {
                return CommandEntry(noPane)
            }
            let d = Self.direction(command)
            return CommandEntry(tab.paneIds.count > 1 ? .enabled : .disabled(L10n.t("availability.onlyPane"))) { self.focusPane(d) }
        // View
        case .toggleSidebar:
            return CommandEntry(.enabled) {
                DebugFrames.shared.event("sidebar toggled (command)")
                self.window.sidebarVisible.toggle()
            }
        case .toggleInspector:
            return CommandEntry(.enabled) { self.window.inspectorVisible.toggle() }
        case .goBack:
            return CommandEntry(canGoBack ? .enabled : .disabled(L10n.t("availability.noHistory"))) { self.goBack() }
        case .goForward:
            return CommandEntry(canGoForward ? .enabled : .disabled(L10n.t("availability.noHistory"))) { self.goForward() }
        case .increasePaneTextSize, .decreasePaneTextSize, .resetPaneTextSize:
            // The window's focused pane, whatever the target: its chat's text size or the terminals' font size.
            return CommandEntry(canChangePaneTextSize) { self.changePaneTextSize(command) }
        // Window
        case .nextTab, .previousTab:
            let offset = command == .nextTab ? 1 : -1
            return CommandEntry(tabs.count > 1 ? .enabled : .disabled(L10n.t("availability.noOtherTabs"))) { self.selectTab(offset: offset) }
        case .nextWorkspace, .previousWorkspace:
            let offset = command == .nextWorkspace ? 1 : -1
            return CommandEntry(workspaceOrder.count > 1 ? .enabled : noSelection) { self.selectWorkspace(offset: offset) }
        case .tab1, .tab2, .tab3, .tab4, .tab5, .tab6, .tab7, .tab8, .tab9:
            let n = command.number ?? 0
            return CommandEntry(n <= tabs.count ? .enabled : .disabled(L10n.t("availability.noOtherTabs"))) { self.selectTab(number: n) }
        case .workspace1, .workspace2, .workspace3, .workspace4, .workspace5, .workspace6, .workspace7, .workspace8, .workspace9:
            let n = command.number ?? 0
            return CommandEntry(n <= workspaceOrder.count ? .enabled : noSelection) { self.selectWorkspace(number: n) }
        case .closeWindow, .networkDebug, .settings, .search:
            return CommandEntry(.hidden)
        }
    }

    /// The peek is shown over the panes of `tabId`: the displayed tab (nil: none is displayed).
    public func peekCovers(_ tabId: String?) -> Bool { peek != nil && tabId == displayedTab?.id && peekedTerminal != nil }

    /// A registry toggle's title and symbol on `t` where the catalog holds its state and the registry's
    /// title names the other state (a toggle names what it does now): Unmute Pane while the pane's terminal
    /// is muted by its own flag (only its tab muted: Mute Pane), Unmute Tab while the tab is muted. nil: the
    /// registry's title and symbol. `CommandItem` draws it.
    public func currentTitle(_ command: ShortcutCommand, on t: MenuTarget) -> (title: String, symbol: String)? {
        switch command {
        case .toggleMutePane:
            guard let m = t.machineId, let p = t.paneId, isPaneMuted(m, p) else { return nil }
            return (L10n.t("menu.unmutePane"), MenuSymbol.unmute)
        case .toggleMuteTab:
            guard let m = t.machineId, let tab = t.tabId, isTabMuted(m, tab) else { return nil }
            return (L10n.t("menu.unmuteTab"), MenuSymbol.unmute)
        default:
            return nil
        }
    }

    private static func direction(_ command: ShortcutCommand) -> PaneDirection {
        switch command {
        case .focusLeft, .swapLeft: .left
        case .focusRight, .swapRight: .right
        case .focusUp, .swapUp: .up
        default: .down
        }
    }
}

/// A registry command's menu entry on `target` (a context menu's object, or the menu bar's current
/// one): the title, symbol and shortcut from the registry (a toggle's as it is now, `AppModel.currentTitle`),
/// the availability and action from `AppModel.entry`. The action is read again when it runs, so a menu
/// evaluated earlier never runs a stale one.
public struct CommandItem: View {
    let command: ShortcutCommand
    let model: AppModel
    let target: MenuTarget
    let title: String?
    let symbol: String?
    let role: ButtonRole?

    public init(_ command: ShortcutCommand, _ model: AppModel, on target: MenuTarget, title: String? = nil,
                symbol: String? = nil, role: ButtonRole? = nil) {
        self.command = command; self.model = model; self.target = target; self.title = title; self.symbol = symbol; self.role = role
    }

    public var body: some View {
        let now = model.currentTitle(command, on: target)
        ActionItem(command, model.shortcuts, model.entry(command, on: target).availability, title: title ?? now?.title,
                   symbol: symbol ?? now?.symbol, role: role) {
            model.perform(command, on: target)
        }
    }
}

extension AppModel {
    /// Copy Herdr Address of a pane (the menu bar, ⇧⌘C, the pane's context menu): its address on the pasteboard, and
    /// its copy pill says so. The header's button copies with its own check mark instead.
    public func copyHerdrAddress(_ machineId: String, _ paneId: String) {
        guard let address = herdrAddress(machineId, paneId) else { return }
        Platform.copy(address)
        announcePaneCopy(machineId, paneId, L10n.t("pane.copied.herdrAddress", address))
    }
}
