#if os(macOS)
import AppKit
import AppState
import TerminalSession

/// The link under a right-click in a terminal, and the text it stands for (its session's answer: a
/// plain link the terminal wrapped is its whole text), which its items are chosen by. Its Copy Link
/// Address and open item go to the terminal's view with that link (`send`: the view's `onLink`): the
/// session acts on the resolution that text came from, never resolving the link again.
public struct PaneMenuLink {
    public let hit: TerminalLinkHit
    public let text: String
    public let send: @MainActor (LinkIntent) -> Void

    public init(hit: TerminalLinkHit, text: String, send: @escaping @MainActor (LinkIntent) -> Void) {
        self.hit = hit
        self.text = text
        self.send = send
    }
}

/// The context menu of a pane's content (a right-click in its chat or its
/// terminal; in this order): Copy Herdr Address · Switch
/// to GUI / Switch to TUI · Rename Pane… · Split Right, Split Down · Zoom /
/// Unzoom · Close Pane. Every entry is shown; one that cannot act now is
/// disabled with the reason as its tooltip. In the chat, Copy (text
/// selected) and the composer's text-edit items stay above it; WebKit's own
/// entries (Reload, Inspect Element, Look Up, …) are removed (`ChatWKWebView`).
/// A right-click on a link in the terminal puts the link's items first
/// (`LinkRules.menu` of the whole link: the menu opens once the session
/// resolved it, `LinkMenuWait`), then a separator.
@MainActor public enum PaneContextMenu {
    public static func items(model: AppModel, machineId: String, paneId: String, link: PaneMenuLink? = nil) -> [NSMenuItem] {
        let s = model.shortcuts
        let tab = model.displayedTab
        let maximized = tab.map { model.shownAlone(in: $0) == paneId } ?? false
        var out: [NSMenuItem] = []
        if let link {
            out += linkItems(link, model: model, machineId: machineId)
            out.append(.separator())
        }
        let address = model.herdrAddress(machineId, paneId)
        out.append(item(L10n.t("menu.copyHerdrAddress"), address == nil ? .disabled(L10n.t("menu.noHerdrAddress")) : .enabled,
                        s.chord(.copyHerdrAddress), "copy-herdr-address") {
            model.copyHerdrAddress(machineId, paneId)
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

    public static func menu(model: AppModel, machineId: String, paneId: String, link: PaneMenuLink? = nil) -> NSMenu {
        let m = NSMenu()
        m.autoenablesItems = false
        for i in items(model: model, machineId: machineId, paneId: paneId, link: link) { m.addItem(i) }
        return m
    }

    /// A link's items, by the text it stands for, top to bottom: Copy Link Address, the open item; for
    /// a link of another machine's loopback Copy Forwarded Address, and Stop Forwarding while its
    /// forward exists.
    static func linkItems(_ link: PaneMenuLink, model: AppModel, machineId: String) -> [NSMenuItem] {
        let raw = link.text
        let forwards = model.forwards
        let target = LinkRules.classify(raw) { forwards.plan($0, machineId: machineId) != nil }
        let forward = forwards.plan(raw, machineId: machineId)?.remotePort.flatMap { forwards.forward(machineId: machineId, remotePort: $0) }
        return LinkRules.menu(target, forwardExists: forward != nil).map { entry -> NSMenuItem in
            switch entry {
            case .copyAddress:
                item(entry.title, .enabled, nil, "copy-link-address") { link.send(.copy) }
            case .openLink:
                item(entry.title, .enabled, nil, "open-link") { link.send(.open) }
            case .openFile:
                item(entry.title, .enabled, nil, "open-file") { link.send(.open) }
            case .openThroughForward:
                item(entry.title, .enabled, nil, "open-through-forward") { link.send(.open) }
            case .copyForwarded:
                item(entry.title, .enabled, nil, "copy-forwarded-address") {
                    Task { if let u = await forwards.forwardedAddress(raw, machineId: machineId) { Platform.copy(u) } }
                }
            case .stopForwarding:
                item(entry.title, .enabled, nil, "stop-forwarding") { if let id = forward?.id { forwards.stop(id) } }
            }
        }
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
