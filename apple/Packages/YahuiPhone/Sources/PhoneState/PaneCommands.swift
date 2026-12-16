import AppState
import Foundation

/// A command on one pane, as the pane menu and the pane switcher's long-press menu offer it.
public struct PaneCommand: Identifiable {
    public let id: String
    public let title: String
    /// An SF Symbol.
    public let icon: String
    public let availability: Availability
    public var destructive = false
    public let run: @MainActor () -> Void
}

/// The pane commands the pane menu (on the shown pane) and the pane switcher's long-press menu
/// (on any pane of the tab) share: the same model calls and availability, so a split asks for
/// the agent when Settings says so and a close confirms as it does on the Mac.
@MainActor public enum PaneCommands {
    public static func splitRight(_ m: AppModel, _ machineId: String, _ paneId: String) -> PaneCommand {
        PaneCommand(id: "splitRight", title: PL10n.t("pane.menu.splitRight"), icon: ShortcutCommand.splitRight.symbol,
                    availability: m.canSplit(machineId, paneId)) {
            Task { await m.split(machineId, paneId, .right) }
        }
    }

    public static func splitDown(_ m: AppModel, _ machineId: String, _ paneId: String) -> PaneCommand {
        PaneCommand(id: "splitDown", title: PL10n.t("pane.menu.splitDown"), icon: ShortcutCommand.splitDown.symbol,
                    availability: m.canSplit(machineId, paneId)) {
            Task { await m.split(machineId, paneId, .down) }
        }
    }

    /// The new name in an alert (the pane screen's).
    public static func renamePane(_ m: AppModel, _ machineId: String, _ paneId: String) -> PaneCommand {
        PaneCommand(id: "renamePane", title: PL10n.t("pane.menu.renamePane"), icon: ShortcutCommand.renamePane.symbol,
                    availability: m.canRenamePane(machineId, paneId)) {
            m.beginRename(.pane, machineId: machineId, id: paneId)
        }
    }

    public static func closePane(_ m: AppModel, _ machineId: String, _ paneId: String) -> PaneCommand {
        PaneCommand(id: "closePane", title: PL10n.t("pane.menu.closePane"), icon: ShortcutCommand.closePane.symbol,
                    availability: m.canClosePane(machineId, paneId), destructive: true) {
            Task { await m.requestClosePane(machineId, paneId) }
        }
    }

    /// Mute Pane, or Unmute Pane while the pane's terminal is muted by its own flag; a pane muted only by its
    /// tab says Mute Pane and sets its own. It does what its title says; the title and the glyphs change when
    /// the catalog carries the flag.
    public static func mutePane(_ m: AppModel, _ machineId: String, _ paneId: String) -> PaneCommand {
        let muted = m.isPaneMuted(machineId, paneId)
        return PaneCommand(id: "mutePane", title: muted ? L10n.t("menu.unmutePane") : ShortcutCommand.toggleMutePane.title,
                           icon: muted ? MenuSymbol.unmute : ShortcutCommand.toggleMutePane.symbol,
                           availability: m.canMutePane(machineId, paneId)) {
            Task { await m.setPaneMuted(machineId, paneId, !muted) }
        }
    }

    /// Mute Tab, or Unmute Tab while the tab is muted: every pane in it, also panes added later (the pane
    /// menu's tab commands, on the shown pane's tab).
    public static func muteTab(_ m: AppModel, _ machineId: String, _ tabId: String) -> PaneCommand {
        let muted = m.isTabMuted(machineId, tabId)
        return PaneCommand(id: "muteTab", title: muted ? L10n.t("menu.unmuteTab") : ShortcutCommand.toggleMuteTab.title,
                           icon: muted ? MenuSymbol.unmute : ShortcutCommand.toggleMuteTab.symbol,
                           availability: m.canMuteTab(machineId, tabId)) {
            Task { await m.setTabMuted(machineId, tabId, !muted) }
        }
    }

    /// The pane menu's Copy Herdr Address: the shared pane menu's entry (`PaneMenuContent.copyHerdrAddress`), its
    /// action copying the pane's address (`AppModel.herdrAddress`); nil where the pane has none.
    public static func copyHerdrAddress(_ m: AppModel, _ machineId: String, _ paneId: String) -> PaneMenuEntry? {
        PaneMenuContent.copyHerdrAddress(m.herdrAddress(machineId, paneId))
    }

    /// The pane switcher's long-press menu on `paneId`, after Show Chat / Show Terminal: Split
    /// Right, Split Down, Rename Pane…, Mute Pane, Close Pane; one the source does not have is left out.
    public static func switcherMenu(_ m: AppModel, _ machineId: String, _ paneId: String) -> [PaneCommand] {
        [splitRight(m, machineId, paneId), splitDown(m, machineId, paneId), renamePane(m, machineId, paneId),
         mutePane(m, machineId, paneId), closePane(m, machineId, paneId)].filter { !$0.availability.isHidden }
    }
}
