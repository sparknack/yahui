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
        PaneCommand(id: "splitRight", title: PL10n.t("pane.menu.splitRight"), icon: "rectangle.split.2x1",
                    availability: m.canSplit(machineId, paneId)) {
            Task { await m.split(machineId, paneId, .right) }
        }
    }

    public static func splitDown(_ m: AppModel, _ machineId: String, _ paneId: String) -> PaneCommand {
        PaneCommand(id: "splitDown", title: PL10n.t("pane.menu.splitDown"), icon: "rectangle.split.1x2",
                    availability: m.canSplit(machineId, paneId)) {
            Task { await m.split(machineId, paneId, .down) }
        }
    }

    /// The new name in an alert (the pane screen's).
    public static func renamePane(_ m: AppModel, _ machineId: String, _ paneId: String) -> PaneCommand {
        PaneCommand(id: "renamePane", title: PL10n.t("pane.menu.renamePane"), icon: "pencil",
                    availability: m.canRenamePane(machineId, paneId)) {
            m.beginRename(.pane, machineId: machineId, id: paneId)
        }
    }

    public static func closePane(_ m: AppModel, _ machineId: String, _ paneId: String) -> PaneCommand {
        PaneCommand(id: "closePane", title: PL10n.t("pane.menu.closePane"), icon: "xmark.square",
                    availability: m.canClosePane(machineId, paneId), destructive: true) {
            Task { await m.requestClosePane(machineId, paneId) }
        }
    }

    /// The pane switcher's long-press menu on `paneId`, after Show Chat / Show Terminal: Split
    /// Right, Split Down, Rename Pane…, Close Pane; one the source does not have is left out.
    public static func switcherMenu(_ m: AppModel, _ machineId: String, _ paneId: String) -> [PaneCommand] {
        [splitRight(m, machineId, paneId), splitDown(m, machineId, paneId),
         renamePane(m, machineId, paneId), closePane(m, machineId, paneId)].filter { !$0.availability.isHidden }
    }
}
