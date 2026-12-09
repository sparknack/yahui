#if os(macOS)
import AppKit
import AppState

/// The context menu of a pane's content (a right-click in its chat or its
/// terminal; in this order): Copy Herdr Address · Switch
/// to GUI / Switch to TUI · Rename Pane… · Split Right, Split Down · Zoom /
/// Unzoom · Close Pane. Every entry is shown; one that cannot act now is
/// disabled with the reason as its tooltip. In the chat, Copy (text
/// selected) and the composer's text-edit items stay above it; WebKit's own
/// entries (Reload, Inspect Element, Look Up, …) are removed (`ChatWKWebView`).
@MainActor public enum PaneContextMenu {
    public static func items(model: AppModel, machineId: String, paneId: String) -> [NSMenuItem] {
        let s = model.shortcuts
        let tab = model.displayedTab
        let maximized = tab.map { model.shownAlone(in: $0) == paneId } ?? false
        var out: [NSMenuItem] = []
        let address = model.herdrAddress(machineId, paneId)
        out.append(item(L10n.t("menu.copyHerdrAddress"), address == nil ? .disabled(L10n.t("menu.noHerdrAddress")) : .enabled, nil, "copy-herdr-address") {
            if let address { Platform.copy(address) }
        })
        // Copy Session ID: only while a session id is known for the pane's agent.
        if let sid = model.agentSessionId(machineId, paneId) {
            out.append(item(L10n.t("menu.copySessionId"), .enabled, nil, "copy-session-id") { Platform.copy(sid) })
        }
        let chat = model.paneMode(machineId, paneId) == .chat
        let toggle = model.canToggleChat(machineId, paneId)
        out.append(item(L10n.t(chat ? "menu.switchToTUI" : "menu.switchToGUI"),
                        toggle.isHidden ? .disabled(L10n.t("menu.noChat")) : toggle, s.chord(.toggleChatTerminal), "switch-view") {
            model.togglePaneMode(machineId, paneId)
        })
        out.append(.separator())
        out.append(item(L10n.t("menu.renamePane"), model.canRenamePane(machineId, paneId), s.chord(.renamePane), "rename-pane") {
            model.beginRename(.pane, machineId: machineId, id: paneId)
        })
        out.append(.separator())
        let split = model.canSplit(machineId, paneId)
        out.append(item(ShortcutCommand.splitRight.title, split, s.chord(.splitRight), "split-right") {
            Task { await model.split(machineId, paneId, .right) }
        })
        out.append(item(ShortcutCommand.splitDown.title, split, s.chord(.splitDown), "split-down") {
            Task { await model.split(machineId, paneId, .down) }
        })
        // Start Agent…: an idle shell pane on a runtime that starts agents.
        let start = model.canStartAgent(machineId, paneId)
        if !start.isHidden {
            out.append(item(L10n.t("menu.startAgent"), start, nil, "start-agent") { model.openStartAgent(machineId, paneId) })
        }
        out.append(.separator())
        let zoom = model.canMaximize(machineId, paneId)
        out.append(item(L10n.t(maximized ? "menu.unzoom" : "menu.zoom"), zoom.isHidden ? .disabled(L10n.t("availability.onlyPane")) : zoom,
                        s.chord(.toggleMaximize), "zoom") {
            model.toggleMaximize(machineId, paneId)
        })
        out.append(.separator())
        out.append(item(ShortcutCommand.closePane.title, model.canClosePane(machineId, paneId), s.chord(.closePane), "close-pane") {
            Task { await model.requestClosePane(machineId, paneId) }
        })
        DebugFrames.shared.event("pane-menu \(paneId): " + out.map { $0.isSeparatorItem ? "-" : $0.title + ($0.isEnabled ? "" : " (off)") }.joined(separator: " | "))
        return out
    }

    public static func menu(model: AppModel, machineId: String, paneId: String) -> NSMenu {
        let m = NSMenu()
        m.autoenablesItems = false
        for i in items(model: model, machineId: machineId, paneId: paneId) { m.addItem(i) }
        return m
    }

    private static func item(_ title: String, _ availability: Availability, _ chord: KeyChord?, _ id: String,
                             action: @escaping @MainActor () -> Void) -> NSMenuItem {
        let i = ActionMenuItem(title: title, run: action)
        i.identifier = NSUserInterfaceItemIdentifier("yahui.pane." + id)
        i.isEnabled = availability.isEnabled
        i.toolTip = availability.reason
        if let chord {
            i.keyEquivalent = String(chord.keyEquivalent.character)
            var mask: NSEvent.ModifierFlags = []
            if chord.modifiers.contains(.control) { mask.insert(.control) }
            if chord.modifiers.contains(.option) { mask.insert(.option) }
            if chord.modifiers.contains(.shift) { mask.insert(.shift) }
            if chord.modifiers.contains(.command) { mask.insert(.command) }
            i.keyEquivalentModifierMask = mask
        }
        return i
    }
}

/// A menu item that runs a closure.
final class ActionMenuItem: NSMenuItem {
    private let run: @MainActor () -> Void

    init(title: String, run: @escaping @MainActor () -> Void) {
        self.run = run
        super.init(title: title, action: #selector(runAction(_:)), keyEquivalent: "")
        target = self
    }

    required init(coder: NSCoder) { fatalError("not supported") }

    @objc private func runAction(_ sender: Any?) {
        let title = self.title, run = self.run
        MainActor.assumeIsolated {
            DebugFrames.shared.event("action \(title)")
            run()
        }
    }
}
#endif
